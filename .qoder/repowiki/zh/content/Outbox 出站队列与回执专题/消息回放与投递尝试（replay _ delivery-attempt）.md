# 消息回放与投递尝试（replay / delivery-attempt）

<cite>
**本文引用的文件 **
- [OutboxSection.tsx](file://apps/web/src/features/outbox/OutboxSection.tsx)
- [OutboxSection.test.tsx](file://apps/web/src/features/outbox/OutboxSection.test.tsx)
- [data.ts](file://apps/web/src/shared/api/data.ts)
- [types.ts](file://apps/web/src/shared/types.ts)
- [core.ts](file://apps/web/src/shared/locales/core.ts)
- [operations.ts](file://apps/web/src/shared/locales/operations.ts)
- [outbox.rs](file://crates/qms-api/src/routes/outbox.rs)
- [outbox.rs](file://crates/qms-kernel/src/outbox.rs)
- [20261205000004_outbox_delivery.sql](file://migrations/20261205000004_outbox_delivery.sql)
- [outbox_delivery.rs](file://crates/qms-api/tests/outbox_delivery.rs)
</cite>

## 目录

1. [设计目标与适用范围](#设计目标与适用范围)
2. [项目结构与数据流](#项目结构与数据流)
3. [核心组件](#核心组件)
4. [架构概览](#架构概览)
5. [接口实现分析](#接口实现分析)
6. [前端行为分析](#前端行为分析)
7. [字段展示与显示条件](#字段展示与显示条件)
8. [请求与响应示例](#请求与响应示例)
9. [依赖关系分析](#依赖关系分析)
10. [故障排查指南](#故障排查指南)
11. [性能与幂等性说明](#性能与幂等性说明)
12. [结论](#结论)

### 设计目标与适用范围

Outbox 是质量事件产生的源系统指令投递通道。它的核心保证是：

- 指令必须被持久化，不会因发送失败而静默丢失。
- 自动重试有明确上限；超过上限后进入死信队列。
- 已送达的命令不得再次投递。
- 死信只由人工干预重新激活。
- 过期命令不会被回放或再次投递。
- 回放和投递尝试都要写审计记录。

因此，`replay` 接口不是通用“重试”开关，而是“为需要人工介入的消息恢复一次新的投递预算”。只有处于非 `PUBLISHED`、未超期的状态才允许进入 `PENDING` 工作集；已 `PUBLISHED` 的消息会直接拒绝。

| 场景 | 是否允许通过 outbox API 重放 | 后续行为 |
|---|---:|---|
| 从未投递的待发送消息 | 是 | 重置下次尝试时间并增加或恢复预算 |
| 已达最大尝试次数的死信 | 是 | 预算清零，作为新的一次投递机会 |
| 已经发布的成功命令 | 否 | 返回冲突错误 |
| 已过期的命令 | 否 | 返回冲突错误 |
| 不存在的消息 | 否 | 返回未找到错误 |

**本节来源 **
- [outbox.rs:1-8](file://crates/qms-api/src/routes/outbox.rs#L1-L8)
- [outbox.rs:45-69](file://crates/qms-api/src/routes/outbox.rs#L45-L69)
- [outbox.rs:120-191](file://crates/qms-api/src/routes/outbox.rs#L120-L191)

### 项目结构与数据流

Outbox 能力横跨前端页面、数据契约、Axum 路由与内核策略四个层次：

```mermaid
graph TB
    A["前端 OutboxSection"] --> B["QmsDataApi<br/>listOutboxMessages"]
    A --> C["QmsDataApi<br/>replayOutboxMessage"]
    B --> D["GET /api/v1/outbox"]
    C --> E["POST /api/v1/outbox/{id}/replay"]
    F["连接器或测试"] --> G["POST /api/v1/outbox/{id}/delivery-attempt"]
    E --> H["数据库 outbox_messages"]
    G --> H
    D --> H
    H --> I["qms_kernel::outbox"]
    C --> J["audit 表"]
    G --> J
    I --> K["DeliveryState"]
    I --> L["DEFAULT_MAX_ATTEMPTS"]
```

**图表来源 **
- [OutboxSection.tsx:42-55](file://apps/web/src/features/outbox/OutboxSection.tsx#L42-L55)
- [OutboxSection.tsx:56-70](file://apps/web/src/features/outbox/OutboxSection.tsx#L56-L70)
- [outbox.rs:80-126](file://crates/qms-api/src/routes/outbox.rs#L80-L126)
- [outbox.rs:203-329](file://crates/qms-api/src/routes/outbox.rs#L203-L329)
- [outbox.rs:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)

`GET /api/v1/outbox` 只负责按租户和时间顺序列出消息，不做业务状态过滤。真正的前端筛选逻辑在 `OutboxSection` 中完成，条件是 `status !== 'PUBLISHED'`。这种职责划分使后端列表仍可服务管理视角，同时让前端把“人工作业视图”定义为已送达之外的所有消息。

**本节来源 **
- [outbox.rs:80-126](file://crates/qms-api/src/routes/outbox.rs#L80-L126)
- [OutboxSection.tsx:42-55](file://apps/web/src/features/outbox/OutboxSection.tsx#L42-L55)
- [types.ts:266-276](file://apps/web/src/shared/types.ts#L266-L276)

### 核心组件

#### replay 端点

`replay_outbox` 承担三项工作：权限校验、状态准入校验、重置投递预算。

1. 解析路径中的 `id` 和请求体。
2. 使用 `Action::IssueContainmentCommand` 及对象范围授权。
3. 从请求体读取必填字段 `reason`。
4. 查询指定租户下的消息行。
5. 若状态为 `PUBLISHED` 或存在 `published_at`，立即回滚并返回 `OUTBOX_ALREADY_PUBLISHED`。
6. 若状态为 `EXPIRED`，不允许回放。
7. 对死信设置新预算为零；其他未完成消息将尝试次数加一。
8. dry_run 时返回预览状态，不回写数据库。
9. 正常写入时将状态设为 `PENDING`，清空最后错误、死信时间、租约信息和下次尝试时间。
10. 追加审计记录 `OUTBOX_REPLAYED`。
11. 提交事务，返回最新消息快照。

```mermaid
flowchart TD
    Start(["收到 POST /api/v1/outbox/{id}/replay"]) --> Parse["解析 id 与请求体"]
    Parse --> Authorize{"是否具有 IssueContainmentCommand 权限"}
    Authorize -->|否| Forbidden["返回未授权错误"]
    Authorize -->|是| Read["读取 reason 字段"]
    Read --> Query["查询指定租户的消息行"]
    Query --> Found{"消息是否存在"}
    Found -->|否| NotFound["返回 OUTBOX_MESSAGE_NOT_FOUND"]
    Found -->|是| Published{"状态为 PUBLISHED<br/>或已有 published_at"}
    Published -->|是| ConflictPublished["返回 OUTBOX_ALREADY_PUBLISHED"]
    Published -->|否| Expired{"状态为 EXPIRED"}
    Expired -->|是| ConflictExpired["返回 OUTBOX_EXPIRED"]
    Expired -->|否| Budget["计算 next_attempts<br/>死信重置为 0"]
    Budget --> DryRun{"dry_run"}
    DryRun -->|是| Preview["返回预览状态"]
    DryRun -->|否| Update["更新状态、预算、错误与租约字段"]
    Update --> Audit["写入 OUTBOX_REPLAYED 审计记录"]
    Audit --> Commit["提交事务"]
    Commit --> End(["返回最新消息"])
```

**图表来源 **
- [outbox.rs:118-191](file://crates/qms-api/src/routes/outbox.rs#L118-L191)
- [outbox.rs:191-200](file://crates/qms-api/src/routes/outbox.rs#L191-L200)

**本节来源 **
- [outbox.rs:118-200](file://crates/qms-api/src/routes/outbox.rs#L118-L200)

#### delivery-attempt 端点

`delivery_attempt` 用于连接器或测试用例手动记录一次投递结果。它并不直接发起网络调用，而是基于内核函数 `record_attempt` 决定下一条状态。

处理流程如下：

1. 解析请求体和消息 `id`。
2. 使用 `Action::AcknowledgeCommand` 授权，智能体调用会被拒绝。
3. 校验 `outcome` 必须是 `DELIVERED`、`FAILED` 或 `EXPIRED`。
4. 加锁查询消息行。
5. 调用 `record_attempt(current, attempts, DEFAULT_MAX_ATTEMPTS, outcome)`。
6. 干跑模式返回预测状态。
7. 正常模式下更新状态、尝试次数、错误、发布时间、死信时间、过期时间和租约信息。
8. 返回最新的 `DeliveryState`、`attempts` 与 `maxAttempts`。

```mermaid
sequenceDiagram
    participant Client as "连接器或测试"
    participant Route as "delivery_attempt"
    participant Kernel as "record_attempt"
    participant DB as "outbox_messages"
    participant Audit as "audit 表"

    Client->>Route: "POST /api/v1/outbox/{id}/delivery-attempt"
    Route->>Route: "校验 outcome"
    Route->>DB: "SELECT FOR UPDATE"
    DB-->>Route: "current、attempts"
    Route->>Kernel: "record_attempt(current, attempts, 5, outcome)"
    Kernel-->>Route: "DeliveryDecision"
    alt dry_run
        Route-->>Client: "预测状态"
    else 真实执行
        Route->>DB: "UPDATE status、attempts、错误字段"
        Route->>Audit: "追加 OUTBOX_DELIVERY_ATTEMPT"
        DB-->>Route: "最新消息"
        Route-->>Client: "最新 DeliveryState、attempts、maxAttempts"
    end
```

**图表来源 **
- [outbox.rs:203-329](file://crates/qms-api/src/routes/outbox.rs#L203-L329)
- [outbox.rs:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)

**本节来源 **
- [outbox.rs:203-329](file://crates/qms-api/src/routes/outbox.rs#L203-L329)

### 架构概览

以下类图描述回放和投递的核心类型关系。

```mermaid
classDiagram
    class ReplayOutboxInput {
        +string outboxId
        +string reason
    }

    class OutboxMessage {
        +string id
        +string status
        +int attempts
        +int maxAttempts
        +string commandId
        +string lastError
        +string claimedBy
        +string claimExpiresAt
        +string nextAttemptAt
        +string deadLetteredAt
    }

    class DeliveryState {
        <<enum>>
        PENDING
        PUBLISHED
        DEAD_LETTER
        EXPIRED
    }

    class DeliveryOutcome {
        <<enum>>
        DELIVERED
        FAILED
        EXPIRED
    }

    class DeliveryDecision {
        +DeliveryState state
        +int attempts
    }

    ReplayOutboxInput --> OutboxMessage : "提交 outboxId"
    OutboxMessage --> DeliveryState : "当前状态"
    DeliveryState --> DeliveryDecision : "record_attempt 决策"
    DeliveryOutcome --> DeliveryDecision : "结合 outcome 决定下一步"
```

**图表来源 **
- [data.ts:48-51](file://apps/web/src/shared/api/data.ts#L48-L51)
- [types.ts:266-276](file://apps/web/src/shared/types.ts#L266-L276)
- [outbox.rs:20-41](file://crates/qms-kernel/src/outbox.rs#L20-L41)
- [outbox.rs:43-58](file://crates/qms-kernel/src/outbox.rs#L43-L58)
- [outbox.rs:91-100](file://crates/qms-kernel/src/outbox.rs#L91-L100)

**本节来源 **
- [data.ts:48-51](file://apps/web/src/shared/api/data.ts#L48-L51)
- [types.ts:266-276](file://apps/web/src/shared/types.ts#L266-L276)
- [outbox.rs:20-100](file://crates/qms-kernel/src/outbox.rs#L20-L100)

### 接口实现分析

#### replay 的状态判断与预算重置

后端并非简单“重试”。它在数据库中做两条重要修改：

1. 将 `status` 设为 `PENDING`，使消息重新进入可认领窗口。
2. 将 `next_attempt_at` 设为 `NULL`，清除延迟调度，让下一次投递周期可以立即选中该消息。

同时清理租约字段：

- `claimed_by`
- `claimed_at`
- `claim_expires_at`
- `next_attempt_at`

这保证了重复点击回放不会产生悬挂租约。

预算重置规则如下：

| 原状态 | previous_attempts | next_attempts | 原因 |
|---|---:|---:|---|
| `DEAD_LETTER` | 任意耗尽值 | 0 | 死信视为完全耗尽，人工回放给出全新预算 |
| `PENDING` | 小于默认上限 | previous + 1 | 尚未耗尽时只补一次投递机会 |

`last_error` 和 `dead_lettered_at` 只在死信进入回放时被清空；普通待发送失败的消息保留历史错误，以便操作者了解之前的失败原因。

**本节来源 **
- [outbox.rs:118-191](file://crates/qms-api/src/routes/outbox.rs#L118-L191)

#### delivery-attempt 的投递边界

`record_attempt` 是整个投递边界的权威定义：

- 若 `max_attempts < 1`，返回 `InvalidMaxAttempts`。
- 已发布、已进入死信或已过期均禁止记录。
- 投递成功转为 `Published`。
- 交付结果为 `Expired` 时转到 `Expired`。
- 失败且尝试次数达到上限时转入 `DeadLetter`。
- 否则保持 `Pending` 并继续等待下一次投递。

**本节来源 **
- [outbox.rs:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)

#### 失败分支的错误码

| 错误代码 | 触发条件 | HTTP 状态 | 含义 |
|---|---|---:|---|
| `OUTBOX_MESSAGE_NOT_FOUND` | 消息不存在 | 404 | 请检查消息 id 或租户隔离 |
| `OUTBOX_ALREADY_PUBLISHED` | 消息已是 `PUBLISHED` 或已有 `published_at` | 409 | 已送达命令不再回放 |
| `OUTBOX_EXPIRED` | 消息状态为 `EXPIRED` | 409 | 过期命令不再投递，应发起新命令 |
| `OUTBOX_DEAD_LETTERED` | 自动投递再次尝试死信 | 409 | 需人工重放 |
| `OUTBOX_INVALID_MAX_ATTEMPTS` | 最大尝试次数小于一 | 422 | 投递边界无效 |

**本节来源 **
- [outbox.rs:45-69](file://crates/qms-api/src/routes/outbox.rs#L45-L69)
- [outbox.rs:118-191](file://crates/qms-api/src/routes/outbox.rs#L118-L191)
- [outbox.rs:203-329](file://crates/qms-api/src/routes/outbox.rs#L203-L329)

### 前端行为分析

#### 列表加载与工作集选择

`useQuery(['outbox'])` 拉取全部消息后，使用 `status !== 'PUBLISHED'` 构建 undelivered 工作集。

`activeId` 的选择逻辑有两个约束：

- 如果用户当前选中的消息仍在工作集中，则保留该选择。
- 如果选中的消息已被刷新移除，则回退到工作集中第一条消息。
- 若无任何未投递消息，`activeId` 为 `null`，详情区不渲染。

这个行为保证了页面不会因为消息被删除或成功处理后出现悬空详情。

#### 原因必填校验

`submitReplay` 先检查 `active` 是否为空；随后对输入做 trim 处理，空字符串会设置 `error.key = 'outbox.reasonRequired'`，不调用后端。这样空原因永远不会意外重置死信的预算。

#### 成功回调

`onSuccess` 会：

1. 清空本地错误。
2. 清空 reason 输入框。
3. 调用 `invalidateQueries(['outbox'])` 使列表刷新。

刷新后的列表可能把这条消息移出 undelivered 集合，也可能因工作器再次创建出新的投递项。

#### 失败回调

`onError` 会把 cause 写入本地 error 状态。`errorMessage` 优先提取 `cause.code`；若找不到 string 类型的 `code`，再退回 message。然后构造 `outbox.errors.{code}` 翻译键；如果该键存在，拼接 i18n 文案与底层 detail；否则返回兜底文案。

```mermaid
flowchart TD
    Click(["点击 人工重放"]) --> ActiveCheck{"active 是否为空"}
    ActiveCheck -->|是| EndNoop(["不发起请求"])
    ActiveCheck -->|否| Trim["trim(reason)"]
    Trim --> Empty{"reason 为空"}
    Empty -->|是| LocalError["设置 outbox.reasonRequired"]
    Empty -->|否| Call["调用 replayOutboxMessage"]
    Call --> ServerSuccess{"服务端成功"}
    ServerSuccess -->|是| Invalidate["失效 outbox 查询缓存"]
    Invalidate --> Redraw["重新渲染已重放结果"]
    ServerSuccess -->|否| MapCode["提取 code 并映射 outbox.errors.*"]
    MapCode --> ShowAlert["显示错误提示"]
```

**图表来源 **
- [OutboxSection.tsx:16-34](file://apps/web/src/features/outbox/OutboxSection.tsx#L16-L34)
- [OutboxSection.tsx:56-70](file://apps/web/src/features/outbox/OutboxSection.tsx#L56-L70)

**本节来源 **
- [OutboxSection.tsx:16-34](file://apps/web/src/features/outbox/OutboxSection.tsx#L16-L34)
- [OutboxSection.tsx:35-70](file://apps/web/src/features/outbox/OutboxSection.tsx#L35-L70)

### 字段展示与显示条件

#### OutboxMessage 的 checkpoint 字段

| 字段 | 前端展示条件 | 数据来源 | 业务含义 |
|---|---|---|---|
| `commandId` | 不为 `null` | 来自命令编号 | 对应原始控制命令编号 |
| `lastError` | 不为 `null` | 上次失败细节 | 最近一次投递失败原因 |
| `claimedBy` | 不为 `null` | 当前租约持有者 | 哪条 worker 正在处理该消息 |
| `claimExpiresAt` | 不为 `null` | 租约到期时间 | 防止 worker 崩溃后长期占用投递权 |
| `nextAttemptAt` | 不为 `null` | 下次定时投递时间 | 指示后台何时可再次投递 |
| `deadLetteredAt` | 不为 `null` | 进入死信时间 | 表明自动重试预算已耗尽的时间戳 |

这些字段的 null 判断确保界面不因缺失字段而出现空白或 `undefined` 文本。例如未关联命令的消息只显示系统名与引用；没有租约时的 worker 视图也安全留白。

`maxAttempts` 由后端统一提供为 `DEFAULT_MAX_ATTEMPTS`，即五。前端用它与 `attempts` 配对展示剩余或已消耗的重试预算。

```mermaid
erDiagram
    OUTBOX_MESSAGES {
        uuid id PK
        string status
        int attempts
        timestamp created_at
        timestamp published_at
        text last_error
        timestamp dead_lettered_at
        string claimed_by
        timestamp claim_expires_at
        timestamp next_attempt_at
        json cloudevent
        uuid tenant_id
    }

    AUDIT_ENTRIES {
        uuid id PK
        string action
        string category
        json payload
        string object_id
    }

    OUTBOX_MESSAGES ||--o{ AUDIT_ENTRIES : "replay 与 delivery-attempt 记录审计"
```

**图表来源 **
- [20261205000004_outbox_delivery.sql:1-6](file://migrations/20261205000004_outbox_delivery.sql#L1-L6)
- [outbox.rs:20-45](file://crates/qms-api/src/routes/outbox.rs#L20-L45)
- [types.ts:266-276](file://apps/web/src/shared/types.ts#L266-L276)

**本节来源 **
- [OutboxSection.tsx:106-143](file://apps/web/src/features/outbox/OutboxSection.tsx#L106-L143)
- [outbox.rs:20-45](file://crates/qms-api/src/routes/outbox.rs#L20-L45)
- [20261205000004_outbox_delivery.sql:1-6](file://migrations/20261205000004_outbox_delivery.sql#L1-L6)

### 请求与响应示例

以下示例仅描述语义结构，不包含实际实现代码。

#### GET /api/v1/outbox

请求不需要正文。响应中的 `items` 数组包含 `PUBLISHED` 与其他状态的所有消息。前端自行过滤。

响应关键字段包括：

- `id`
- `status`
- `attempts`
- `max_attempts`
- `cloudevent`
- `created_at`
- `published_at`
- `last_error`
- `dead_lettered_at`
- `expired_at`
- `claimed_by`
- `claim_expires_at`
- `next_attempt_at`

#### POST /api/v1/outbox/{id}/replay

请求体：

| 字段 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `outboxId` | string | 否 | 实际通过 URL 路径传递 |
| `reason` | string | 是 | 人类介入原因；为空时会触发前端 `outbox.reasonRequired` 校验 |
| `dry_run` | boolean | 否 | 只返回预测状态，不回写数据库 |

成功响应是完整的 `OutboxMessage` 快照，常见值为：

- `status: "PENDING"`
- `attempts: 0`
- `last_error: null`
- `dead_lettered_at: null`
- `claimed_by: null`
- `claim_expires_at: null`
- `next_attempt_at: null`

失败响应示例：

```json
{
  "code": "OUTBOX_ALREADY_PUBLISHED",
  "message": "a delivered command is never replayed"
}
```

#### POST /api/v1/outbox/{id}/delivery-attempt

请求体：

| 字段 | 类型 | 必填 | 取值 |
|---|---|---:|---|
| `outcome` | string | 是 | `DELIVERED`、`FAILED`、`EXPIRED` |
| `detail` | string | 否 | 投递细节；失败时会保存到 `last_error` |
| `dry_run` | boolean | 否 | 只返回预测状态 |

`DELIVERED` 成功后：

- `status` 变为 `PUBLISHED`
- `published_at` 写入时间
- `attempts` 递增

第五次失败：

- `status` 变为 `DEAD_LETTER`
- `attempts` 等于 5
- `last_error` 保存最后一次 detail
- `dead_lettered_at` 写入时间

第四次失败的后续投递再次失败时，返回冲突错误：

```json
{
  "code": "OUTBOX_DEAD_LETTERED",
  "message": "a dead letter is never retried automatically; a human replay gives it a fresh budget"
}
```

**本节来源 **
- [outbox.rs:118-200](file://crates/qms-api/src/routes/outbox.rs#L118-L200)
- [outbox.rs:203-329](file://crates/qms-api/src/routes/outbox.rs#L203-L329)
- [outbox.rs:20-45](file://crates/qms-api/src/routes/outbox.rs#L20-L45)
- [outbox_delivery.rs:132-200](file://crates/qms-api/tests/outbox_delivery.rs#L132-L200)

### 依赖关系分析

Outbox 的对外依赖包括 Axios/RPC 调用约定、React Query 缓存键、i18n 翻译键和租户授权。内部依赖集中在 qms-kernel 的状态机。

```mermaid
graph LR
    OutboxSection["OutboxSection"] --> DataApi["data.ts QmsDataApi"]
    DataApi --> Types["shared/types.ts OutboxMessage"]
    OutboxSection --> Locales["operations.ts"]
    Routes["routes/outbox.rs"] --> Kernel["qms-kernel/outbox.rs"]
    Routes --> Database["outbox_messages 表"]
    Routes --> Audit["audit 表"]
    Types --> Wire["API wire 字段"]
```

**图表来源 **
- [OutboxSection.tsx:1-4](file://apps/web/src/features/outbox/OutboxSection.tsx#L1-L4)
- [data.ts:1-11](file://apps/web/src/shared/api/data.ts#L1-L11)
- [data.ts:48-73](file://apps/web/src/shared/api/data.ts#L48-L73)
- [outbox.rs:1-30](file://crates/qms-api/src/routes/outbox.rs#L1-L30)
- [outbox.rs:203-329](file://crates/qms-api/src/routes/outbox.rs#L203-L329)

**本节来源 **
- [OutboxSection.tsx:1-70](file://apps/web/src/features/outbox/OutboxSection.tsx#L1-L70)
- [data.ts:48-73](file://apps/web/src/shared/api/data.ts#L48-L73)

### 故障排查指南

#### reasonRequired

- 表现：点击人工重放后，界面出现 `outbox.reasonRequired` 错误，且没有调用 `replayOutboxMessage`。
- 根因：reason 为空或只含空白字符。
- 处理方法：
  - 在输入框填写至少一个非空白原因。
  - 不要依赖浏览器默认表单行为绕过前端校验。
  - 自动化用例应显式输入原因后再提交。

#### loadFailed

- 表现：界面展示 `outbox.loadFailed`。
- 根因：`listOutboxMessages` 请求失败，通常是鉴权失败、网络连接异常或服务端错误。
- 处理方法：
  - 确认当前会话仍有效。
  - 确认租户上下文未被切换。
  - 在浏览器网络面板检查响应体是否带 `code` 与 `message`。
  - 如果仅 `items` 缺失而非请求失败，应检查响应契约转换逻辑。

#### 后端已送达不得重放

- 错误码：`OUTBOX_ALREADY_PUBLISHED`。
- 原因：消息已 `PUBLISHED` 或存在 `published_at`。
- 处理方法：
  - 不要在列表上直接重试已成功消息。
  - 若原始业务动作本身需要再次发生，应发起一条新的控制命令，而不是重放旧 outbox 消息。

#### 后端已过期不得重放

- 错误码：`OUTBOX_EXPIRED`。
- 原因：命令在截止之前没有被交付。
- 处理方法：
  - 阅读 lastError 与 nextAttemptAt，判断超时原因。
  - 业务层面重新发起一份覆盖目标的命令。

#### 死信无法自动重试

- 错误码：`OUTBOX_DEAD_LETTERED`。
- 原因：投递尝试已达到 `DEFAULT_MAX_ATTEMPTS`。
- 处理方法：
  - 人工重放以获取新的预算。
  - 重放后会重置 attempts 并清空死信时间，从而允许再次进入投递循环。

#### 消息不存在

- 错误码：`OUTBOX_MESSAGE_NOT_FOUND`。
- 原因：路径 id 无效或不在当前租户下。
- 处理方法：
  - 刷新列表后重新获得消息 id。
  - 检查租户隔离是否匹配。

#### 前端报错未生效或显示原始消息

- 现象：用户看到的是 JavaScript Error 消息而不是国际化文案。
- 可能原因：
  - 服务器错误信封中没有 string 类型的 `code`。
  - 本地缺少 `outbox.errors.{code}` 翻译键。
- 处理方法：
  - 在 operations.ts 中补充对应错误键。
  - 调试时观察 `errorMessage` 是否命中 `outbox.errors.*` 分支。

**本节来源 **
- [OutboxSection.tsx:16-34](file://apps/web/src/features/outbox/OutboxSection.tsx#L16-L34)
- [OutboxSection.tsx:56-70](file://apps/web/src/features/outbox/OutboxSection.tsx#L56-L70)
- [operations.ts:139-147](file://apps/web/src/shared/locales/operations.ts#L139-L147)
- [operations.ts:321-329](file://apps/web/src/shared/locales/operations.ts#L321-L329)
- [outbox_delivery.rs:132-236](file://crates/qms-api/tests/outbox_delivery.rs#L132-L236)

### 性能与幂等性说明

#### 前端缓存

`useQuery(['outbox'])` 使用固定查询键，`replayMutation.onSuccess` 通过 `invalidateQueries(['outbox'])` 主动失效。这样避免在每条重试日志上都轮询，但仍能可靠看到最新列表。

#### 重试成本

`retry: false` 这类配置会在 UI 测试层关闭重试，减少自动化用例间的副作用；生产实现则应根据网络错误与 5xx 行为决定是否启用短期重试。对 Outbox 而言，真正的重试发生在服务端工作器和 `delivery-attempt`，不应由前端无限循环。

#### 后端并发

`delivery_attempt` 使用 `SELECT ... FOR UPDATE`，避免多个 worker 或连接器并发改写同一投递记录。`replay_outbox` 虽使用普通 SELECT，但随后直接 UPDATE，仍然受数据库行级锁保护。

#### 预算与吞吐

`DEFAULT_MAX_ATTEMPTS` 为 5。对于频繁失败的远程系统，不建议把上限提升到极高值，以免堆出大量重复投递压力；更安全的方式是在人工确认后提升上限或新增命令。

**本节来源 **
- [outbox.rs:203-274](file://crates/qms-api/src/routes/outbox.rs#L203-L274)
- [outbox.rs:118-191](file://crates/qms-api/src/routes/outbox.rs#L118-L191)
- [outbox.rs:1-35](file://crates/qms-kernel/src/outbox.rs#L1-L35)

### 结论

Outbox 的 `replay` 与 `delivery-attempt` 形成互补的人机协作边界：

- 投递问题首先由自动机制有限重试。
- 超出预算后进入死信，停止静默重试。
- 人工重放只对非送达、非过期消息开放，并把死信恢复到全新的投递机会。
- 已发布的命令、已过期命令和不存在消息分别返回明确错误码。
- 前端通过 `status !== 'PUBLISHED'` 构建人工作业集，并用 reason 必填避免误操作。
- 成功回放后刷新缓存，使列表、状态、尝试次数和 checkpoint 字段都能反映最新结果。

这套设计的关键价值在于：投递失败不会被隐藏，重复投递不会破坏一致性，而人工介入始终清晰可审计。