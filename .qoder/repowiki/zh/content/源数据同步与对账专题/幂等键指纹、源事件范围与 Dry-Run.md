# 幂等键指纹、源事件范围与 Dry-Run

<cite>
**本文引用的文件 **
- [平台核心迁移](file://migrations/20261205000001_platform_core.sql)
- [Outbox 投递与死信迁移](file://migrations/20261205000004_outbox_delivery.sql)
- [Idempotency 源事件作用域迁移](file://migrations/20261206000019_idempotency_source_event_scope.sql)
- [内核幂等指纹实现](file://crates/qms-kernel/src/idempotency.rs)
- [API 中间件链与幂等拦截](file://crates/qms-api/src/middleware.rs)
- [幂等性与 dry-run 集成测试](file://crates/qms-api/tests/idempotency_and_dry_run.rs)
- [Web E2E 幂等源事件作用域用例](file://apps/web/e2e/idempotency-scope.spec.ts)
- [Web E2E 通用 API 辅助程序](file://apps/web/e2e/support/api.ts)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：请求与错误示例](#附录请求与错误示例)

## 引言

幂等性（idempotency）用于保证“同一份业务操作只生效一次”，即使客户端或服务侧出现网络重试、消息重放或 Outbox 延迟。`idempotency-key` 是客户端提供的稳定标识；真正的判定依据则是请求方法、路径和负载字节组成的指纹。

本次文档重点说明四件事：

- 幂等键在数据库中的租户级唯一语义，以及 `source_event_scope` 如何把幂等键约束到“某个具体源事件”。
- `Idempotency-Key` 请求头如何变成指纹，以及如何拒绝负载变更后的复用。
- 幂等拦截点位于写入中间件层，dry-run 模式跳过落库但仍参与指纹校验。
- 幂等键的生命周期、失败回滚释放策略，以及与 Outbox 回执重试的配合。

该设计特别关注制药质量系统中的典型风险：同步导入通道把外部批号数据以相同 `source_record_id` 反复送达时，不能因为重复提交而重复生成质量事件，但也不能让不同批次的数据悄悄共享同一个幂等键。

## 项目结构

幂等性与 dry-run 语义横跨三层：

| 层级 | 职责 | 相关文件 |
|---|---|---|
| 数据库 | 通过 `tenant_id + key` 主键防止并发写冲突，并通过 `source_event_scope` 记录来源事件 | [平台核心迁移](file://migrations/20261205000001_platform_core.sql)、[Idempotency 源事件作用域迁移](file://migrations/20261206000019_idempotency_source_event_scope.sql) |
| Rust API 层 | 读取 `Idempotency-Key`、计算指纹、执行 claim / 冲突判断 / 结果回填 | [API 中间件链与幂等拦截](file://crates/qms-api/src/middleware.rs) |
| Rust 内核层 | 提供不可变的请求指纹算法 | [内核幂等指纹实现](file://crates/qms-kernel/src/idempotency.rs) |
| 测试层 | 验证同 key 同 payload、payload 冲突、源事件范围、dry-run 不消耗 key | [幂等性与干跑集成测试](file://crates/qms-api/tests/idempotency_and_dry_run.rs) |
| Web E2E | 从浏览器端到后端 HTTP 接口验证响应信封、replayed 标记和审计报警 | [Web E2E 幂等源事件作用域用例](file://apps/web/e2e/idempotency-scope.spec.ts)、[Web E2E 通用 API 辅助程序](file://apps/web/e2e/support/api.ts) |

```mermaid
graph TB
    A["HTTP 客户端"]
    B["Axum 路由"]
    C["request_id_middleware"]
    D["auth_middleware"]
    E["idempotency_middleware"]
    F["业务处理器"]
    G["qms_kernel::idempotency::fingerprint"]
    H["idempotency_keys 表"]
    I["源数据与副作用落库"]

    A --> B
    B --> C
    C --> D
    D --> E
    E --> G
    E --> H
    E --> F
    F --> I
    E -->|"写入 response_status<br/>response_body"| H
```

**图表来源 **
- [API 中间件链与幂等拦截:110-190](file://crates/qms-api/src/middleware.rs#L110-L190)
- [API 中间件链与幂等拦截:330-534](file://crates/qms-api/src/middleware.rs#L330-L534)
- [内核幂等指纹实现:1-18](file://crates/qms-kernel/src/idempotency.rs#L1-L18)
- [Idempotency 源事件作用域迁移:1-9](file://migrations/20261206000019_idempotency_source_event_scope.sql#L1-L9)

**小节来源 **
- [API 中间件链与幂等拦截:1-534](file://crates/qms-api/src/middleware.rs#L1-L534)
- [内核幂等指纹实现:1-18](file://crates/qms-kernel/src/idempotency.rs#L1-L18)
- [幂等性与干跑集成测试:1-385](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L1-L385)

## 核心组件

### idempotency_keys 表的租户级主键语义

`INSERT ... ON CONFLICT (tenant_id, key) DO NOTHING` 是幂等性的第一道防线。它保证同一租户下同一个 `idempotency-key` 在同一时刻只能被一个请求抢占式地 claim。

| 列名 | 语义 |
|---|---|
| `tenant_id` | 多租户隔离的第一维度；跨租户不应互相消费对方的幂等键 |
| `key` | 客户端提供的 `Idempotency-Key` 原始字符串 |
| `method` | 用于区分相同 key 出现在不同 HTTP 方法上 |
| `path` | 用于区分相同 key 出现在不同端点 |
| `fingerprint` | HTTP 方法、路径与原始 body 字节组合出的 SM3 十六进制摘要 |
| `source_event_scope` | “系统:事件ID”字符串，例如 `LIMS:LIMS-SCOPE-0001` |
| `response_status` | 成功时的原始 HTTP 状态码；为空表示仍在处理中 |
| `response_body` | 成功后返回给调用方的序列化 JSON |
| `created_at` / `updated_at` | 创建时间与最后回填时间 |

新增的 `source_event_scope` 列并不改变主键本身；主键仍然是 `(tenant_id, key)`。它的价值在于：当同一个 key 第二次被使用时，系统能够回答“这个幂等键最早是为哪个源事件保留的”。

**小节来源 **
- [Idempotency 源事件作用域迁移:1-9](file://migrations/20261206000019_idempotency_source_event_scope.sql#L1-L9)
- [API 中间件链与幂等拦截:344-403](file://crates/qms-api/src/middleware.rs#L344-L403)
- [平台核心迁移:1-200](file://migrations/20261205000001_platform_core.sql#L1-L200)

### source_event_scope 的作用域构造

中间件会尝试从请求体中提取幂等作用域：

1. 取出 `source_system`；去掉首尾空白后若为空则丢弃。
2. 依次检查 `source_record_id`、`source_event_id`、`command_id`，使用第一个非空字符串作为事件标识。
3. 最终拼接为 `system:event` 形式。

如果上述任一字段缺失或为空，`source_event_scope` 整体为 `None`，并作为 NULL 存入 `idempotency_keys`。此时幂等键不再具备“特定源事件绑定”的额外信息，但冲突检测和指纹比对行为不会崩溃。

| 输入场景 | 结果作用域 |
|---|---|
| `source_system = "LIMS"` 且 `source_record_id = "X"` | `"LIMS:X"` |
| `source_system = ""` | `NULL` |
| `source_record_id` 存在但其他两个候选不存在 | `"LIMS:" + source_record_id` |
| 所有候选字段都缺少 | `NULL` |
| 非源数据写入请求没有这些字段 | `NULL` |

这种宽松解析的好处是：人类管理接口、召回接口、验收门控等非同步数据通道仍然可以使用幂等键，只是在冲突告警中看到的 `existing_source_event_scope` 可能为 `null`。

**小节来源 **
- [API 中间件链与幂等拦截:246-268](file://crates/qms-api/src/middleware.rs#L246-L268)

### Idempotency-Key 到指纹的映射流程

指纹不是对整条业务负载做简单哈希，而是先构造一段有序字节序列：

```text
方法字节 + "\n" + 路径字节 + "\n" + 完整请求体字节
```

随后对整个缓冲区计算 SM3 十六进制摘要。

这意味着以下任何变化都会产生新的指纹：

| 变化内容 | 是否影响指纹 | 原因 |
|---|---|---|
| 请求体中任意字节 | 是 | 原始字节直接进入摘要 |
| HTTP 路径 | 是 | 路径参与构造 |
| HTTP 方法 | 是 | 方法参与构造 |
| 请求体字段顺序 | 取决于序列化器 | 指纹对原始 JSON 字节敏感 |
| 请求头 | 否 | 幂等指纹只包含 method、path、body |
| 客户端时间戳 | 是 | 时间戳属于 request body 字节 |
| `dry_run` 字段 | 是 | `dry_run=true` 的请求体会改变指纹值 |

```mermaid
flowchart TD
    A["收到写请求"] --> B["读取 Idempotency-Key 请求头"]
    B --> C{"key 是否为空？"}
    C -->|是| D["返回 IDEMPOTENCY_KEY_REQUIRED"]
    C -->|否| E["缓冲原始 body 字节"]
    E --> F["调用 fingerprint(method, path, body)"]
    F --> G["得到 SM3 十六进制指纹"]
    G --> H["根据 dry_run 决定后续分支"]
    D --> I["结束"]
    H --> I
```

**小节来源 **
- [内核幂等指纹实现:1-18](file://crates/qms-kernel/src/idempotency.rs#L1-L18)
- [API 中间件链与幂等拦截:331-380](file://crates/qms-api/src/middleware.rs#L331-L380)

## 架构总览

幂等拦截发生在认证之后、业务处理器之前，形成“认证 → 权限作用域 → 幂等 claim → handler → 结果回填”的顺序。

```mermaid
sequenceDiagram
    participant Client as "HTTP 客户端"
    participant RequestId as "请求 ID 中间件"
    participant Auth as "认证中间件"
    participant Idem as "幂等中间件"
    participant Kernel as "内核指纹模块"
    participant DB as "idempotency_keys 表"
    participant Handler as "业务处理器"

    Client->>RequestId: POST /api/v1/source-records<br/>Idempotency-Key
    RequestId->>Auth: 传递带 x-request-id 的请求
    Auth->>Idem: 已通过身份与委托检查
    Idem->>Kernel: fingerprint(method, path, body)
    Kernel-->>Idem: 十六进制指纹
    Idem->>DB: INSERT ... ON CONFLICT DO NOTHING
    DB-->>Idem: claimed 标志
    alt 未抢占成功
        Idem->>DB: 查询已有 fingerprint<br/>response_status<br/>source_event_scope
        DB-->>Idem: 已存在记录
        Idem->>Idem: 比较指纹或查找结果
        Idem-->>Client: 201 + x-idempotent-replay<br/>或 409 冲突
    else 抢占成功
        Idem->>Handler: 执行业务逻辑
        alt dry_run 或失败
            Idem-->>Client: 直接返回结果
        else 成功
            Idem->>DB: UPDATE response_status<br/>response_body
            Idem-->>Client: 正常业务响应
        end
    end
```

**图表来源 **
- [API 中间件链与幂等拦截:330-534](file://crates/qms-api/src/middleware.rs#L330-L534)
- [内核幂等指纹实现:9-17](file://crates/qms-kernel/src/idempotency.rs#L9-L17)
- [幂等性与干跑集成测试:20-80](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L20-L80)

中间件会对 GET、HEAD、OPTIONS 及公开路径跳过幂等检测，因此只拦截真正的写操作。

**小节来源 **
- [API 中间件链与幂等拦截:340-365](file://crates/qms-api/src/middleware.rs#L340-L365)

## 详细组件分析

### Idempotency-Key 生命周期与控制流

幂等键的状态由三次关键数据库访问组成：

1. **Claim**。使用 `ON CONFLICT DO NOTHING` 插入行，并返回是否取得插入权。
2. **冲突或无 claim 时的查询**。如果另一个事务先拿到了 claim，则按指纹匹配或已缓存结果返回。
3. **成功回填**。handler 返回成功响应后，更新 `response_status` 和 `response_body`。

若请求在非成功路径返回，或者成功回填因行不存在而失败，代码会释放 claim：删除那些 `response_status IS NULL` 的行。这样可以避免“处理中途失败导致 key 长期处于进行中”的问题。

```mermaid
stateDiagram-v2
    [*] --> Claiming : "开始幂等 check"
    Claiming --> Replaying : "CONFLICT<br/>已有已缓存结果"
    Claiming --> InProgress : "CONFLICT<br/>尚未产生结果"
    Claiming --> Handled : "CLAIM 成功"
    Handled --> DryRunDone : "dry_run=true"
    Handled --> Releasing : "handler 非成功"
    Handled --> Storing : "handler 成功"
    Replaying --> [*]
    InProgress --> [*]
    DryRunDone --> [*]
    Releasing --> Released : "删除 response_status=NULL 的行"
    Released --> [*]
    Storing --> Stored : "UPDATE response_status 成功"
    Storing --> Released : "UPDATE 受影响行数异常"
    Stored --> [*]
```

**图表来源 **
- [API 中间件链与幂等拦截:344-534](file://crates/qms-api/src/middleware.rs#L344-L534)

| 阶段 | 触发条件 | 数据库影响 | 对外表现 |
|---|---|---|---|
| claim | 非公共路径、需要鉴权的写请求 | INSERT 占位行 | 继续处理 |
| replay | fingerprint 与已有记录一致 | 无 | 201 + `x-idempotent-replay: true` |
| in-progress | 有记录但 `response_status` 或 `response_body` 为空 | 无 | 409 `IDEMPOTENCY_KEY_IN_PROGRESS` |
| conflict | fingerprint 不一致 | 无 | 409 `IDEMPOTENCY_KEY_CONFLICT` + SECURITY 告警 |
| success-store | handler 成功 | 填充结果 | 透传 handler 响应 |
| release-failure | handler 失败 | DELETE `response_status IS NULL` | 透传失败响应 |

**小节来源 **
- [API 中间件链与幂等拦截:381-534](file://crates/qms-api/src/middleware.rs#L381-L534)
- [幂等性与干跑集成测试:82-124](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L82-L124)

### 源数据导入通道的幂等拦截位置

源数据入口包括 `/api/v1/source-records`，其典型请求体包含：

- `source_system`
- `source_record_id`
- `sync_run_id`
- `object_type`
- `payload`
- `dry_run`

对于这类请求，幂等拦截位于：

1. `request_id_middleware`：写入 `x-request-id`，并把失败响应统一成平台错误信封。
2. `auth_middleware`：解析 bearer token、注入服务器端上下文，并拒绝客户端伪造的 tenant/actor 标识。
3. `idempotency_middleware`：解析 `Idempotency-Key`、计算指纹、claim 行、等待结果或回填。
4. 业务处理器接收带有 `RawBody` 扩展的请求体。
5. 外层再回到 `request_id_middleware` 的错误信封包裹阶段。

```mermaid
flowchart TD
    A["请求进入 Axum"] --> B["request_id_middleware"]
    B --> C["auth_middleware"]
    C --> D{"GET/HEAD/OPTIONS<br/>或公开路径？"}
    D -->|是| H["绕过幂等"]
    D -->|否| E["idempotency_middleware"]
    E --> F{"Idempotency-Key 为空？"}
    F -->|是| G["400 IDEMPOTENCY_KEY_REQUIRED"]
    F -->|否| K["计算指纹并 claim"]
    K --> L{"claimed？"}
    L -->|否| M{"存在已完成结果？"}
    M -->|是| N["201 + x-idempotent-replay"]
    M -->|否| O{"指纹一致？"}
    O -->|否| P["409 冲突 + SECURITY 告警"]
    O -->|是| Q["409 IDEMPOTENCY_KEY_IN_PROGRESS"]
    L -->|是| R["运行业务 handler"]
    R --> S{"dry_run？"}
    S -->|是| T["返回预期预览"]
    S -->|否| U{"handler 成功？"}
    U -->|否| V["释放 claim"]
    U -->|是| W["回填 response_status<br/>response_body"]
```

**图表来源 **
- [API 中间件链与幂等拦截:110-190](file://crates/qms-api/src/middleware.rs#L110-L190)
- [API 中间件链与幂等拦截:330-534](file://crates/qms-api/src/middleware.rs#L330-L534)
- [Web E2E 通用 API 辅助程序:79-135](file://apps/web/e2e/support/api.ts#L79-L135)

### Dry-Run 语义

`dry_run` 是从请求体 JSON 顶层 `dry_run` 布尔值读出的开关。它的作用是：

| 场景 | `dry_run=false` | `dry_run=true` |
|---|---|---|
| 是否计算指纹 | 是 | 是 |
| 是否 claim 幂等行 | 否 | 否 |
| 是否执行业务 handler | 是 | 是 |
| 是否写入源数据或副作用 | 依赖 handler 实现 | 期望仅返回预期副作用 |
| 是否更新 `idempotency_keys` | 成功时更新 | 不更新 |
| 是否允许原幂等 key 继续重用 | 会占用 key | 不会消费 key |
| 是否产生审计记录 | 由上层业务控制 | 用例期望不产生审计记录 |

dry-run 的幂等 key 不占用持久化资源，因此测试中先用 `dry_run=true` 预检、再用相同 key 真正提交不会被拒绝。这也意味着 dry-run 更适合作为“校验+预览”通道，而不是“真实幂等提交”的同义替换。

当前测试还断言 dry-run 不产出审计记录，但 dry-run 的“真实副作用边界”最终由具体 handler 实现；幂等层只负责不回填幂等结果行。

**小节来源 **
- [API 中间件链与幂等拦截:227-236](file://crates/qms-api/src/middleware.rs#L227-L236)
- [API 中间件链与幂等拦截:487-505](file://crates/qms-api/src/middleware.rs#L487-L505)
- [幂等性与干跑集成测试:243-385](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L243-L385)

### 与 Outbox 回执重试的配合

Outbox 投递通道使用 `outbox_messages` 表，并通过新增值维护最后一次错误和死亡投递时间：

| 列名 | 用途 |
|---|---|
| `last_error` | 记录最近一次投递失败的错误文本 |
| `dead_lettered_at` | 达到重试上限时的死亡投递时间 |

与幂等键的配合方式如下：

- API 层用 `Idempotency-Key` 防止“一次写入产生两条源记录”。
- Outbox 消费者可以基于 `outbox_messages.id` 或业务唯一键进行去重，防止“同一事件重复投递”。
- 当 handler 返回失败时，幂等中间件会释放 claim，使得客户端重新携带同一 `Idempotency-Key` 重试时能重新执行。
- 当 handler 已成功并回填 `response_status` 与 `response_body` 后，Outbox 再次投递相同请求会被幂等层直接返回缓存结果。

```mermaid
sequenceDiagram
    participant Client as "外部源系统"
    participant API as "写 API"
    participant Store as "源记录存储"
    participant Outbox as "Outbox 消息"
    participant Worker as "Outbox 工作进程"

    Client->>API: POST /api/v1/source-records<br/>Idempotency-Key
    API->>Store: 插入源记录
    API->>Store: 触发 Outbox 消息
    API-->>Client: 201 Created
    Note over Client,API: 首次幂等提交完成
    Client->>API: 重试同一 Idempotency-Key
    API->>API: 指纹匹配 + 已回填结果
    API-->>Client: 201 + x-idempotent-replay
    Worker->>Outbox: 扫描待投递消息
    Outbox-->>Worker: outbox_messages
    Worker->>Client: 投递回执
    Client->>API: 记录投递结果
```

**图表来源 **
- [Outbox 投递与死信迁移:1-6](file://migrations/20261205000004_outbox_delivery.sql#L1-L6)
- [API 中间件链与幂等拦截:506-534](file://crates/qms-api/src/middleware.rs#L506-L534)
- [Web E2E 通用 API 辅助程序:137-145](file://apps/web/e2e/support/api.ts#L137-L145)

## 依赖关系分析

```mermaid
graph LR
    MW["middleware.rs"] --> FP["kernel idempotency.rs"]
    MW --> SQL["PostgreSQL"]
    TEST["integration test"] --> MW
    E2E["Playwright spec"] --> MW
    MIG1["platform_core.sql"] --> SQL
    MIG2["idempotency_source_event_scope.sql"] --> SQL
    MIG3["outbox_delivery.sql"] --> SQL
```

**图表来源 **
- [API 中间件链与幂等拦截:1-20](file://crates/qms-api/src/middleware.rs#L1-L20)
- [内核幂等指纹实现:1-18](file://crates/qms-kernel/src/idempotency.rs#L1-L18)
- [平台核心迁移:1-200](file://migrations/20261205000001_platform_core.sql#L1-L200)
- [Idempotency 源事件作用域迁移:1-9](file://migrations/20261206000019_idempotency_source_event_scope.sql#L1-L9)
- [Outbox 投递与死信迁移:1-6](file://migrations/20261205000004_outbox_delivery.sql#L1-L6)

依赖特征可概括为：

| 关系 | 说明 |
|---|---|
| 中间件对内核单向依赖 | 只调用 `fingerprint`，不包含反过来的引用 |
| 数据库通过迁移集中定义 | 幂等表与 outbox 列分别通过独立迁移增加 |
| 测试同时覆盖 Rust 集成层和 Playwright 端到端 | 同一行为有多层验收证据 |
| API 层封装平台错误信封 | 失败路径统一带上 `code`、`message`、`details`、`request_id` |

**小节来源 **
- [API 中间件链与幂等拦截:1-20](file://crates/qms-api/src/middleware.rs#L1-L20)
- [Web E2E 通用 API 辅助程序:79-145](file://apps/web/e2e/support/api.ts#L79-L145)

## 性能考量

幂等检查的关键路径是一次加锁 insert，然后是可选的选择查询与可选的 update。主要成本不在指纹计算，而在数据库锁竞争。

| 因素 | 影响 | 建议 |
|---|---|---|
| 高并发相同 key | 多个事务争抢同一行 | 保持 key 粒度足够细，不要把不同业务的请求放在同一个 key 上 |
| fingerprint 内存分配 | 构造 method、path、body 临时缓冲区 | 通常远小于 8 MB 限定的请求体 |
| 失败释放 claim | 成功回填失败时会删除 `response_status IS NULL` 行 | 失败重试应当安全，但不要无限期留空行 |
| dry-run 跳过回填 | 不写结果列 | dry-run 更适合批量预检，不要把它当作真实提交的占位 |
| Outbox 回放 | 已有结果可立即返回 | 注意 `x-idempotent-replay` 标记应传给下游 |

最大 body 限制为 8 MiB，防止过大请求进入指纹计算和幂等存储。

**小节来源 **
- [API 中间件链与幂等拦截:11-15](file://crates/qms-api/src/middleware.rs#L11-L15)
- [API 中间件链与幂等拦截:406-456](file://crates/qms-api/src/middleware.rs#L406-L456)
- [API 中间件链与幂等拦截:487-534](file://crates/qms-api/src/middleware.rs#L487-L534)

## 故障排查指南

### 问题一：重复提交被拒绝

常见原因是调用了业务 handler 但 handler 自身也做了重复保护，或者上游系统在幂等失败路径重试了多次。排查顺序：

1. 确认是否真的使用了唯一的 `Idempotency-Key`。
2. 查看响应是否包含 `IDEMPOTENCY_KEY_CONFLICT` 或 `IDEMPOTENCY_KEY_IN_PROGRESS`。
3. 如果是 `IN_PROGRESS`，说明 claim 已被获取但尚未产生 `response_status`，通常表示上一次请求正在执行或已经失败但尚未回填。
4. 客户端应避免无限重试相同 key，除非明确知道上一次执行是否落库。

**小节来源 **
- [API 中间件链与幂等拦截:414-456](file://crates/qms-api/src/middleware.rs#L414-L456)

### 问题二：payload 变更后 key 仍被复用

如果客户端第一次提交后修改了字段，再使用旧 `Idempotency-Key` 重试，会触发 `IDEMPOTENCY_KEY_CONFLICT`，并且记录一条类别为 `SECURITY` 的审计报警：

- `action`: `SECURITY_IDEMPOTENCY_PAYLOAD_MISMATCH`
- `category`: `SECURITY`
- `payload.idempotency_key`
- `payload.path`
- `payload.existing_fingerprint`
- `payload.incoming_fingerprint`
- `payload.existing_source_event_scope`
- `payload.source_event_scope`

这说明“同样的 key 被用来提交两份不同的请求”。正确做法是让每次实际业务提交拥有唯一的幂等键，或者重新设计幂等语义——例如把 `source_event_scope` 纳入更严格的幂等键规范。

**小节来源 **
- [API 中间件链与幂等拦截:433-456](file://crates/qms-api/src/middleware.rs#L433-L456)
- [幂等性与干跑集成测试:126-180](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L126-L180)
- [Web E2E 幂等源事件作用域用例:52-106](file://apps/web/e2e/idempotency-scope.spec.ts#L52-L106)

### 问题三：source_event_scope 为空时的行为

当请求体缺少 `source_system`，或候选事件字段都不存在时，`source_event_scope` 会是 `null`。此时：

- 幂等键仍可被正常使用。
- 指纹冲突检测仍然有效。
- 冲突详情中的 `existing_source_event_scope` 或 `source_event_scope` 可能为 `null`。
- 告警仍能记录，只是无法精确指出“这条幂等键原本属于哪个源事件”。

因此，`source_event_scope` 不是强制必填字段，但它是诊断“误用幂等键”的重要线索。

**小节来源 **
- [API 中间件链与幂等拦截:246-268](file://crates/qms-api/src/middleware.rs#L246-L268)
- [API 中间件链与幂等拦截:433-456](file://crates/qms-api/src/middleware.rs#L433-L456)

### 问题四：dry-run 后真实提交报冲突

这种情况只有在 dry-run 与普通提交的 body 字节不一致时才会发生，因为两者会产生不同的指纹。避免方法是：

- dry-run 只用于预览，不使用真实幂等 key。
- 真实提交前复制 dry-run 的请求体，不要插入时间戳或自增字段后再提交。
- 若确实需要 dry-run 和真实提交共用 key，应使两者的序列化结果完全一致。

**小节来源 **
- [内核幂等指纹实现:9-17](file://crates/qms-kernel/src/idempotency.rs#L9-L17)
- [幂等性与干跑集成测试:313-336](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L313-L336)

### 问题五：Outbox 重试与幂等结果不一致

当 handler 成功但 `idempotency_keys` 回填失败时，代码会释放 claim，以便下一次重试真正执行。如果 Outbox 认为投递成功但幂等回填失败，应以 `outbox_messages.last_error` 和 `dead_lettered_at` 作为诊断入口，并考虑引入补偿流程。

**小节来源 **
- [API 中间件链与幂等拦截:506-534](file://crates/qms-api/src/middleware.rs#L506-L534)
- [Outbox 投递与死信迁移:1-6](file://migrations/20261205000004_outbox_delivery.sql#L1-L6)

## 结论

幂等性与 dry-run 在该系统中形成了分层契约：

- 主键 `(tenant_id, key)` 保证同一租户下的幂等抢占。
- `fingerprint` 保证同一 key 上的负载不可悄悄替换。
- `source_event_scope` 在不改动主键的前提下，把冲突告警提升到“哪个源事件被误复用”的粒度。
- dry-run 允许在不出错的路径上做校验与预览，但不消费幂等键。
- 失败路径释放 claim，成功路径回填结果，使 Outbox 重试与客户端重试都能收敛。

最佳实践是：

| 实践 | 理由 |
|---|---|
| 每个真实提交使用一次性幂等键 | 避免负载变更后冲突告警 |
| 在 `source_record_id` 等业务唯一键基础上生成 key | 提升 `source_event_scope` 的诊断价值 |
| dry-run 只做预检 | 它不承诺幂等结果回填 |
| Outbox 重试要尊重 `x-idempotent-replay` | 减少不必要的工作进程执行 |
| 监控 `SECURITY_IDEMPOTENCY_PAYLOAD_MISMATCH` | 这是误用幂等键的主要信号 |

**小节来源 **
- [Api 中间件链与幂等拦截:330-534](file://crates/qms-api/src/middleware.rs#L330-L534)
- [幂等性与干跑集成测试:20-385](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L20-L385)

## 附录：请求与错误示例

### 成功幂等提交

curl 示例结构：

```shell
curl --silent --show-error \
  --location "http://localhost:PORT/api/v1/source-records" \
  --header "Authorization: Bearer SOURCE_TOKEN" \
  --header "Content-Type: application/json" \
  --header "Idempotency-Key: unique-key-for-LIMS-0001" \
  --data '{
    "source_system": "LIMS",
    "source_record_id": "LIMS-0001",
    "source_version": "1",
    "site_id": "SITE-A",
    "occurred_at": "2026-12-01T08:00:00Z",
    "unit": "cfu_per_25g",
    "payload": {
      "test_code": "MICRO-01",
      "method_version": "M-1",
      "spec_version": "SPEC-1",
      "status": "ABNORMAL",
      "value": 42
    },
    "sync_run_id": "SYNC-TEST-001",
    "object_type": "QUALITY_EVENT",
    "dry_run": false
  }'
```

预期：

| 项目 | 值 |
|---|---|
| HTTP 状态 | `201 Created` |
| `replayed` | `false` |
| 返回体是否含业务主键 | 是 |
| 幂等行状态 | claim 成功并回填结果 |

第二次发送相同 key 和相同 body 时：

| 项目 | 值 |
|---|---|
| HTTP 状态 | `201 Created` |
| `x-idempotent-replay` | `true` |
| `replayed` | `true` |
| 返回值是否与第一次一致 | 是 |
| 是否新增源记录 | 否 |

### 负载变更冲突

第二次请求使用同一个 `Idempotency-Key`，但 `payload.value` 从 `42` 变为 `43`。

| 项目 | 值 |
|---|---|
| HTTP 状态 | `409 Conflict` |
| `code` | `IDEMPOTENCY_KEY_CONFLICT` |
| `details.existing_fingerprint` | 已有 SM3 摘要 |
| `details.incoming_fingerprint` | 新请求 SM3 摘要 |
| `details.existing_source_event_scope` | `"LIMS:已有源事件ID"` |
| `details.source_event_scope` | `"LIMS:新源事件ID"` |
| 审计报警 | `SECURITY_IDEMPOTENCY_PAYLOAD_MISMATCH` |

### 幂等键丢失

如果写请求没有 `Idempotency-Key`：

| 项目 | 值 |
|---|---|
| HTTP 状态 | `400 Bad Request` |
| `code` | `IDEMPOTENCY_KEY_REQUIRED` |

### 平台错误信封格式

请求失败时，最外层错误对象包含：

| 字段 | 类型 | 含义 |
|---|---|---|
| `code` | 字符串 | 大写错误代码 |
| `message` | 字符串 | 可读信息 |
| `details` | JSON 对象 | 如冲突指纹、作用域、校验详情 |
| `request_id` | 字符串 | 由 `request_id_middleware` 补充 |

如果原有响应不具备这个信封结构，`request_id_middleware` 会用默认代码包装为 `application/json`。

**小节来源 **
- [API 中间件链与幂等拦截:43-108](file://crates/qms-api/src/middleware.rs#L43-L108)
- [API 中间件链与幂等拦截:366-380](file://crates/qms-api/src/middleware.rs#L366-L380)
- [幂等性与干跑集成测试:82-180](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L82-L180)
- [Web E2E 通用 API 辅助程序:79-145](file://apps/web/e2e/support/api.ts#L79-L145)
- [Web E2E 幂等源事件作用域用例:31-106](file://apps/web/e2e/idempotency-scope.spec.ts#L31-L106)