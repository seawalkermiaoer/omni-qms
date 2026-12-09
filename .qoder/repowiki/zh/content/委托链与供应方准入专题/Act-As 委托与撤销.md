# Act-As 委托与撤销

<cite>
**本文引用的文件 **
- [migrations/20261205000002_act_as_delegations.sql](file://migrations/20261205000002_act_as_delegations.sql)
- [crates/qms-api/src/routes/delegations.rs](file://crates/qms-api/src/routes/delegations.rs)
- [crates/qms-api/src/middleware.rs](file://crates/qms-api/src/middleware.rs)
- [crates/qms-api/src/routes/mod.rs](file://crates/qms-api/src/routes/mod.rs)
- [crates/qms-api/src/error.rs](file://crates/qms-api/src/error.rs)
- [crates/qms-kernel/src/gate.rs](file://crates/qms-kernel/src/gate.rs)
- [crates/qms-api/tests/act_as_delegation.rs](file://crates/qms-api/tests/act_as_delegation.rs)
- [crates/qms-kernel/tests/act_as_delegation.rs](file://crates/qms-kernel/tests/act_as_delegation.rs)
- [apps/web/e2e/act-as-delegation.spec.ts](file://apps/web/e2e/act-as-delegation.spec.ts)
</cite>

## 目录
1. 简介
2. 项目结构中的委托相关位置
3. `act_as_delegations` 表结构与访问控制
4. 委托的语义边界
5. 服务端路由与请求体校验
6. Agent 引用方式与身份断言
7. 从行数据到内存委派对象
8. 审计记录与幂等处理
9. 依赖关系分析
10. 性能注意事项
11. 常见排障
12. 结论

## 简介

Act-As 委托是一种服务端授权：人类主体向受信任的智能代理授予“代表自己写入业务记录”的能力，而不把智能代理的身份直接交给调用方填充。真正的身份来源仍是服务令牌认证；委托只是一个通过服务器端 id 查找的安全权限窄化凭证。它只能覆盖有限的写类动作，不能打开签名、保护类动作或源系统事实通道，也不能超越委托人自身拥有的 gate。

这种设计让平台能够回答两个问题：

- 谁创建了这个委派？
- 这个委派是否仍有效、是否覆盖了当前动作与对象类型、是否在有效期内、是否已被撤销？

## 项目结构中的委托相关位置

| 层次 | 相关文件 | 职责 |
|---|---|---|
| 数据库迁移 | `migrations/20261205000002_act_as_delegations.sql` | 建表、索引、RLS 策略及 `qms_app` 角色授权 |
| HTTP 路由 | `crates/qms-api/src/routes/delegations.rs` | 创建、列出、撤销、行加载与载荷校验 |
| 中间件 | `crates/qms-api/src/middleware.rs` | 解析 `X-Act-As-Delegation` 请求头并注入委派引用 |
| 通用路由辅助 | `crates/qms-api/src/routes/mod.rs` | 上下文、拒绝错误、授权与使用审计 |
| 内核授权 | `crates/qms-kernel/src/gate.rs` | Gate 模型、可委托动作判断、委派授权检查 |
| 集成测试 | `crates/qms-api/tests/act_as_delegation.rs` | PostgreSQL 端到端委托场景 |
| 内核单元测试 | `crates/qms-kernel/tests/act_as_delegation.rs` | 作用域、有效期、撤销与门限边界 |
| Web 验收 | `apps/web/e2e/act-as-delegation.spec.ts` | 人工授予、Agent 修订、G3 拒绝、撤销与审计 |

```mermaid
graph TB
    Client["外部调用者<br/>用户界面或下游系统集成"]
    Middleware["请求中间件<br/>鉴权与委派头解析"]
    Route["委派路由<br/>创建、列出、撤销"]
    Kernel["内核授权<br/>Gate 与 Delegation"]
    DB[("PostgreSQL<br/>act_as_delegations")]
    Audit["审计记录"]

    Client --> Middleware
    Middleware --> Route
    Middleware --> Kernel
    Route --> DB
    Route --> Audit
    Kernel --> DB
```

[本图为概念性结构图，不直接映射具体源码实现，因此不提供图表来源]

**Section sources**
- [migrations/20261205000002_act_as_delegations.sql:1-43](file://migrations/20261205000002_act_as_delegations.sql#L1-L43)
- [crates/qms-api/src/routes/delegations.rs:1-40](file://crates/qms-api/src/routes/delegations.rs#L1-L40)
- [crates/qms-api/src/middleware.rs:1-30](file://crates/qms-api/src/middleware.rs#L1-L30)
- [crates/qms-kernel/src/gate.rs:1-40](file://crates/qms-kernel/src/gate.rs#L1-L40)

## `act_as_delegations` 表结构与访问控制

### 字段说明

| 字段 | 类型 | 含义 |
|---|---|---|
| `id` | UUID | 主键，作为客户端引用的委派编号 |
| `tenant_id` | UUID | 所属租户，强制与 `tenants` 关联 |
| `delegator_actor_id` | UUID | 委派人类主体的 actor id |
| `delegate_actor_id` | UUID | 被委派接收方的 actor id |
| `actions` | `text[]` | 允许的代表动作，至少一项 |
| `object_types` | `text[]` | 允许的对象类型，至少一项 |
| `reason` | text | 授予理由 |
| `created_at` | timestamptz | 创建时间 |
| `expires_at` | timestamptz | 过期时间，必须晚于创建时间 |
| `revoked_at` | timestamptz | 撤销时间，可为空 |

CHECK 约束共同保证三个基础安全前提：

- `actions` 不为空；
- `object_types` 不为空；
- 委派者与接受者不是同一 actor；
- 过期时间严格晚于创建时间。

这些数据库级别检查可以在应用层校验失败后提供兜底保护。

### 索引

- `act_as_delegations_delegate_idx`：按 `(tenant_id, delegate_actor_id)` 查询，支持“某租户下某个 agent 收到了哪些委派”。
- `act_as_delegations_delegator_idx`：按 `(tenant_id, delegator_actor_id)` 查询，支持“某人类主体授予了哪些委派”。

### 行级安全策略

表启用 RLS，并通过 `act_as_delegations_tenant_isolation` 策略强制：

- `USING` 子句限制只返回当前租户的行；
- `WITH CHECK` 子句阻止写入不属于当前租户的行；
- 所有委派读取都绑定 `qms_current_tenant()`，避免跨租户越权。

同时迁移为 `qms_app` 角色授予对表的增删改查权限，使数据库连接可以正常读写委派行。

```mermaid
erDiagram
    ACT_AS_DELEGATIONS {
        uuid id PK
        uuid tenant_id FK
        uuid delegator_actor_id FK
        uuid delegate_actor_id FK
        text actions
        text object_types
        text reason
        timestamp created_at
        timestamp expires_at
        timestamp revoked_at
    }

    TENANTS {
        uuid id PK
    }

    ACTORS {
        uuid id PK
        uuid tenant_id FK
    }

    TENANTS ||--o{ ACT_AS_DELEGATIONS : "归属"
    ACTORS ||--o{ ACT_AS_DELEGATIONS : "委派方或被委派方"
```

**图表来源**
- [migrations/20261205000002_act_as_delegations.sql:10-25](file://migrations/20261205000002_act_as_delegations.sql#L10-L25)
- [migrations/20261205000002_act_as_delegations.sql:27-43](file://migrations/20261205000002_act_as_delegations.sql#L27-L43)

**Section sources**
- [migrations/20261205000002_act_as_delegations.sql:1-43](file://migrations/20261205000002_act_as_delegations.sql#L1-L43)

## 委托的语义边界

委托是权限窄化，不是身份伪装。其关键语义包括：

1. **仅 G2 记录写入可委托**  
   只有 `WRITE_RECORD` 被标记为可委托。其他动作不会因委派获得额外能力。

2. **G3 不可委托**  
   签署、关闭记录、发布、开始召回、配置保留期、批准处置、提交监管报告、管理当事方绑定等高门限动作需要 HUMAN 并达到 G3。即使委派列出了它们，内核也不会放宽高门槛。

3. **保护动作不可委托**  
   `ISSUE_CONTAINMENT_COMMAND`、`RECORD_SOURCE_FACT`、`ACKNOWLEDGE_COMMAND` 等受保护动作由 Actor 类型和 Gate 规则决定，不因委派打开新通道。

4. **源系统事实不可委托**  
   `RECORD_SOURCE_FACT` 属于源系统的确定性写入入口，不属于“人为委托给代理写业务记录”的范围。

5. **委派不得超越委托者的 gate**  
   内核在委派授权时会对 `delegation.delegator.max_gate` 执行 `require` 检查。若委托人只是 G1，则委派无法把代理提升到 G2。

6. **委派始终针对特定 actor**  
   如果传入委派 id 对应的 `delegate_actor_id` 与当前 actor 不一致，授权直接失败。

7. **委派范围必须匹配 action 与 object_type**  
   即使 actor 与租户一致，未包含的动作、未包含的对象类型或缺失的对象类型都会导致拒绝。

```mermaid
flowchart TD
    Start(["开始委派授权"]) --> CheckKind{"Actor 是否为 Agent<br/>且 Action 可委托?"}
    CheckKind -->|否| Fallback["走普通 Gate 判定"]
    CheckKind -->|是| CheckDelegate{"委派指向当前 Actor?"}
    CheckDelegate -->|否| DelegateMismatch["委派接收方不匹配"]
    CheckDelegate -->|是| CheckTenant{"委派租户与 Actor 租户一致?"}
    CheckTenant -->|否| TenantMismatch["委派不属于当前租户"]
    CheckTenant -->|是| CheckPrincipal{"委派方是否 Human?"}
    CheckPrincipal -->|否| NotHuman["委派必须由人类授予"]
    CheckPrincipal -->|是| CheckRevoked{"是否已撤销?"}
    CheckRevoked -->|是| Revoked["委派已失效"]
    CheckRevoked -->|否| CheckExpiry{"是否过期?"}
    CheckExpiry -->|是| Expired["委派已过期"]
    CheckExpiry -->|否| CheckAction{"动作是否在委派列表中?"}
    CheckAction -->|否| ScopeMismatch["动作超出委派范围"]
    CheckAction -->|是| CheckObject{"对象类型是否在委派列表中?"}
    CheckObject -->|否| ObjectOutOfScope["对象类型超出委派范围"]
    CheckObject -->|是| RequireGate{"委托者的 Gate 是否满足要求?"}
    RequireGate -->|否| InsufficientGate["委托者 Gate 不足"]
    RequireGate -->|是| Grant["按 Action 要求的 Gate 授权"]
```

**图表来源**
- [crates/qms-kernel/src/gate.rs:200-260](file://crates/qms-kernel/src/gate.rs#L200-L260)
- [crates/qms-kernel/src/gate.rs:400-516](file://crates/qms-kernel/src/gate.rs#L400-L516)

**Section sources**
- [crates/qms-kernel/src/gate.rs:100-160](file://crates/qms-kernel/src/gate.rs#L100-L160)
- [crates/qms-kernel/src/gate.rs:200-260](file://crates/qms-kernel/src/gate.rs#L200-L260)
- [crates/qms-kernel/src/gate.rs:400-516](file://crates/qms-kernel/src/gate.rs#L400-L516)

## 服务端路由与请求体校验

### 路由清单

| 方法 | 路径 | 主要行为 | 成功状态码 |
|---|---|---|---|
| POST | `/api/v1/delegations` | 创建委派，校验范围、委派对象、过期时间与人类主体 | 201 |
| GET | `/api/v1/delegations` | 列出当前租户内的委派 | 200 |
| POST | `/api/v1/delegations/{id}/revoke` | 撤销委派并幂等拒绝重复撤销 | 200 |

### 创建委派流程

1. 解析 JSON 载荷。
2. 要求当前主体对 `ACT_AS_DELEGATION` 对象具有 `WRITE_RECORD` 动作。
3. 要求主体是 Human；System 或 Agent 均被拒绝。
4. 解析：
   - `delegate_actor_id`：目标 actor 必须存在、处于 active 状态且身份类型为 AGENT；
   - `actions`：非空字符串数组，每项必须是已知动作，且必须可委托；重复项去重；
   - `object_types`：非空字符串数组，去除空白后不能为空字符串，相同值去重；
   - `expires_at`：必须晚于当前时间；
   - `reason`：非空原因。
5. 在事务中插入委派行。
6. 写入 `DELEGATION_CREATED` 安全审计记录。
7. 返回渲染后的委派响应。

创建接口还支持 dry-run：dry-run 会回滚事务，但返回一个结构完整的委派视图，方便客户端提前确认结果。

### 列表委派

- 通过 `limit` 参数分页，默认上限 1000。
- 只返回当前租户下的委派。
- 按 `created_at` 倒序排列。
- 结果包含委派基本字段，不包含敏感的内核属性。

### 撤销委派

- 要求 `POST /api/v1/delegations/{id}/revoke` 中的 `id` 必须为 UUID。
- 先检查委派是否存在且属于当前租户，不存在返回 `DELEGATION_NOT_FOUND`。
- 如 `revoked_at` 已设置，返回 `DELEGATION_ALREADY_REVOKED`。
- 将 `revoked_at` 更新为当前时间。
- 写入 `DELEGATION_REVOKED` 安全审计记录。
- 返回最新委派行。

### 请求体校验错误码

| 场景 | 错误码 |
|---|---|
| `actions` 缺失或不是非空数组 | `DELEGATION_SCOPE_REQUIRED` |
| `object_types` 缺失或不是非空数组 | `DELEGATION_SCOPE_REQUIRED` |
| 任一动作不是字符串 | `DELEGATION_ACTION_INVALID` |
| 动作不在平台 Action 枚举中 | `DELEGATION_ACTION_INVALID` |
| 动作被标记为不可委托 | `DELEGATION_ACTION_NOT_DELEGABLE` |
| 对象类型中包含非法非空字符串 | `DELEGATION_OBJECT_TYPE_INVALID` |
| `reason` 为空 | `DELEGATION_REASON_REQUIRED` |
| 过期时间早于当前时间 | `DELEGATION_EXPIRY_IN_PAST` |
| 委派目标不存在 | `DELEGATION_DELEGATE_NOT_FOUND` |
| 委派目标不是 AGENT | `DELEGATION_DELEGATE_NOT_AGENT` |
| 委派目标 inactive | `DELEGATION_DELEGATE_INACTIVE` |
| 数据库 CHECK 约束失败 | `DELEGATION_INVALID` |
| 委派不存在 | `DELEGATION_NOT_FOUND` |
| 委派已撤销 | `DELEGATION_ALREADY_REVOKED` |

```mermaid
sequenceDiagram
    participant Client as "调用方"
    participant Api as "委派路由"
    participant Kernel as "内核授权"
    participant DB as "PostgreSQL"
    participant Audit as "审计记录"

    Client->>Api: POST /api/v1/delegations
    Api->>Api: 解析载荷与参数
    Api->>Kernel: 验证 WRITE_RECORD 与人类主体
    Kernel-->>Api: 通过或未通过
    Api->>DB: 查找委派目标 actor
    DB-->>Api: actor 信息
    Api->>Api: 去重 actions 与 object_types
    Api->>DB: 插入委派行
    DB-->>Api: 写入成功
    Api->>Audit: DELEGATION_CREATED
    Audit-->>Api: 审计完成
    Api-->>Client: 201 与委派响应
```

**图表来源**
- [crates/qms-api/src/routes/delegations.rs:1-30](file://crates/qms-api/src/routes/delegations.rs#L1-L30)
- [crates/qms-api/src/routes/delegations.rs:216-280](file://crates/qms-api/src/routes/delegations.rs#L216-L280)
- [crates/qms-api/src/routes/delegations.rs:281-340](file://crates/qms-api/src/routes/delegations.rs#L281-L340)

**Section sources**
- [crates/qms-api/src/routes/delegations.rs:1-60](file://crates/qms-api/src/routes/delegations.rs#L1-L60)
- [crates/qms-api/src/routes/delegations.rs:200-260](file://crates/qms-api/src/routes/delegations.rs#L200-L260)
- [crates/qms-api/src/routes/delegations.rs:261-320](file://crates/qms-api/src/routes/delegations.rs#L261-L320)
- [crates/qms-api/src/routes/delegations.rs:341-420](file://crates/qms-api/src/routes/delegations.rs#L341-L420)
- [crates/qms-api/src/error.rs:1-121](file://crates/qms-api/src/error.rs#L1-L121)

## Agent 引用方式与身份断言

Agent 不暴露自己的业务账号名称，也不构造委派对象。调用格式如下：

- 标准身份：通过 `Authorization: Bearer <token>` 建立 `AuthContext`。
- 委派引用：添加请求头 `X-Act-As-Delegation: <UUID>`。
- ID 一致性：当前内核授权仍通过 `actor.id` 与委派记录的 `delegate_actor_id` 比对。

中间件只在以下情况继续后续处理：

1. 请求头中的值是合法的 UUID；
2. 通过当前租户隔离的 `load_delegation` 能查到该委派；
3. 委派被装载进 `RequestCtx.act_as`。

如果 UUID 无效，会记录 `SECURITY_DELEGATION_REJECTED` 审计事件，返回 `INVALID_DELEGATION_REFERENCE`。如果委派 id 在当前租户找不到，也会记录相应的拒绝审计。

需要注意的是：

- 中间件装载委派只做引用解析；
- `X-Tenant-ID` 与 `X-ACTOR-ID` 等请求头不允许调用方自行伪造；
- 最终的 Gate 判定、action 覆盖、对象类型、有效性仍在 `authorize_delegated` 中重新检查。

**Section sources**
- [crates/qms-api/src/middleware.rs:30-60](file://crates/qms-api/src/middleware.rs#L30-L60)
- [crates/qms-api/src/middleware.rs:140-220](file://crates/qms-api/src/middleware.rs#L140-L220)

## 从行数据到内存委派对象

`load_delegation` 承担数据库行到内存对象的还原，其逻辑顺序值得特别注意：

1. 以租户上下文开始事务。
2. 按委派 id 和租户查询行。
3. 找到委派后，用 `select_one` 查询并 JOIN `actors` 表获取委派方的租户、kind、display_name、max_gate、roles、allowed_source_systems。
4. 解析 `actions` 数组。解析失败的 Action 会被丢弃，而不是让整个委派失效。这是一种“宁窄勿宽”的设计：未知动作无法匹配任何请求，只会缩小可用权限。
5. 用 `build_actor` 构建委派方 Actor。
6. 生成内核 `Delegation` 结构，其中 `revoked` 由 `revoked_at` 是否为空得到。

### 有效期判定

活跃条件由 `authorize_delegated` 使用：

- `revoked_at` 非空时，委派无效；
- `expires_at` 早于当前时间时，委派无效；
- action 必须出现在委派动作集合中；
- object_type 必须出现在委派对象类型集合中；
- 委派方 max_gate 必须不低于 Action 所需的 Gate。

因此，`expires_at` 控制长期有效期，`revoked_at` 控制短期即时收回。两者共同决定授权是否有效。

```mermaid
classDiagram
    class Delegation {
        +uuid id
        +Actor delegator
        +uuid delegate_actor_id
        +Vec<Action> actions
        +Vec<string> object_types
        +DateTime expires_at
        +bool revoked
    }

    class Actor {
        +uuid id
        +uuid tenant_id
        +IdentityKind kind
        +string display_name
        +Vec~string~ roles
        +Gate max_gate
        +Vec~string~ allowed_source_systems
    }

    class Denial {
        +requires_security_audit()
        +code()
        +message()
    }

    Delegation --> Actor : "包含委派方"
    Denial ..> Delegation : "在委派授权失败时使用"
```

**图表来源**
- [crates/qms-kernel/src/gate.rs:100-160](file://crates/qms-kernel/src/gate.rs#L100-L160)
- [crates/qms-kernel/src/gate.rs:200-260](file://crates/qms-kernel/src/gate.rs#L200-L260)
- [crates/qms-kernel/src/gate.rs:260-340](file://crates/qms-kernel/src/gate.rs#L260-L340)

**Section sources**
- [crates/qms-api/src/routes/delegations.rs:60-160](file://crates/qms-api/src/routes/delegations.rs#L60-L160)
- [crates/qms-kernel/src/gate.rs:100-160](file://crates/qms-kernel/src/gate.rs#L100-L160)
- [crates/qms-kernel/src/gate.rs:340-420](file://crates/qms-kernel/src/gate.rs#L340-L420)

## 审计记录与幂等处理要点

### 审计

系统至少记录三类审计事件：

| 事件 | 触发时机 | 类别 |
|---|---|---|
| `DELEGATION_CREATED` | 成功创建委派 | SECURITY |
| `DELEGATION_REVOKED` | 成功撤销委派 | SECURITY |
| `ACT_AS_DELEGATION_USED` | Agent 通过委派发起可委托写动作 | SECURITY |
| `SECURITY_QUALIFICATION_BLOCKED` | 资格发现阻止审批 | SECURITY |
| `SECURITY_CALLER_CONTROLLED_IDENTITY_REJECTED` | 调用方试图伪造 tenant 或 actor | SECURITY |
| `SECURITY_DELEGATION_REJECTED` | 委派 id 非法或无法加载 | SECURITY |

授权辅助函数还会根据 `Denial.requires_security_audit()` 决定失败分支是否需要审计。所有委派拒绝分支都明确要求安全审计，包括委派不匹配、租户不匹配、过期、撤销、非人类委派方、作用域不匹配与对象超范围。

### 幂等

委派接口整体遵循平台的幂等模式：

- 创建委派接受 dry-run；
- 创建委派在事务内写入数据后再写审计；
- 撤销委派在同一事务中更新 `revoked_at` 并写审计；
- 幂等键机制由平台通用的 `Idempotency-Key` 基础设施负责（参见仓库中与 outbox、source、idempotency 相关的迁移与模块）；
- 取消请求头伪造同样受到审计记录保护。

### 典型请求示例

#### 创建委派

```json
POST /api/v1/delegations
Authorization: Bearer <人类QA令牌>
Content-Type: application/json

{
  "delegate_actor_id": "<agent_actor_id>",
  "actions": ["WRITE_RECORD"],
  "object_types": ["QUALITY_EVENT"],
  "expires_at": "2026-12-10T12:00:00Z",
  "reason": "允许起草 agent 在本事件上修订严重度",
  "dry_run": false
}
```

#### Agent 修改记录并携带委派引用

```http
PATCH /api/v1/events/<event_id>
Authorization: Bearer <agent_token>
If-Match: "<version>"
X-Act-As-Delegation: <delegation_uuid>
Content-Type: application/json

{
  "changes": {"severity": "CRITICAL"},
  "reason_for_change": "在委派范围内升级严重度",
  "dry_run": false
}
```

#### 撤销委派

```json
POST /api/v1/delegations/<delegation_uuid>/revoke
Authorization: Bearer <人类QA令牌>
Content-Type: application/json

{
  "reason": "验收结束，撤销委派",
  "dry_run": false
}
```

**Section sources**
- [crates/qms-api/src/routes/delegations.rs:281-340](file://crates/qms-api/src/routes/delegations.rs#L281-L340)
- [crates/qms-api/src/routes/delegations.rs:341-448](file://crates/qms-api/src/routes/delegations.rs#L341-L448)
- [crates/qms-api/src/routes/mod.rs:95-140](file://crates/qms-api/src/routes/mod.rs#L95-L140)
- [crates/qms-api/src/routes/mod.rs:140-220](file://crates/qms-api/src/routes/mod.rs#L140-L220)
- [crates/qms-kernel/src/gate.rs:200-220](file://crates/qms-kernel/src/gate.rs#L200-L220)
- [crates/qms-api/tests/act_as_delegation.rs:1-200](file://crates/qms-api/tests/act_as_delegation.rs#L1-L200)
- [apps/web/e2e/act-as-delegation.spec.ts:1-146](file://apps/web/e2e/act-as-delegation.spec.ts#L1-L146)

## 依赖关系分析

```mermaid
graph LR
    Delegations["delegations.rs"]
    Middleware["middleware.rs"]
    RoutesMod["routes/mod.rs"]
    Gate["gate.rs"]
    Error["error.rs"]
    Migration["act_as_delegations.sql"]

    Delegations --> Middleware
    Delegations --> Gate
    Delegations --> Error
    Middleware --> Gate
    RoutesMod --> Gate
    RoutesMod --> Middleware
    RoutesMod --> Error
    Delegations --> Migration
    Gate --> Error
```

**图表来源**
- [crates/qms-api/src/routes/delegations.rs:1-40](file://crates/qms-api/src/routes/delegations.rs#L1-L40)
- [crates/qms-api/src/middleware.rs:1-40](file://crates/qms-api/src/middleware.rs#L1-L40)
- [crates/qms-api/src/routes/mod.rs:1-60](file://crates/qms-api/src/routes/mod.rs#L1-L60)
- [crates/qms-kernel/src/gate.rs:1-60](file://crates/qms-kernel/src/gate.rs#L1-L60)
- [crates/qms-api/src/error.rs:1-40](file://crates/qms-api/src/error.rs#L1-L40)
- [migrations/20261205000002_act_as_delegations.sql:1-15](file://migrations/20261205000002_act_as_delegations.sql#L1-L15)

**Section sources**
- [crates/qms-api/src/routes/delegations.rs:1-60](file://crates/qms-api/src/routes/delegations.rs#L1-L60)
- [crates/qms-api/src/routes/mod.rs:60-120](file://crates/qms-api/src/routes/mod.rs#L60-L120)
- [crates/qms-kernel/src/gate.rs:60-160](file://crates/qms-kernel/src/gate.rs#L60-L160)

## 性能注意事项

- 创建委派与撤销委派都在单条事务中执行，避免“已写入委派但未审计”的不一致。
- 删除 `SELECT ... WHERE id = $1 AND tenant_id = $2` 配合主键与租户过滤，查询代价较低。
- 委托列表使用 `LIMIT` 限制返回行数，防止一次性拉出全部历史委派。
- 索引集中在 `(tenant_id, delegate_actor_id)` 与 `(tenant_id, delegator_actor_id)`，用于按租户聚合委派。
- `actions` 与 `object_types` 的应用层去重避免重复写入语义相同的值。
- 解析失败的 `actions` 条目被静默丢弃，这样个别非法动作不会影响整个委派的可用性。
- 超时风险主要来自数据库锁与跨租户 JOIN。应确保租户常量保持一致，并避免长时间持锁。

[本节提供一般性指导，不直接分析具体实现代码，因此不附“章节来源”]

## 常见排障

### 使用了已撤销的委派

现象：Agent 收到 `DELEGATION_REVOKED`。

排查步骤：

1. 确认 `revoked_at` 是否已设置；
2. 检查是否有管理员或人类主体调用过撤销接口；
3. 查看审计记录中的 `DELEGATION_REVOKED`，定位撤销时间与原因；
4. 重新申请新的有效委派，而非复用旧 id。

### 超出委派者自身的 Gate

现象：返回 `INSUFFICIENT_GATE`，例如要求 G2 但实际只有 G1。

排查步骤：

1. 查看委托方的 `max_gate`；
2. 确认委派确实由拥有足够 gate 的人类授予；
3. 不要把低 gate 的 actor 当作委派授予人。

### 未知的 action

现象：`DELEGATION_ACTION_INVALID`。

排查步骤：

1. 确认 `actions` 使用的是大写 Action 名称；
2. 确认动作属于平台 Action 枚举；
3. 确认该动作被 `delegable` 允许。

### 跨租户查询失败

现象：创建或撤销时提示委派不存在。

排查步骤：

1. 确认请求中的委派 id 属于当前租户；
2. 确认 `load_delegation` 与列表接口都使用同一个租户上下文；
3. 检查 RLS 策略是否仍然按 `qms_current_tenant()` 隔离。

### Agent 未携带委派

现象：返回 `AGENT_NOT_PERMITTED`。

排查步骤：

1. 确认请求头 `X-Act-As-Delegation` 存在；
2. 确认值为合法 UUID；
3. 确认委派未被撤销或过期；
4. 确认委派动作与对象类型匹配当前请求；
5. 检查审计链中是否存在 `SECURITY_DELEGATION_REJECTED` 或 `ACT_AS_DELEGATION_USED`。

### 试图委派 G3 或保护动作

现象：`AGENT_G3_REJECTED` 或 `AGENT_NOT_PERMITTED`。

排查步骤：

1. 确认 `actions` 中不含 `SIGN`、`CLOSE_RECORD`、`RELEASE`、`START_RECALL` 等动作；
2. 理解委派不能解锁高门限或保护动作；
3. 对这类操作保持人类直接授权路径。

**Section sources**
- [crates/qms-kernel/src/gate.rs:200-260](file://crates/qms-kernel/src/gate.rs#L200-L260)
- [crates/qms-kernel/src/gate.rs:260-340](file://crates/qms-kernel/src/gate.rs#L260-L340)
- [crates/qms-kernel/tests/act_as_delegation.rs:1-332](file://crates/qms-kernel/tests/act_as_delegation.rs#L1-L332)
- [crates/qms-api/src/routes/delegations.rs:200-448](file://crates/qms-api/src/routes/delegations.rs#L200-L448)
- [crates/qms-api/src/middleware.rs:140-220](file://crates/qms-api/src/middleware.rs#L140-L220)
- [apps/web/e2e/act-as-delegation.spec.ts:1-146](file://apps/web/e2e/act-as-delegation.spec.ts#L1-L146)

## 结论

Act-As 委托的核心价值在于把“谁能写”的决策保留在服务器端，而 Agent 只需携带一个不可伪造的委派引用。它在数据库层提供非空、不相等与有效期约束，在中间件层拒绝无效的委派引用，在内核层逐项检查接收方、租户、人类委派方、撤销、有效期、动作、对象类型和委派者的 gate。

对于合规与安全团队而言，最重要的三件事是：

1. 只在必要时授予最少动作和最少对象类型；
2. 明确设置 `expires_at`，并在不再需要时立即调用撤销接口；
3. 把委派授予、委派使用与委派拒绝都纳入审计跟踪，以便事后归因。

只要坚持“委派仅扩展有限 G2 写入”，就能在不引入无边界身份假设的前提下，让受控代理参与业务生命周期，同时保持高门槛操作始终停留在人类责任边界内。