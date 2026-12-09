# 认证与 Act-As 委托

<cite>
**本文引用的文件**
- [crates/qms-api/src/auth.rs](file://crates/qms-api/src/auth.rs)
- [crates/qms-api/src/middleware.rs](file://crates/qms-api/src/middleware.rs)
- [crates/qms-api/src/lib.rs](file://crates/qms-api/src/lib.rs)
- [crates/qms-api/src/routes/delegations.rs](file://crates/qms-api/src/routes/delegations.rs)
- [crates/qms-api/src/db.rs](file://crates/qms-api/src/db.rs)
- [migrations/20261205000002_act_as_delegations.sql](file://migrations/20261205000002_act_as_delegations.sql)
- [crates/qms-api/tests/act_as_delegation.rs](file://crates/qms-api/tests/act_as_delegation.rs)
- [apps/web/e2e/act-as-delegation.spec.ts](file://apps/web/e2e/act-as-delegation.spec.ts)
- [crates/qms-api/tests/site_scope.rs](file://crates/qms-api/tests/site_scope.rs)
</cite>

## 目录

1. [文档目标与适用对象](#文档目标与适用对象)
2. [路由与中间件位置](#路由与中间件位置)
3. [公开路径白名单](#公开路径白名单)
4. [Bearer Token 解析流程](#bearer-token-解析流程)
5. [安全约束：禁止调用方控制身份](#安全约束禁止调用方控制身份)
6. [Act-As 委托机制](#act-as-委托机制)
7. [ALLOWED_SITES 租户与站点范围隔离](#allowed_sites-租户与站点范围隔离)
8. [入参与输出示例](#入参与输出示例)
9. [排错指南](#排错指南)
10. [结论](#结论)

## 文档目标与适用对象

本技术文档聚焦 qms-api 的认证中间件与 Act-As 委托机制。读者包括：

- 需要理解“为什么某些路径跳过鉴权”的系统集成工程师；
- 负责维护 Bearer Token、租户边界和审计记录的后端开发者；
- 设计跨系统协作流程的 QA 或 NHI Agent 集成负责人；
- 排查 401、403、跨租户请求失败与安全拒绝问题的运维人员。

核心结论如下：

- /health 与 /api/v1/auth/login 跳过完整鉴权，其余 API 必须携带有效 Bearer Token。
- tenant_id 与 actor_id 只能由服务端令牌解析后注入 `AuthContext`，不得从调用方 Header 读取。
- 请求头 `x-tenant-id`、`x-actor-id` 会触发 `SECURITY_CALLER_CONTROLLED_IDENTITY_REJECTED` 审计事件。
- Act-As 委托不是身份断言，而是按 ID 引用已授权委托，负载中的动作、对象类型、有效期、撤销状态都会被检查。
- 站点范围在 `AuthContext.site_scope` 中生成，并通过事务级配置进入 PostgreSQL 行级安全，跨站点数据被 SQL 层隔离。

## 路由与中间件位置

qms-api 的 HTTP 表面由统一路由器构建。外层中间件的装配顺序遵循 Axum 的“自外向内”规则：请求 ID → 认证 → 幂等性 → 业务路由。所有受保护路由位于同一个 API 路由器上，只有公开路径在白名单判断中提前放行。

```mermaid
flowchart TD
    Client["外部调用方"] --> RequestId["请求 ID 中间件"]
    RequestId --> Auth["认证与调用方身份守卫"]
    Auth --> Delegation["可选的 Act-As 委托解析"]
    Delegation --> Routes["受保护的业务路由"]
    Public["/health、/api/v1/auth/login"] --> Routes

    subgraph "中间件层"
        RequestId
        Auth
        Delegation
    end
```

**图表来源**
- [crates/qms-api/src/lib.rs:1-60](file://crates/qms-api/src/lib.rs#L1-L60)
- [crates/qms-api/src/middleware.rs:1-120](file://crates/qms-api/src/middleware.rs#L1-L120)

**本节来源**
- [crates/qms-api/src/lib.rs:1-60](file://crates/qms-api/src/lib.rs#L1-L60)

## 公开路径白名单

`is_public_path` 是鉴权前的第一道短路判断。它只匹配两个路径：

| 路径 | 是否跳过鉴权 | 典型用途 |
|---|---:|---|
| `/health` | 是 | 健康检查、网关探针、负载均衡探测 |
| `/api/v1/auth/login` | 是 | 用户名密码登录，换取会话令牌 |

设计原因有三点：

1. **服务可用性判定不能依赖用户账户。** 如果健康检查要求 Token，网关将始终无法完成可用性与存活检测。
2. **登录接口本身就是凭据入口。** 它接收明文认证材料并返回令牌；若它再次走完整鉴权分支，将形成逻辑死循环。
3. **缩小攻击面并保持中间件职责单一。** 认证中间件不关心业务语义，只做“是否需要认证”的二值判断；具体权限由下游路由处理器与内核门控继续决定。

注意：/api/v1/auth/me 不在白名单中，因此查询当前身份也要求有效的 Bearer Token。

**本节来源**
- [crates/qms-api/src/middleware.rs:40-60](file://crates/qms-api/src/middleware.rs#L40-L60)

## Bearer Token 解析流程

### Header 格式要求

受保护接口的认证字段是标准的 Authorization 请求头，格式为：

| 字段 | 取值 | 说明 |
|---|---|---|
| `Authorization` | `Bearer <token>` | scheme 使用大小写不敏感的 bearer 前缀 |
| `<token>` | 非空字符串 | 去除首尾空白后仍必须存在内容 |

解析时，中间件先取 Authorization 头部，再按第一个空格拆分为 scheme 和 token。scheme 必须是 bearer（忽略大小写），随后对剩余值去除空白。任何缺失、非法 scheme、纯空白或空 token 都会直接返回 401。

```mermaid
sequenceDiagram
    participant Client as "调用方"
    participant Middleware as "认证中间件"
    participant Auth as "resolve_token"
    participant Kernel as "QMS 内核 Actor"

    Client->>Middleware: "GET /api/v1/... Authorization: Bearer xxx"
    Middleware->>Middleware: "校验是否为公开路径"
    Middleware->>Middleware: "解析 Bearer Token"
    Middleware->>Auth: "传入令牌与 AppState"
    Auth->>Kernel: "加载服务器侧 Actor"
    Kernel-->>Auth: "返回 Actor 与 site_scope"
    Auth-->>Middleware: "返回 AuthContext(tenant_id、actor_id)"
    Middleware-->>Client: "进入后续处理或返回 401"
```

**图表来源**
- [crates/qms-api/src/middleware.rs:80-120](file://crates/qms-api/src/middleware.rs#L80-L120)
- [crates/qms-api/src/auth.rs:120-220](file://crates/qms-api/src/auth.rs#L120-L220)

### resolve_token 的身份来源

`resolve_token` 不会读任意 Header 中的身份。它的输入只有令牌字符串和 `AppState`。当前实现支持三类凭据源：

| 凭据源 | 行为 | 返回 via 标记 |
|---|---|---|
| Agent 静态令牌 | 查找固定 Agent Actor | AGENT_TOKEN |
| Source System 静态令牌 | 查找固定 Source Actor | SOURCE_TOKEN |
| 其他令牌 | 由完整实现承担 Human 会话或其他扩展解析 | 由对应分支决定 |

Agent 与 Source System 令牌还会受到演示令牌保护：在非演示模式下使用生产禁用令牌会直接返回 `DEMO_CREDENTIAL_REJECTED`。

成功解析后，返回的 `AuthContext` 包含：

| 字段 | 含义 |
|---|---|
| `actor` | 服务器侧 Actor，含 id、tenant_id、kind、roles、max_gate、allowed_source_systems |
| `tenant_id` | 该 Actor 所属租户 |
| `session_id` | 会话令牌时的会话标识，静态令牌场景通常为空 |
| `via` | 认证来源标记 |
| `site_scope` | 站点范围；空表示该 Actor 覆盖整个租户 |

```mermaid
flowchart TD
    Start(["resolve_token 入口"]) --> TryAgent["尝试匹配 Agent 静态令牌"]
    TryAgent --> AgentMatch{"匹配成功？"}
    AgentMatch -->|是| DemoCheck{"允许演示令牌？"}
    DemoCheck -->|否| DemoRejected["返回 DEMO_CREDENTIAL_REJECTED"]
    DemoCheck -->|是| LoadAgentActor["加载 Agent Actor 与 site_scope"]
    AgentMatch -->|否| TrySource["尝试匹配 Source System 静态令牌"]
    TrySource --> SourceMatch{"匹配成功？"}
    SourceMatch -->|是| SourceDemoCheck{"允许演示令牌？"}
    SourceDemoCheck -->|否| SourceDemoRejected["返回 DEMO_CREDENTIAL_REJECTED"]
    SourceDemoCheck -->|是| LoadSourceActor["加载 Source Actor 与 site_scope"]
    SourceMatch -->|否| Fallback["交由 Human 会话或其他令牌分支处理"]
    LoadAgentActor --> Ok(["返回 AuthContext"])
    LoadSourceActor --> Ok
    Fallback --> Ok
    DemoRejected --> End(["结束"])
    SourceDemoRejected --> End
```

**图表来源**
- [crates/qms-api/src/auth.rs:120-220](file://crates/qms-api/src/auth.rs#L120-L220)

### 鉴权失败的处理与审计记录

中间件拿到 `resolve_token` 错误后，直接将其转换为响应。未提供令牌时会返回 401，错误码为 `UNAUTHENTICATED`，消息指明该端点需要 Bearer Token。

所有带 request_id 的客户端错误与服务器错误响应，都会在 `request_id_middleware` 中被规范化为平台错误信封。若响应体缺少标准信封结构，会被包装为包含 code、message、details 和 request_id 的 JSON 错误对象，同时确保 Content-Type 为 application/json。

审计写入走数据库事务。`append_audit` 通过每个租户的专用 advisory lock 串行追加，保证 SM3 审计链不被并发写分裂。因此，调用方应结合 request_id、tenant_id、action、category 与 payload 进行归因分析。

**本节来源**
- [crates/qms-api/src/middleware.rs:120-210](file://crates/qms-api/src/middleware.rs#L120-L210)
- [crates/qms-api/src/auth.rs:120-220](file://crates/qms-api/src/auth.rs#L120-L220)
- [crates/qms-api/src/db.rs:60-150](file://crates/qms-api/src/db.rs#L60-L150)

## 安全约束：禁止调用方控制身份

这是本模块最重要的安全约定：**tenant_id 与 actor_id 必须由认证上下文注入**。

中间件会在解析成功之后，显式扫描以下两个头部：

| 头部 | 处理结果 |
|---|---|
| `x-tenant-id` | 直接审计并拒绝 |
| `x-actor-id` | 直接审计并拒绝 |

只要请求中存在其中任一项，中间件就会：

1. 记录 `SECURITY_CALLER_CONTROLLED_IDENTITY_REJECTED` 安全审计事件；
2. 在审计负载中写出被拒绝的头部名与请求路径；
3. 返回 `CALLER_CONTROLLED_IDENTITY_REJECTED`，HTTP 状态通常为 BAD_REQUEST；
4. 不再把 `AuthContext` 放入请求扩展。

这样做的目的是杜绝“伪造租户或 Actor”。即使某个服务拿到了合法的 Bearer Token，也不允许它在每次调用时指定“我其实是另一个租户、另一个 Actor”。真正的身份只能通过：

- 服务端配置的 Agent 或 Source System 静态令牌；
- Human 会话令牌；
- 由服务端持久化的 Actor 记录；
- 经过许可的 Act-As 委托引用。

```mermaid
flowchart TD
    TokenOk["Bearer Token 解析成功"] --> CheckHeaders["检查 x-tenant-id 与 x-actor-id"]
    CheckHeaders --> HasForbidden{"存在任一受保护头部？"}
    HasForbidden -->|是| Audit["记录 SECURITY_CALLER_CONTROLLED_IDENTITY_REJECTED"]
    Audit --> Reject["返回 CALLER_CONTROLLED_IDENTITY_REJECTED"]
    HasForbidden -->|否| Inject["注入 AuthContext"]
    Inject --> Next["进入 Act-As 委托解析或业务路由"]
```

**图表来源**
- [crates/qms-api/src/middleware.rs:120-190](file://crates/qms-api/src/middleware.rs#L120-L190)

**本节来源**
- [crates/qms-api/src/middleware.rs:120-190](file://crates/qms-api/src/middleware.rs#L120-L190)

## Act-As 委托机制

Act-As 委托的核心设计是“只传编号，不传身份”。请求只携带一个委托 UUID；服务端根据该 UUID 查出授权记录，再把其作用域叠加到本次调用的权限判断上。原始身份仍然来自 Bearer Token 解析后的 Actor。

### 请求头定义

| 头部 | 值 | 说明 |
|---|---|---|
| `x-act-as-delegation` | UUID 字符串 | 引用一次服务器端委派记录 |

常量 `DELEGATION_HEADER` 的值即 `x-act-as-delegation`。该常量在 `routes/delegations.rs` 中声明，并被中间件与测试共同使用。

### 负载结构校验

创建委托时，请求体至少包含：

| 字段 | 有效性要求 |
|---|---|
| `delegate_actor_id` | 被委派者 Actor ID |
| `actions` | 非空字符串数组，每一项必须是可委派动作 |
| `object_types` | 非空字符串数组，每项为非空白字符串 |
| `expires_at` | 晚于创建时间的截止时间 |
| `reason` | 委派原因文本 |
| `dry_run` | 执行计划开关 |

校验规则包括：

- actions 缺失、为空、包含未知值或被标记为不可委派时返回相应错误；
- object_types 缺失、为空、包含空白或无效项时返回错误；
- G3 签署、保护性动作及 Source System 事实不可委派；
- 表级 CHECK 约束保证 actions 与 object_types 非空，且委派者与被委派者为不同 Actor；
- expires_at 必须晚于 created_at。

### 解析与权限检查

中间件取出 `x-act-as-delegation` 后执行以下步骤：

1. 解析为 UUID；失败则审计 `SECURITY_DELEGATION_REJECTED`，并返回 `INVALID_DELEGATION_REFERENCE`。
2. 使用当前 `AuthContext.tenant_id` 查询委托；查询天然受租户边界限制。
3. 查到记录则放入请求扩展 `ActAsDelegation`。
4. 未找到时继续审计并返回对应的拒绝错误。

委派本身还受 `delegations/revoke` 控制。被撤销的委托不会出现在有效列表中，后续使用该 ID 会被认定为过期或撤销，从而返回 `DELEGATION_REVOKED`。

```mermaid
sequenceDiagram
    participant Agent as "Agent"
    participant MW as "auth_middleware"
    participant DL as "load_delegation"
    participant Kernel as "权限判断与审计"

    Agent->>MW: "PATCH /events/{id} + X-Act-As-Delegation"
    MW->>MW: "校验 UUID"
    MW->>DL: "按 tenant_id 与 delegation_id 加载"
    DL-->>MW: "返回 Delegation 或 None"
    MW->>Kernel: "注入 ActAsDelegation"
    Kernel->>Kernel: "检查动作、对象类型、过期、撤销"
    Kernel->>Kernel: "登记 ACT_AS_DELEGATION_USED"
    Kernel-->>Agent: "操作结果"
```

**图表来源**
- [crates/qms-api/src/middleware.rs:190-270](file://crates/qms-api/src/middleware.rs#L190-L270)
- [crates/qms-api/src/routes/delegations.rs:1-120](file://crates/qms-api/src/routes/delegations.rs#L1-L120)

### 数据存储与行级安全

`act_as_delegations` 表除基础字段外，保存委派者、被委派者、动作列表、对象类型、原因、创建时间、到期时间和撤销时间。表启用了租户隔离的行级策略，并使用 PostgreSQL 函数 `qms_current_tenant()` 限定可见范围。索引覆盖 `(tenant_id, delegate_actor_id)` 与 `(tenant_id, delegator_actor_id)`。

| 列 | 用途 |
|---|---|
| `id` | 对外暴露的委托编号 |
| `tenant_id` | 租户边界 |
| `delegator_actor_id` | 授予委派的人类主体 |
| `delegate_actor_id` | 获得受限访问的 Agent |
| `actions` | 委派允许的有限动作 |
| `object_types` | 委派覆盖的对象类型 |
| `expires_at` | 自动失效时间 |
| `revoked_at` | 撤销时间；为 NULL 表示仍有效 |

**本节来源**
- [crates/qms-api/src/routes/delegations.rs:1-120](file://crates/qms-api/src/routes/delegations.rs#L1-L120)
- [migrations/20261205000002_act_as_delegations.sql:1-43](file://migrations/20261205000002_act_as_delegations.sql#L1-L43)
- [crates/qms-api/tests/act_as_delegation.rs:1-120](file://crates/qms-api/tests/act_as_delegation.rs#L1-L120)

## ALLOWED_SITES 租户与站点范围隔离

站点范围是“租户内的进一步细分”。当 Actor 的 `site_scope` 不为空时，该 Actor 只能访问其中列出的站点；空值表示可以访问整个租户的所有站点。

`AuthContext.site_scope` 在 `resolve_token` 加载 Actor 时一并读取。随后，`begin_tenant` 打开事务并把以下内容注入数据库会话：

| 数据库配置 | 值来源 |
|---|---|
| `app.tenant_id` | `AuthContext.tenant_id` |
| `app.allowed_sites` | `AuthContext.site_scope` 以逗号连接而成 |

这些配置由 PostgreSQL 行级安全函数用于判断某条记录是否属于当前租户、是否属于当前站点的允许范围。因此，跨租户和跨站点的访问最终是在 SQL 层被阻止，而不是仅仅依靠应用层判断。

```mermaid
flowchart LR
    Context["AuthContext"] --> Tenant["app.tenant_id"]
    Context --> Sites["app.allowed_sites"]
    Tenant --> RLS["PostgreSQL 行级安全"]
    Sites --> RLS
    RLS --> Result["跨租户与跨站点数据不可见"]
```

**图表来源**
- [crates/qms-api/src/db.rs:20-60](file://crates/qms-api/src/db.rs#L20-L60)
- [crates/qms-api/src/auth.rs:30-55](file://crates/qms-api/src/auth.rs#L30-L55)

站点范围的行为已通过集成测试验证：

- 无站点的 Actor 能看到整个租户的数据；
- 被设置为 SITE-A 的 Actor 看不到 SITE-B 的记录；
- 导出被限制在本站点范围内；
- 附件只能附着在被允许的站点对象上；
- Source System 不受站点范围影响，仍能正常接入自身租户的数据。

**本节来源**
- [crates/qms-api/src/db.rs:20-60](file://crates/qms-api/src/db.rs#L20-L60)
- [crates/qms-api/tests/site_scope.rs:1-200](file://crates/qms-api/tests/site_scope.rs#L1-L200)

## 入参与输出示例

以下示例展示三种典型场景。它们均符合当前中间件、认证与委派的输入契约，但输出取决于服务端当前状态。

### 示例一：正常的带 Bearer Token 请求

**请求**

| 项目 | 值 |
|---|---|
| Method | GET |
| Path | `/api/v1/events` |
| Authorization | `Bearer <agent-or-source-token>` |
| Headers | 其他业务所需头部 |

**预期行为**

- 通过 `is_public_path` 检查；
- Authorization 被识别为 Bearer；
- `resolve_token` 返回 `AuthContext`；
- `x-tenant-id`、`x-actor-id` 未被发送；
- 进入受保护路由并执行权限检查；
- 成功时返回业务数据，失败时返回平台错误信封。

**推荐输出结构**

```json
{
  "code": null,
  "items": [],
  "request_id": "11111111-1111-1111-1111-111111111111",
  "success": true
}
```

### 示例二：包含 Act-As 委托的请求

**请求**

| 项目 | 值 |
|---|---|
| Method | PATCH |
| Path | `/api/v1/events/{event_id}` |
| Authorization | `Bearer <agent-token>` |
| If-Match | `"version-number"` |
| `X-Act-As-Delegation` | 一次未过期、未撤销、包含 WRITE_RECORD 的 UUID |
| Body | 变更摘要与 reason_for_change |

**预期行为**

- UUID 合法；
- 当前租户中存在对应委托；
- 委派动作允许本次对象类型修改；
- 委派未过期、未撤销；
- 内核审计记录 `ACT_AS_DELEGATION_USED`。

**推荐输出结构**

```json
{
  "code": null,
  "diff": {
    "severity": {
      "from": "MAJOR",
      "to": "CRITICAL"
    }
  },
  "version": 2,
  "request_id": "22222222-2222-2222-2222-222222222222"
}
```

### 示例三：被拒绝的错误场景

以下为常见拒绝情形及其典型输出形式。

**场景 A：缺少 Bearer Token**

| 项目 | 值 |
|---|---|
| Method | GET |
| Path | `/api/v1/source-records` |
| Headers | 仅业务头，无 Authorization |

期望响应大致为：

```json
{
  "code": "UNAUTHENTICATED",
  "message": "a bearer token is required for this endpoint",
  "details": null,
  "request_id": "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa"
}
```

**场景 B：尝试伪造租户或 Actor**

| 项目 | 值 |
|---|---|
| Method | GET |
| Path | `/api/v1/source-records` |
| Authorization | `Bearer <valid-token>` |
| `x-tenant-id` | 任意 UUID |

期望响应大致为：

```json
{
  "code": "CALLER_CONTROLLED_IDENTITY_REJECTED",
  "message": "tenant and actor identity come from the authenticated server-side context only",
  "details": {
    "rejected_header": "x-tenant-id"
  },
  "request_id": "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb"
}
```

**场景 C：Act-As 委托无效或不存在**

| 项目 | 值 |
|---|---|
| Method | PATCH |
| Path | `/api/v1/events/{event_id}` |
| Authorization | `Bearer <agent-token>` |
| `X-Act-As-Delegation` | 非法 UUID 或不存在的 UUID |

非法 UUID 期望返回 `INVALID_DELEGATION_REFERENCE`；已撤销委托期望返回 `DELEGATION_REVOKED`。两者都会产生相应的安全审计记录。

## 排错指南

| 现象 | 最可能的根因 | 建议排查路径 |
|---|---|---|
| 健康检查正常，所有 API 均返回 UNAUTHENTICATED | 未携带 Authorization 或 scheme 不是 bearer | 检查请求头 `Authorization: Bearer <token>` 是否存在且非空 |
| demo 模式部署下被 DEMO_CREDENTIAL_REJECTED 拒绝 | 使用了演示令牌但在生产模式下 | 确认环境变量 `allow_seeded_demo` 与实际环境一致 |
| 有 Token 仍返回 CALLER_CONTROLLED_IDENTITY_REJECTED | 请求带了 x-tenant-id 或 x-actor-id | 移除这两个头部；让服务端从认证上下文读取身份 |
| Act-As 请求返回 INVALID_DELEGATION_REFERENCE | `X-Act-As-Delegation` 不是 UUID | 改用服务端返回的有效委托 ID |
| 委托不存在但 UUID 合法 | 委托不属于当前租户，或已被撤销 | 用相同租户与请求主体的 session 查询 delegations 列表 |
| 站点范围之外的记录返回 NOT_FOUND | Actor 的 `site_scope` 不包含目标站点 | 核对 actors 表中该 Actor 的 site_scope |
| 同一账号登录后站点权限突然变化 | 新事务重新从 AuthContext 读取 site_scope | 检查登录链路中的 tenant_id 与 site_scope 是否与预期一致 |
| 审计链找不到安全拒绝记录 | 事务未提交或 request_id 不匹配 | 通过 request_id 精确检索 `security` 类别事件 |

**本节来源**
- [crates/qms-api/src/middleware.rs:80-210](file://crates/qms-api/src/middleware.rs#L80-L210)
- [crates/qms-api/src/auth.rs:120-220](file://crates/qms-api/src/auth.rs#L120-L220)
- [crates/qms-api/tests/site_scope.rs:80-200](file://crates/qms-api/tests/site_scope.rs#L80-L200)

## 结论

qms-api 的认证与委托机制围绕一条核心原则展开：**调用方只能提供凭证和编号，不能提供身份**。具体表现为：

- 公开路径最小化，仅保留健康检查与登录入口；
- Bearer Token 只负责把服务端 Actor 与租户载入 `AuthContext`；
- `x-tenant-id`、`x-actor-id` 一律视为安全风险，既被拒绝也被记录；
- Act-As 委托仅引用已有授权，承载动作、对象类型、有效期、撤销状态与审计载荷；
- 站点范围由服务端注入 `AuthContext`，再由 `begin_tenant` 落到 PostgreSQL 行级安全。

对于生产集成，建议采用以下实践：

- 所有受保护 API 使用独立的 Agent 或 Source System 令牌；
- 绝不构造 x-tenant-id、x-actor-id；
- 只在确实需要跨人工作协时使用 Act-As，并使用最小动作与对象类型；
- 通过 audit 接口与 request_id 建立端到端追踪；
- 排查跨租户或跨站点问题时，优先检查 Actor 的 `site_scope` 和请求的事务租户。