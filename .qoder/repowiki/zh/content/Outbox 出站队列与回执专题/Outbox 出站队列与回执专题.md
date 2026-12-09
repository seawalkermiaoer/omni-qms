# Outbox 出站队列与回执专题

<cite>
**本文引用的文件**   
- [crates/qms-kernel/src/outbox.rs](file://crates/qms-kernel/src/outbox.rs)
- [crates/qms-kernel/src/outbox_worker.rs](file://crates/qms-kernel/src/outbox_worker.rs)
- [crates/qms-api/src/outbox_worker.rs](file://crates/qms-api/src/outbox_worker.rs)
- [crates/qms-api/src/routes/outbox.rs](file://crates/qms-api/src/routes/outbox.rs)
- [apps/web/src/features/outbox/OutboxSection.tsx](file://apps/web/src/features/outbox/OutboxSection.tsx)
- [apps/web/src/features/outbox/OutboxSection.test.tsx](file://apps/web/src/features/outbox/OutboxSection.test.tsx)
- [apps/web/e2e/outbox-delivery.spec.ts](file://apps/web/e2e/outbox-delivery.spec.ts)
- [crates/qms-api/tests/outbox_worker.rs](file://crates/qms-api/tests/outbox_worker.rs)
- [migrations/20261205000004_outbox_delivery.sql](file://migrations/20261205000004_outbox_delivery.sql)
- [migrations/20261205000007_outbox_worker.sql](file://migrations/20261205000007_outbox_worker.sql)
</cite>

## 目录

1. [文档目标与阅读建议](#文档目标与阅读建议)
2. [项目结构中的出站组件位置](#项目结构中的出站组件位置)
3. [消息模型：状态、尝试次数与投递语义](#消息模型状态尝试次数与投递语义)
4. [“发送或出队不等于已生效”的严格边界](#发送或出队不等于已生效的严格边界)
5. [Outbox Worker 单独进程的调度流程](#outbox-worker-单独进程的调度流程)
6. [消息状态迁移规则、出队重试与死信](#消息状态迁移规则出队重试与死信)
7. [回放、delivery-attempt 与最终回执确认](#回放delivery-attempt与最终回执确认)
8. [前端 OutboxSection 监控界面](#前端-outboxsection-监控界面)
9. [数据库结构与持久化检查点](#数据库结构与持久化检查点)
10. [Worker 部署与环境配置](#worker-部署与环境配置)
11. [故障诊断与告警建议](#故障诊断与告警建议)
12. [结论](#结论)

### 文档目标与阅读建议

Outbox 模块的目标是把业务控制命令从平台隔离到源系统，同时保证：**出队、发送成功、回执到达、指令真正对库存或流程产生作用，是四个不同阶段**。任何一步失败都要可观察、可重试、有上限、不可隐藏。

推荐按以下顺序阅读：

| 阅读目标 | 建议章节 |
|---|---|
| 理解一条出站命令经历了哪些状态 | 第 3、4、6 章 |
| 理解后台进程如何取出、发送并记录结果 | 第 5、7 章 |
| 定位运维问题 | 第 9、10、11 章 |
| 查看操作界面和人工干预流程 | 第 8 章 |

Outbox 不是普通日志；它是带预算、带租约、带审计链的命令投递器。一次“HTTP 成功”只表示请求已发出，不能解释为库存已被隔离、检验批次已经被扣留、或者源系统已经接受该决策。

[无源码引用；本节仅说明阅读路径]

### 项目结构中的出站组件位置

Outbox 横跨内核策略、API 实现、前端监控与数据库迁移。其核心文件职责如下：

| 文件 | 职责 |
|---|---|
| `crates/qms-kernel/src/outbox.rs` | 定义 `Pending`、`Published`、`DeadLetter`、`Expired` 等状态，以及一次投递决策的纯函数规则 |
| `crates/qms-kernel/src/outbox_worker.rs` | 声明租约时长、是否可出队、退避间隔和目标来源系统解析策略 |
| `crates/qms-api/src/outbox_worker.rs` | 实际部署在独立二进制中的工作进程：取消息、POST 源系统 API、落库、写审计、处理超时和连接错误 |
| `crates/qms-api/src/routes/outbox.rs` | 对外暴露列表查询、人工重放等恢复接口 |
| `apps/web/src/features/outbox/OutboxSection.tsx` | 展示未送达消息、尝试次数、最后错误和人工重放入口 |
| `migrations/20261205000004_outbox_delivery.sql` | 增加最后错误原因与死信时间字段 |
| `migrations/20261205000007_outbox_worker.sql` | 增加 claimed 租约字段、下一次尝试时间和 PENDING 查询索引 |

```mermaid
graph TB
    Business["业务侧发起含控指令<br/>隔离或拦截动作"] --> Api["REST 路由层<br/>写入 outbox_messages"]
    Api --> Kernel["内核投递策略<br/>record_attempt"]
    Kernel --> Database["PostgreSQL<br/>outbox_messages 表"]
    Worker["qms-outbox-worker 进程"] --> Database
    Worker --> Endpoint["源系统业务 HTTP 端点"]
    Endpoint --> Outcome["DELIVERED / FAILED / EXPIRED"]
    Outcome --> Database
    Operator["平台操作员"] --> Monitor["OutboxSection 前端监控"]
    Operator --> Replay["人工重放接口"]
    Replay --> Database
```

**图表来源**   
- [crates/qms-api/src/outbox_worker.rs:1-80](file://crates/qms-api/src/outbox_worker.rs#L1-L80)
- [crates/qms-api/src/routes/outbox.rs:1-40](file://crates/qms-api/src/routes/outbox.rs#L1-L40)
- [crates/qms-kernel/src/outbox.rs:1-30](file://crates/qms-kernel/src/outbox.rs#L1-L30)
- [crates/qms-kernel/src/outbox_worker.rs:1-20](file://crates/qms-kernel/src/outbox_worker.rs#L1-L20)
- [migrations/20261205000004_outbox_delivery.sql:1-6](file://migrations/20261205000004_outbox_delivery.sql#L1-L6)
- [migrations/20261205000007_outbox_worker.sql:1-15](file://migrations/20261205000007_outbox_worker.sql#L1-L15)

**章节来源**   
- [crates/qms-kernel/src/outbox.rs:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)
- [crates/qms-api/src/outbox_worker.rs:1-200](file://crates/qms-api/src/outbox_worker.rs#L1-L200)
- [crates/qms-api/src/routes/outbox.rs:1-60](file://crates/qms-api/src/routes/outbox.rs#L1-L60)

### 消息模型：状态、尝试次数与投递语义

Outbox 消息不表达应用事件的全部历史，它专门描述一条待投递的控制命令。每条消息都具备以下基础语义要素：

- **唯一标识**：由数据库生成，用于回放、跟踪和审计对象绑定。
- **租户隔离**：所有选择均限定 `tenant_id`，并由行级安全机制辅助保护。
- **CloudEvent 负载**：保存要发送给源系统的原始结构化命令数据。
- **当前状态**：`PENDING`、`PUBLISHED`、`DEAD_LETTER`、`EXPIRED`。
- **尝试计数**：自增记录每次进入投递逻辑的次数。
- **截止时间**：命令携带 `deadline_at`，过期后不再自动投递。
- **租约信息**：`claimed_by`、`claimed_at`、`claim_expires_at` 避免重复投递。
- **下次尝试时间**：`next_attempt_at` 通过指数退避避免热重试。
- **错误详情**：`last_error` 保留最近一次失败的原因。
- **死信时间**：`dead_lettered_at` 标记预算耗尽时刻。
- **生效时间**：`published_at` 只在首次变为 `PUBLISHED` 时写入。

交付状态采用大写蛇形命名序列，便于直接存入关系型数据库，并与前端显示解耦：

| 状态 | 含义 | 是否自动重试 | 是否允许人工重放 |
|---|---|---:|---:|
| `PENDING` | 尚未成功投递 | 是，直到达到最大尝试次数 | 是 |
| `PUBLISHED` | 已成功发送 | 否 | 否 |
| `DEAD_LETTER` | 已耗尽自动重试预算 | 否 | 是，重放后重新获得预算 |
| `EXPIRED` | 命令超过截止时间，不再执行 | 否 | 否 |

状态枚举及其字符串转换由内核层实现，API 层使用这些字符串进行输出、比较和归档。

**章节来源**   
- [crates/qms-kernel/src/outbox.rs:1-48](file://crates/qms-kernel/src/outbox.rs#L1-L48)
- [crates/qms-api/src/routes/outbox.rs:30-60](file://crates/qms-api/src/routes/outbox.rs#L30-L60)
- [migrations/20261205000004_outbox_delivery.sql:1-6](file://migrations/20261205000004_outbox_delivery.sql#L1-L6)
- [migrations/20261205000007_outbox_worker.sql:1-15](file://migrations/20261205000007_outbox_worker.sql#L1-L15)

### “发送或出队不等于已生效”的严格边界

这一原则是整个出站模块最重要的行为约束。

**发送 ≠ 生效。** worker 使用明文 HTTP/1.1 POST 向源系统业务 API 发送 JSON CloudEvent 负载。只有返回 2xx 响应才被记为 `DELIVERED`，其他 HTTP 码和连接错误都视为 `FAILED`。但即使成功，也仍然处于 `PUBLISHED` 状态，代表命令已离开平台、而不是库存已经隔离。

**出队 ≠ 已接收。** 一次 claim 只是在数据库中写入 `claimed_by` 和租约到期时间。另一个工作进程仍可能在旧租约过期后接管这条消息，因此幂等键必须传给源系统。

**有效 = 已确认。** 真正的隔离完成需要源系统返回成功回执后，由业务侧把 `DELIVERED` 结果回写。这个回写可以是后端 worker 自动调用，也可以是外部连接器经过 `delivery-attempt` 接口确认。一旦状态变为 `PUBLISHED`，就关闭再次投递通道。

`Expired` 是一个容易被忽视的保护：如果命令携带的截止时间已到，worker 不会把命令发给源系统。原因是该决定可能已经无法覆盖目标实体；应该发一条新命令，而不是继续执行陈旧指令。

```mermaid
flowchart TD
    Start["收到待投递命令"] --> CheckDeadline["检查截止时间"]
    CheckDeadline --> Passed{"截止时间是否已过？"}
    Passed -->|是| Expire["标记为已过期<br/>停止投递"]
    Passed -->|否| Claim["取得租约并跳过锁定"]
    Claim --> Send["向源系统业务 API POST CloudEvent"]
    Send --> Result{"HTTP 响应类型"}
    Result -->|2xx| Delivered["记录 DELIVERED<br/>状态变为 PUBLISHED"]
    Result -->|非 2xx| Failed["记录 FAILED<br/>递增尝试次数"]
    Failed --> Reached{"是否达到最大尝试次数？"}
    Reached -->|否| Backoff["计算下次尝试时间"]
    Reached -->|是| DeadLetter["转入死信并保留最后错误"]
    Delivered --> End["等待最终回执"]
    DeadLetter --> Human["等待人工重放"]
    Expire --> End
    Human --> Budget["重置预算后再试"]
```

**图表来源**   
- [crates/qms-kernel/src/outbox.rs:50-117](file://crates/qms-kernel/src/outbox.rs#L50-L117)
- [crates/qms-api/src/outbox_worker.rs:245-325](file://crates/qms-api/src/outbox_worker.rs#L245-L325)

**章节来源**   
- [crates/qms-api/src/outbox_worker.rs:220-325](file://crates/qms-api/src/outbox_worker.rs#L220-L325)
- [crates/qms-kernel/src/outbox.rs:1-25](file://crates/qms-kernel/src/outbox.rs#L1-L25)

### Outbox Worker 单独进程的调度流程

Outbox worker 是独立进程，对应二进制 `qms-outbox-worker`。它的生命周期分为三步：

1. **批量查找**：用 `SELECT FOR UPDATE SKIP LOCKED` 选取本租户下符合租约和下次尝试时间的 PENDING 消息。
2. **逐个投递**：解析目标来源系统，构造 idempotency key，通过明文 TCP POST JSON。
3. **落库记录**：根据内核策略计算下一个状态，写入尝试次数、错误信息、下次尝试时间和审计日志，然后释放租约。

#### 关键设计要点

| 设计点 | 处理方式 | 收益 |
|---|---|---|
| 多实例安全 | `claimed_by`、`claim_expires_at` 与 `SKIP LOCKED` | 崩溃进程不会永久占用消息 |
| 并发重复保护 | `FOR UPDATE` + 幂等请求头 | 同一消息不会被同时投递 |
| 退避热重试 | `next_attempt_at` 与指数退避 | 防止失败链路持续占满连接池 |
| 超时保护 | `request_timeout` 包裹完整网络读写 | 远端挂起不会长期拖住 worker |
| 明文限制 | 只接受 `http://` 地址 | 避免意外降级或依赖加密客户端 |
| 直连源系统 | 无第三方 HTTP 客户端栈 | 离线环境可用，且请求结束后关闭连接 |

#### 默认与可调参数

| 环境变量 | 必需 | 默认值 | 用途 |
|---|---:|---:|---|
| `QMS_OUTBOX_TENANT_ID` | 是 | 无 | worker 服务的租户 ID |
| `QMS_OUTBOX_ENDPOINTS` | 是 | 无 | `SYSTEM=url` 列表，以分号分隔 |
| `QMS_OUTBOX_WORKER_ID` | 否 | `qms-outbox-worker` | 工单认领标记，便于识别负责人 |
| `QMS_OUTBOX_LEASE_SECONDS` | 否 | `60` | 租约有效期 |
| `QMS_OUTBOX_TIMEOUT_MS` | 否 | `10000` | 单次请求超时 |
| `QMS_OUTBOX_BATCH_SIZE` | 否 | `10` | 单轮最多认领的消息数量 |

#### 调度主循环时序

```mermaid
sequenceDiagram
    participant Scheduler as "调度循环"
    participant DB as "PostgreSQL"
    participant Worker as "Outbox worker"
    participant Source as "源系统业务 API"

    Scheduler->>DB: "查询 tenant_id、status=PENDING<br/>租约已过期、下次尝试时间已到"
    DB-->>Scheduler: "候选消息行"
    Scheduler->>DB: "更新 claimed_by 与租约到期时间"
    DB-->>Scheduler: "确认拥有租约"
    Scheduler->>Source: "POST CloudEvent<br/>带幂等键与超时"
    Source-->>Scheduler: "HTTP 状态码与响应体"
    Scheduler->>DB: "记录 outcome、attempts、下次尝试时间"
    DB-->>Scheduler: "写入审计日志并提交事务"
    Scheduler->>Scheduler: "若无更多待发消息则休眠等待"
```

**图表来源**   
- [crates/qms-api/src/outbox_worker.rs:220-460](file://crates/qms-api/src/outbox_worker.rs#L220-L460)

**章节来源**   
- [crates/qms-api/src/outbox_worker.rs:150-220](file://crates/qms-api/src/outbox_worker.rs#L150-L220)
- [crates/qms-api/src/outbox_worker.rs:220-460](file://crates/qms-api/src/outbox_worker.rs#L220-L460)
- [crates/qms-kernel/src/outbox_worker.rs:1-58](file://crates/qms-kernel/src/outbox_worker.rs#L1-L58)

### 消息状态迁移规则、出队重试与死信

投递策略的核心是纯函数 `record_attempt`。它的输入是当前状态、已有尝试次数、最大尝试次数和本次投递结果，输出是下一步状态和新的尝试次数。

#### 主要校验规则

- 若 `max_attempts < 1`，立即拒绝，错误码为 `OUTBOX_INVALID_MAX_ATTEMPTS`。
- 已 `Published` 的消息不得再次尝试，返回 `OUTBOX_ALREADY_PUBLISHED`。
- 已进入死信的消息不得自动重试，返回 `OUTBOX_DEAD_LETTERED`。
- 已 `Expired` 的消息不得重试，返回 `OUTBOX_EXPIRED`。
- 只有在 `Pending` 时才会真正递增尝试次数。

#### 状态迁移

```mermaid
stateDiagram-v2
    [*] --> Pending : "命令创建"
    Pending --> Published : "成功投递"
    Pending --> Pending : "失败但未达上限<br/>设置 next_attempt_at"
    Pending --> DeadLetter : "失败且达到最大尝试次数"
    Pending --> Expired : "到达 deadline 后仍未投递"
    DeadLetter --> Pending : "人工重放<br/>恢复预算"
    Published --> [*] : "完成"
    Expired --> [*] : "应下发新命令"
```

**图表来源**   
- [crates/qms-kernel/src/outbox.rs:50-117](file://crates/qms-kernel/src/outbox.rs#L50-L117)
- [crates/qms-api/src/routes/outbox.rs:60-160](file://crates/qms-api/src/routes/outbox.rs#L60-L160)

#### 退避策略

退避基于尝试次数采用指数增长，单位是秒，并设置了最大上限：

- 退避次数由尝试次数映射成 2 的幂。
- 幂次被限制为 0~16，避免极端延迟。
- 最长等待时间为 `MAX_BACKOFF_SECONDS`，即 300 秒。
- worker 通过 `next_attempt_at` 跳过未到期的失败消息，而不是频繁扫描。

#### delivery-attempt 语义

`delivery-attempt` 是一条面向外部连接器、测试工具或上游批处理器的“回执写入”入口。它的作用是把“发送成功”转为“最终状态”。例如：

- 反复提交 `FAILED` 会逐步增加 `attempts`。
- 达到默认最大尝试次数后，下一条失败回执会被拒绝。
- 提交 `DELIVERED` 后状态变为 `PUBLISHED`。
- 已 `PUBLISHED` 后再提交任何回执都会被拒绝。

E2E 用例验证了五个关键断言：前几次失败保持 `PENDING` 并递增尝试次数；第 5 次失败转入 `DEAD_LETTER`；死信后的再次投递返回 `OUTBOX_DEAD_LETTERED`；列表包含 `last_error`；人工重放后 `attempts` 回到 0，审计链仍能完整验真。

**章节来源**   
- [crates/qms-kernel/src/outbox.rs:50-117](file://crates/qms-kernel/src/outbox.rs#L50-L117)
- [apps/web/e2e/outbox-delivery.spec.ts:1-143](file://apps/web/e2e/outbox-delivery.spec.ts#L1-L143)

### 回放、delivery-attempt 与最终回执确认

回放和回执是两个互补但语义不同的能力。

#### 回放（replay）

回放是对**失败或未完成的出站命令**做的人工干预。它有以下保护：

1. 必须提供文本原因。
2. 已 `PUBLISHED` 的命令禁止回放。
3. `EXPIRED` 的命令禁止回放，因为原决定不再适用。
4. 死信回放会把 `attempts` 重置为 0，重新赋予完整的自动重试预算。
5. 普通未完成消息回放会在现有尝试次数基础上加 1。
6. 回放支持 `dry_run`，可预览预期状态而不实际修改数据。
7. 每次回放都会写入审计日志。

#### delivery-attempt 与最终确认

`delivery-attempt` 更适合自动化连接器。它会依据 `record_attempt` 的规则推进状态，但不一定立即变成 `PUBLISHED`——只有明确收到 `DELIVERED` 才关闭投递循环。

两条路径的共同点是：**它们都不代替源系统确认业务结果**。真正的隔离完成仍需源系统业务 API 返回成功的业务回执。

```mermaid
flowchart LR
    Pending["PENDING"] --> Replay["人工重放"]
    Pending --> DeliveryAttempt["delivery-attempt 报告 FAILED"]
    Replay --> BudgetReset["死信恢复为零次预算"]
    BudgetReset --> Pending
    DeliveryAttempt --> Retry["未到上限则设置下次尝试时间"]
    Retry --> Pending
    DeliveryAttempt --> DeadLetter["达到最大次数"]
    DeadLetter --> Replay
    DeliveryAttempt --> DeliveredReport["delivery-attempt 报告 DELIVERED"]
    DeliveredReport --> Published["PUBLISHED"]
    Published --> Closed["不再接收回执或回放"]
```

**图表来源**   
- [crates/qms-api/src/routes/outbox.rs:60-200](file://crates/qms-api/src/routes/outbox.rs#L60-L200)
- [crates/qms-kernel/src/outbox.rs:50-117](file://crates/qms-kernel/src/outbox.rs#L50-L117)
- [apps/web/e2e/outbox-delivery.spec.ts:50-143](file://apps/web/e2e/outbox-delivery.spec.ts#L50-L143)

**章节来源**   
- [crates/qms-api/src/routes/outbox.rs:1-200](file://crates/qms-api/src/routes/outbox.rs#L1-L200)
- [apps/web/e2e/outbox-delivery.spec.ts:1-143](file://apps/web/e2e/outbox-delivery.spec.ts#L1-L143)

### 前端 OutboxSection 监控界面

前端 `OutboxSection` 的职责是呈现**未送达**的出站任务，而不是全部历史。这是有意的设计：已送达的命令不应再出现在人工工作台。

#### 页面行为

| 交互 | 行为 |
|---|---|
| 加载出站列表 | 读取当前租户的 `outbox_messages` 快照 |
| 过滤已完成项 | 排除状态为 `PUBLISHED` 的消息 |
| 选择目标消息 | 高亮选中项并清空上次错误 |
| 查看消息详情 | 显示状态、尝试次数、命令 ID、最后错误、租约和重试时间 |
| 填写原因并提交 | 调用回放接口并刷新列表 |
| 回放失败 | 显示具体错误代码，不伪造成功 |
| 回放成功 | 显示新状态和新尝试次数，并更新缓存 |

#### 前端展示的关键字段

- 消息标签：目标系统名称与参考编号。
- 状态标签：由后端状态翻译得到。
- 尝试次数：当前尝试数除以最大尝试次数。
- 命令 ID、最后错误、认领人、认领过期时间、下次尝试时间、死信时间。
- 回放按钮与原因输入框。

#### 单元与端到端测试覆盖

单元测试覆盖了：

- 死信消息展示，且不含已送达消息。
- 语言切换后文案正确。
- 重放时必须填写原因。
- 重放成功后更新缓存、显示新预算。
- 重放失败不显示“已重放”。
- 空列表显示明确结论。

端到端测试进一步覆盖真实 PostgreSQL 场景，包括有限重试、死信、重放、审计链验真以及最终回执转换为 `PUBLISHED`。

```mermaid
classDiagram
    class OutboxSection {
        +api
        +selectedId
        +reason
        +error
        +errorMessage(cause) string
        +messageLabel(message) string
        +statusLabel(message) string
        +submitReplay() void
    }

    class OutboxMessage {
        +id
        +tenant_id
        +status
        +attempts
        +maxAttempts
        +commandId
        +targetSystem
        +targetRef
        +lastError
        +claimedBy
        +claimExpiresAt
        +nextAttemptAt
        +deadLetteredAt
        +publishedAt
        +createdAt
    }

    OutboxSection --> OutboxMessage : "渲染和回放"
```

**图表来源**   
- [apps/web/src/features/outbox/OutboxSection.tsx:1-168](file://apps/web/src/features/outbox/OutboxSection.tsx#L1-L168)
- [apps/web/src/features/outbox/OutboxSection.test.tsx:1-208](file://apps/web/src/features/outbox/OutboxSection.test.tsx#L1-L208)

**章节来源**   
- [apps/web/src/features/outbox/OutboxSection.tsx:1-168](file://apps/web/src/features/outbox/OutboxSection.tsx#L1-L168)
- [apps/web/src/features/outbox/OutboxSection.test.tsx:1-208](file://apps/web/src/features/outbox/OutboxSection.test.tsx#L1-L208)

### 数据库结构与持久化检查点

出站投递的状态变化完全落在 PostgreSQL 中。相关变更分布在多个迁移文件中，而本文重点涉及两个关键迁移。

#### 投递结果检查点

该迁移在 `outbox_messages` 上增加：

| 字段 | 用途 |
|---|---|
| `last_error` | 保存最后失败的原始原因，避免重试掩盖失败细节 |
| `dead_lettered_at` | 精确记录自动预算耗尽的时间点 |

#### 工作进程检查点

该迁移增加了四列和一个索引：

| 字段 | 用途 |
|---|---|
| `claimed_by` | 标识持有租约的 worker |
| `claimed_at` | 记录认领时间 |
| `claim_expires_at` | 租约失效时间 |
| `next_attempt_at` | 因失败而退避时的下次投递时间 |

索引条件是 `status = 'PENDING'`，确保 worker 的批量查询只扫描待发送消息。

#### 查询与安全

出站列表使用 `SELECT * FROM outbox_messages WHERE tenant_id = $1 ORDER BY created_at DESC LIMIT $2`，并通过 `begin_tenant` 绑定租户上下文。这意味着：

- 租户隔离由 SQL 参数和运行时租户 ID 共同保证。
- 前端只能看到自己租户内的出站消息。
- 列表不包含 `PUBLISHED` 以外状态的二次过滤，应用层负责展示逻辑。
- 查询使用显式 `LIMIT`，防止大量历史数据一次性返回。

**章节来源**   
- [migrations/20261205000004_outbox_delivery.sql:1-6](file://migrations/20261205000004_outbox_delivery.sql#L1-L6)
- [migrations/20261205000007_outbox_worker.sql:1-15](file://migrations/20261205000007_outbox_worker.sql#L1-L15)
- [crates/qms-api/src/routes/outbox.rs:60-90](file://crates/qms-api/src/routes/outbox.rs#L60-L90)

### Worker 部署与环境配置

#### 部署形态

- binary：`qms-outbox-worker`
- 运行模式：长期进程，无请求周期，内部循环不断扫描待发消息
- 单租户模式：通过环境变量指定一个 `tenant_id`
- 无共享内存：所有状态保存在 PostgreSQL
- 零额外网络库：使用 tokio TCP stream 手工实现最简 HTTP/1.1 POST

#### 部署检查清单

| 项目 | 要求 |
|---|---|
| 租户 ID | 必须存在且格式合法 |
| 源系统 endpoint | 至少一个有效的 `SYSTEM=http://host:port/path` 映射 |
| endpoint 协议 | 仅 `http://` |
| 网络权限 | worker 能访问目标源系统和数据库 |
| 数据库迁移 | `outbox_delivery` 与 `outbox_worker` 均已执行 |
| 审计日志 | `append_audit` 所在 schema 可写 |
| 进程退出策略 | 信号退出而非暴力杀死，避免长事务卡住 |

#### 端点与租户隔离示例

配置文件以键值对形式把来源系统名映射到 base URL 与路径。worker 会从 CloudEvent 的 `data.target_source_system` 提取目标系统；找不到 endpoint 的消息会留在 `PENDING`，由人工排查。

#### 调试技巧

1. 先检查 `outbox_messages.status` 和 `attempts`。
2. 如果一直是 `PENDING`，查看 `next_attempt_at` 是否还未来到。
3. 如果长期有 `claimed_by`，检查是否有 worker 进程崩溃留下过期租约。
4. 如果停留在 `PUBLISHED` 但没有业务隔离，确认源系统是否回写了 `DELIVERED`。
5. 如果状态为 `EXPIRED`，应重新下发命令，而不是回放。
6. 如果状态为 `DEAD_LETTER`，必须先人工重放，才能重新获得 5 次预算。

**章节来源**   
- [crates/qms-api/src/outbox_worker.rs:120-220](file://crates/qms-api/src/outbox_worker.rs#L120-L220)
- [crates/qms-api/tests/outbox_worker.rs:1-120](file://crates/qms-api/tests/outbox_worker.rs#L1-L120)

### 故障诊断与告警建议

#### 常见问题矩阵

| 现象 | 可能原因 | 处置方式 |
|---|---|---|
| 一直 `PENDING` | endpoint 未配置、源系统域名不可解析、或认证失败 | 核对 `QMS_OUTBOX_ENDPOINTS` 和下游连通性 |
| 尝试次数稳定但不前进 | `next_attempt_at` 未到 | 等待退避结束，不要强行重启 worker |
| 突然跳到 `DEAD_LETTER` | 已达到默认 5 次投递上限 | 人工核查最后错误并执行重放 |
| 出现 `EXPIRED` | 命令携带的截止时间已过 | 重新下发新命令 |
| 返回列表为空 | 所有命令都已送达，或当前租户无出站消息 | 正常状态 |
| 前端提示无未送达指令 | 列表中只有 `PUBLISHED` | 正常状态 |
| 回放返回 `OUTBOX_ALREADY_PUBLISHED` | 命令已成功发送 | 不应再次回放，应走回执流程 |
| 回放返回 `OUTBOX_DEAD_LETTERED` | 路由或回放目标本身已终结 | 检查接口参数和租户 |
| 回放返回 `OUTBOX_EXPIRED` | 命令已过截止时间 | 重新下发命令 |

#### 建议指标

| 指标 | 建议阈值 | 含义 |
|---|---|---|
| `PENDING` 总数 | 接近 0 | 出站积压 |
| `next_attempt_at` 大于当前时间很久的 `PENDING` 比例 | 健康 | 属于退避期，不需要误报 |
| `DEAD_LETTER` 累积量 | 应接近 0 | 投递能力下降 |
| `EXPIRED` 增量 | 应接近 0 | 业务计划过期 |
| 播放耗时分布 | 需低于 `request_timeout` | 网络连接或远端处理异常 |
| 租户级别 error rate | 接近 0 | 源系统不可用 |
| 租户级别 `PUBLISHED` 比率 | 接近 `PENDING + PUBLISHED + DEAD_LETTER + EXPIRED` | 投递闭环 |

#### 建议告警规则

1. **积压告警**：某个租户在 5 分钟内新增 `PENDING` 且没有进展。
2. **死信告警**：任意租户在 1 小时内新增 `DEAD_LETTER`。
3. **超时告警**：worker 单次 delivery-attempt 平均耗时接近 `QMS_OUTBOX_TIMEOUT_MS`。
4. **过期告警**：`EXPIRED` 增量上升时通知业务负责人。
5. **连接告警**：endpoint 连接失败次数上升。
6. **审计断链告警**：`OUTBOX_DELIVERY_ATTEMPT`、`OUTBOX_REPLAYED` 与业务动作之间缺失关联。
7. **前端可用性告警**：`listOutboxMessages` 或 `replayOutboxMessage` 错误率上升。

#### 诊断流程

```mermaid
flowchart TD
    Observe["监控发现出站异常"] --> State["查看最新一条 PENDING 的状态与 attempts"]
    State --> Time{"next_attempt_at 是否已过？"}
    Time -->|否| Wait["等待退避"]
    Time -->|是| Error{"last_error 是否为空？"}
    Error -->|否| Inspect["分析最后一次失败详情"]
    Error -->|是| Network["检查 endpoint、DNS、端口、代理"]
    Inspect --> Rule{"attempts 是否已达默认上限？"}
    Rule -->|否| Retry["等待下次投递"]
    Rule -->|是| Dead["进入 DEAD_LETTER"]
    Dead --> Replay["执行人工重放并记录原因"]
    Replay --> Confirm["确认源系统返回 DELIVERED"]
    Confirm --> Publish["状态变为 PUBLISHED"]
    Publish --> Resolve["告警清除"]
    Network --> Connect["修复连通性后观察下一轮"]
    Connect --> Resolve
    Wait --> Resolve
```

**图表来源**   
- [apps/web/e2e/outbox-delivery.spec.ts:50-143](file://apps/web/e2e/outbox-delivery.spec.ts#L50-L143)
- [crates/qms-api/src/outbox_worker.rs:325-460](file://crates/qms-api/src/outbox_worker.rs#L325-L460)
- [crates/qms-kernel/src/outbox.rs:50-117](file://crates/qms-kernel/src/outbox.rs#L50-L117)

**章节来源**   
- [apps/web/e2e/outbox-delivery.spec.ts:1-143](file://apps/web/e2e/outbox-delivery.spec.ts#L1-L143)
- [apps/web/src/features/outbox/OutboxSection.test.tsx:1-208](file://apps/web/src/features/outbox/OutboxSection.test.tsx#L1-L208)

### 结论

Outbox 出站模块通过清晰的状态机、有限的自动重试、明确的租约和幂等键，实现了三个运维价值：

1. **不可丢失**：崩溃、重启和网络闪断都不会导致命令消失。
2. **不可隐藏**：每次失败都保留 `last_error`，耗尽后进入死信。
3. **可干预**：回放与 `delivery-attempt` 给人工与自动化系统提供了两种受控的恢复通道。

最重要的是语义边界：**出队不是交付，POST 成功也不是库存隔离**。只有通过业务回执把状态推进到 `PUBLISHED`，才算完成交付闭环。`EXPIRED` 和 `DEAD_LETTER` 分别代表时效性失效与预算耗尽，二者都应该被主动监控并在操作台显示，而不是让自动重试掩盖真实故障。

在生产环境中，建议把 `PENDING`、`DEAD_LETTER`、`EXPIRED`、`last_error`、`next_attempt_at` 和审计动作统一接入监控，并明确：前台只能重放未完成命令，已送达命令只能走回执确认。这样既能快速定位问题，又不会因为便捷的重放功能破坏隔离的安全性。

[无源码引用；本节总结前述实现与设计决策]