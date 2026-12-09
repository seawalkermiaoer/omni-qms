# Outbox 消息模型与投递状态机

<cite>
**本文档引用的文件**
- [migrations/20261205000004_outbox_delivery.sql](file://migrations/20261205000004_outbox_delivery.sql)
- [migrations/20261205000007_outbox_worker.sql](file://migrations/20261205000007_outbox_worker.sql)
- [crates/qms-kernel/src/outbox.rs](file://crates/qms-kernel/src/outbox.rs)
- [crates/qms-kernel/src/outbox_worker.rs](file://crates/qms-kernel/src/outbox_worker.rs)
- [crates/qms-kernel/tests/outbox_delivery.rs](file://crates/qms-kernel/tests/outbox_delivery.rs)
- [crates/qms-api/src/routes/outbox.rs](file://crates/qms-api/src/routes/outbox.rs)
- [crates/qms-api/src/outbox_worker.rs](file://crates/qms-api/src/outbox_worker.rs)
- [crates/qms-api/tests/outbox_delivery.rs](file://crates/qms-api/tests/outbox_delivery.rs)
- [apps/web/src/features/outbox/OutboxSection.tsx](file://apps/web/src/features/outbox/OutboxSection.tsx)
- [apps/web/src/features/outbox/OutboxSection.test.tsx](file://apps/web/src/features/outbox/OutboxSection.test.tsx)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：最小示例与状态迁移表](#附录最小示例与状态迁移表)

## 简介

本仓库实现了"受限出箱（Bounded Outbox）"交付机制：一条命令被写入 `outbox_messages` 后，由后台 Worker 或连接器重复尝试投递到外部源系统；当投递失败次数达到上限后，消息进入死信（Dead Letter）状态，不再自动重试。一条已投递的命令不会被再次尝试，死信消息也不会被自动重试——只有人工重放才会给它一次新的尝试预算。该设计的核心目标是把"失败的边界从无限重试"收敛为"有限重试 + 死信 + 人工介入"，让失败永远不会被无限重试所掩盖。

本文档围绕以下主题展开：

- `outbox_messages` 表扩展字段 `last_error`、`dead_lettered_at` 的含义与作用
- `DeliveryState` 四种状态的语义、`as_str` / `parse` 双向转换与 JSON 序列化格式（`SCREAMING_SNAKE_CASE`）
- `DeliveryOutcome` 与 `DeliveryError` 的错误分类
- `record_attempt(current, attempts, max_attempts, outcome)` → `DeliveryDecision` 的状态迁移规则
- `DEFAULT_MAX_ATTEMPTS=5` 的默认值及配置方式
- `DeliveryDecision{state, attempts}` 如何更新数据库
- "已投递的命令不会再被尝试，死信消息不会被自动重试"的设计原则
- 与 API 路由 `/api/v1/outbox*` 和前端 `OutboxSection` 的数据结构映射

[本节不直接分析具体源文件，故不提供章节来源]

## 项目结构

Outbox 能力横跨三层：持久化层（SQL 迁移）、内核逻辑层（状态机与策略）、API 暴露层（HTTP 路由）以及前端展示层。

```mermaid
graph TB
    subgraph "前端"
        Web["apps/web<br/>OutboxSection.tsx"]
    end

    subgraph "API 服务 crates/qms-api"
        Router["routes/outbox.rs<br/>list / replay / delivery-attempt"]
        WorkerServer["outbox_worker.rs<br/>轮询 & 投递"]
    end

    subgraph "内核逻辑 crates/qms-kernel"
        KernelOutbox["outbox.rs<br/>DeliveryState / Outcome / Decision"]
        KernelWorker["outbox_worker.rs<br/>is_claimable / backoff"]
    end

    subgraph "持久化 migrations"
        Mig04["20261205000004<br/>last_error / dead_lettered_at"]
        Mig07["20261205000007<br/>claimed_by / next_attempt_at"]
        DB[("PostgreSQL<br/>outbox_messages")]
    end

    Web --> Router
    Router --> KernelOutbox
    Router --> DB
    WorkerServer --> KernelOutbox
    WorkerServer --> KernelWorker
    WorkerServer --> DB
    Mig04 --> DB
    Mig07 --> DB
```

**图示来源**
- [migrations/20261205000004_outbox_delivery.sql:1-6](file://migrations/20261205000004_outbox_delivery.sql#L1-L6)
- [migrations/20261205000007_outbox_worker.sql:1-15](file://migrations/20261205000007_outbox_worker.sql#L1-L15)
- [crates/qms-kernel/src/outbox.rs:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)
- [crates/qms-api/src/routes/outbox.rs:1-330](file://crates/qms-api/src/routes/outbox.rs#L1-L330)

**章节来源**
- [migrations/20261205000004_outbox_delivery.sql:1-6](file://migrations/20261205000004_outbox_delivery.sql#L1-L6)
- [migrations/20261205000007_outbox_worker.sql:1-15](file://migrations/20261205000007_outbox_worker.sql#L1-L15)
- [crates/qms-kernel/src/outbox.rs:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)
- [crates/qms-api/src/routes/outbox.rs:1-330](file://crates/qms-api/src/routes/outbox.rs#L1-L330)

## 核心组件

### `DeliveryState`：消息的生命周期位置

`DeliveryState` 是定义在 `qms-kernel::outbox` 中的枚举，描述一条消息处于投递生命周期的哪个阶段。它通过 `#[serde(rename_all = "SCREAMING_SNAKE_CASE")]` 注解，将 Rust 枚举变体直接序列化为大写蛇形字符串，因此：

| 枚举变体 | `as_str()` 输出 | JSON / 存储字符串 | 语义 |
| --- | --- | --- | --- |
| `Pending` | `"PENDING"` | `PENDING` | 尚未成功投递，可被 Worker 申领并继续重试 |
| `Published` | `"PUBLISHED"` | `PUBLISHED` | 已成功投递；绝不被再次尝试 |
| `DeadLetter` | `"DEAD_LETTER"` | `DEAD_LETTER` | 尝试次数耗尽，进入死信；绝不被自动重试 |
| `Expired` | `"EXPIRED"` | `EXPIRED` | 命令过期（超过截止时间），不再投递 |

`as_str()` 返回指向静态字符串的引用，`parse(value: &str)` 做反向解析，对未知字符串返回 `None`。二者共同构成"名称 ⇄ 枚举"的双向契约，保证数据库、JSON 传输与内存态三者一致。

**章节来源**
- [crates/qms-kernel/src/outbox.rs:14-45](file://crates/qms-kernel/src/outbox.rs#L14-L45)

### `DeliveryOutcome`：单次投递尝试的结果

`DeliveryOutcome` 描述一次投递尝试的外部结果，同样使用 `SCREAMING_SNAKE_CASE` 序列化。

| 枚举变体 | 含义 |
| --- | --- |
| `Delivered` | 投递成功（连接器确认写入目标系统） |
| `Failed` | 投递失败，需记录并决定是否继续重试 |
| `Expired` | 命令已超过截止时间，未发送即视为过期 |

**章节来源**
- [crates/qms-kernel/src/outbox.rs:47-69](file://crates/qms-kernel/src/outbox.rs#L47-L69)

### `DeliveryError`：尝试不可被记录的拒绝原因

`DeliveryError` 表示"本次调用不应被记录"，分为四类：

| 错误类型 | 触发条件 |
| --- | --- |
| `AlreadyDelivered` | 当前状态已是 `Published`，已送达的命令不允许再尝试 |
| `DeadLettered` | 当前状态是 `DeadLetter`，死信不再被自动重试 |
| `Expired` | 当前状态是 `Expired`，已过期命令不再投递 |
| `InvalidMaxAttempts` | `max_attempts < 1`，交付上限必须至少为 1 |

**章节来源**
- [crates/qms-kernel/src/outbox.rs:71-82](file://crates/qms-kernel/src/outbox.rs#L71-L82)

### `DeliveryDecision`：状态迁移的结果

`DeliveryDecision` 是一个轻量结构体，包含两个字段：迁移后的 `state` 和递增后的 `attempts`。它是 `record_attempt` 的唯一返回值（成功时包裹在 `Ok` 中）。

**章节来源**
- [crates/qms-kernel/src/outbox.rs:84-87](file://crates/qms-kernel/src/outbox.rs#L84-L87)

## 架构总览

下图展示了一条消息从"待投递"到"最终终态"的整体流转，涵盖 API 路由、内核状态机与数据库落盘三者的交互。

```mermaid
sequenceDiagram
    participant Connector as "连接器/Worker"
    participant Route as "delivery_attempt 路由"
    participant Kernel as "record_attempt 状态机"
    participant DB as "outbox_messages 表"

    Connector->>Route: POST /outbox/{id}/delivery-attempt {outcome}
    Route->>DB: SELECT * FOR UPDATE（行级锁）
    Route->>Kernel: record_attempt(current, attempts, MAX, outcome)
    Kernel-->>Route: DeliveryDecision 或 DeliveryError
    Route->>DB: UPDATE status / attempts / timestamps
    Route-->>Connector: outbox_json 渲染结果

    Note over Kernel: 仅 Pending 允许进入内部分支
    Note over DB: last_error、dead_lettered_at、expired_at 按条件填充
```

**图示来源**
- [crates/qms-api/src/routes/outbox.rs:215-320](file://crates/qms-api/src/routes/outbox.rs#L215-L320)
- [crates/qms-kernel/src/outbox.rs:88-117](file://crates/qms-kernel/src/outbox.rs#L88-L117)

## 详细组件分析

### 1. `outbox_messages` 表的 `last_error` 与 `dead_lettered_at` 扩展

这两个字段由迁移 `20261205000004_outbox_delivery.sql` 引入，用于解决"失败被无限重试掩盖"的问题：

- `last_error text`：最近一次失败时的错误详情。只有在失败（`Failed` 或 `Expired`）时才写入，否则置空。它保证人类可以追溯最后一次失败的原因，而不会因为后续的重试覆盖而丢失。
- `dead_lettered_at timestamptz`：死信被标记的时刻。一旦进入 `DEAD_LETTER` 状态，该时间戳被写为当前时刻。它与 `last_error` 一起提供完整的失败可视性，使死信永远不会隐藏在无限重试之后。

后续的 `20261205000007_outbox_worker.sql` 又补充了 `claimed_by`、`claimed_at`、`claim_expires_at`、`next_attempt_at` 四个列，配合 `idx_outbox_messages_claimable` 索引，实现 Worker 的租约领取与退避调度。

**章节来源**
- [migrations/20261205000004_outbox_delivery.sql:1-6](file://migrations/20261205000004_outbox_delivery.sql#L1-L6)
- [migrations/20261205000007_outbox_worker.sql:1-15](file://migrations/20261205000007_outbox_worker.sql#L1-L15)

### 2. `record_attempt` 的状态迁移规则

`record_attempt(current, attempts, max_attempts, outcome)` 是状态机的核心。它的执行流程如下：

1. **前置校验**：若 `max_attempts < 1`，直接返回 `Err(InvalidMaxAttempts)`。
2. **当前状态准入**：`Published`、`DeadLetter`、`Expired` 三种终态直接返回对应拒绝错误；只有 `Pending` 才进入内部分支。
3. **递增计数**：`attempts = attempts + 1`。
4. **依据结果决定新状态**：
   - `Delivered` → `Published`
   - `Expired` → `Expired`
   - `Failed` 且 `attempts >= max_attempts` → `DeadLetter`
   - `Failed` 且 `attempts < max_attempts` → 保持 `Pending`

```mermaid
flowchart TD
    Start(["record_attempt(current, attempts, max_attempts, outcome)"]) --> CheckMax{"max_attempts < 1 ?"}
    CheckMax -->|是| ErrMax["返回 InvalidMaxAttempts"]
    CheckMax -->|否| CheckCurrent{"current == Pending ?"}
    CheckCurrent -->|No Published| ErrDel["返回 AlreadyDelivered"]
    CheckCurrent -->|No DeadLetter| ErrDL["返回 DeadLettered"]
    CheckCurrent -->|No Expired| Exp["返回 Expired"]
    CheckCurrent -->|是| Inc["attempts += 1"]
    Inc --> Which{"outcome ?"}
    Which -->|Delivered| SetPub["state = PUBLISHED"]
    Which -->|Expired| SetExp["state = EXPIRED"]
    Which -->|Failed 且 attempts >= max| SetDL["state = DEAD_LETTER"]
    Which -->|Failed 且 attempts < max| KeepPend["state = PENDING"]
    SetPub --> Ok(["返回 DeliveryDecision"])
    SetExp --> Ok
    SetDL --> Ok
    KeepPend --> Ok
```

**图示来源**
- [crates/qms-kernel/src/outbox.rs:88-117](file://crates/qms-kernel/src/outbox.rs#L88-L117)

### 3. `DEFAULT_MAX_ATTEMPTS` 的默认值与配置方式

- 默认值：`pub const DEFAULT_MAX_ATTEMPTS: i32 = 5`，位于 `qms-kernel::outbox`。
- 在 API 路由 `delivery_attempt` 中直接使用 `DEFAULT_MAX_ATTEMPTS` 作为 `max_attempts` 传给 `record_attempt`。
- 前端通过 API 返回的 `max_attempts` 字段（后端在 `outbox_json` 中硬编码填充 `DEFAULT_MAX_ATTEMPTS`）进行展示与校验。

目前该常量以代码内联常量的方式存在，API 层与前端均通过 `DEFAULT_MAX_ATTEMPTS` 引用，从而保证三方一致。

**章节来源**
- [crates/qms-kernel/src/outbox.rs:10](file://crates/qms-kernel/src/outbox.rs#L10)
- [crates/qms-api/src/routes/outbox.rs:38-39](file://crates/qms-api/src/routes/outbox.rs#L38-L39)
- [crates/qms-api/src/routes/outbox.rs:61](file://crates/qms-api/src/routes/outbox.rs#L61)
- [crates/qms-api/src/routes/outbox.rs:270](file://crates/qms-api/src/routes/outbox.rs#L270)

### 4. `DeliveryDecision` 如何更新数据库

路由层的 `UPDATE` 语句根据 `decision.state` 条件赋值：

- `status` ← `decision.state.as_str()`
- `attempts` ← `decision.attempts`
- `last_error` ← 当结果为 `Failed` 或 `Expired` 时赋 `detail`，否则置 `NULL`
- `published_at` ← 仅当状态为 `PUBLISHED` 时用 `COALESCE(published_at, now())` 回填，避免覆盖已有时间
- `dead_lettered_at` ← 仅当状态为 `DEAD_LETTER` 时用 `now()` 回填
- `expired_at` ← 仅当状态为 `EXPIRED` 时用 `now()` 回填
- `claimed_by` / `claimed_at` / `claim_expires_at` / `next_attempt_at` ← 统一置 `NULL`，释放租约

查询时使用 `SELECT ... FOR UPDATE` 获得行级锁，确保并发 Worker 不会重复投递同一条消息。

**章节来源**
- [crates/qms-api/src/routes/outbox.rs:252-300](file://crates/qms-api/src/routes/outbox.rs#L252-L300)

### 5. 为什么"已投递的命令不再被尝试，死信不会被自动重试"

这是三条相互强化的约束：

1. **幂等保护**：`record_attempt` 对 `Published` 返回 `AlreadyDelivered`，任何连接器重入都不会把状态回退。
2. **预算终止**：第 N 次 `Failed` 后进入 `DeadLetter`，下一次记录立即返回 `DeadLettered`。
3. **人工接管**：只有 `POST /replay` 会显式把状态重置为 `PENDING` 并把 `attempts` 归零（死信场景）或 `+1`（非死信场景），同时审计日志记录操作人与原因。

这一设计的目的是保证"失败有边界、失败可见、失败有人管"，而不是让系统在后台无休止地重试。

**章节来源**
- [crates/qms-kernel/src/outbox.rs:1-9](file://crates/qms-kernel/src/outbox.rs#L1-L9)
- [crates/qms-kernel/src/outbox.rs:88-117](file://crates/qms-kernel/src/outbox.rs#L88-L117)
- [crates/qms-api/src/routes/outbox.rs:105-190](file://crates/qms-api/src/routes/outbox.rs#L105-L190)

### 6. 与 qms-api/routes/outbox.rs 的数据结构映射

API 层定义了三个关键端点：

| 端点 | 行为 | 使用到的核心类型 |
| --- | --- | --- |
| `GET /api/v1/outbox?limit=N` | 列出租户下的出箱消息（按 `created_at DESC`） | `outbox_json(row)` 渲染所有字段 |
| `POST /api/v1/outbox/{id}/replay` | 人工重放，状态复位为 `PENDING`，`attempts` 清零（死信）或 `+1`（其他） | `DeliveryState::parse`、`DeliveryState::Expired.as_str()` |
| `POST /api/v1/outbox/{id}/delivery-attempt` | 记录一次投递结果，驱动状态迁移 | `DeliveryOutcome::parse`、`record_attempt`、`DeliveryError` |

`outbox_json` 函数把 SQL 行映射为 JSON 对象，包含 `status`、`attempts`、`max_attempts`、`last_error`、`dead_lettered_at`、`expired_at`、`claimed_by`、`claim_expires_at`、`next_attempt_at` 等字段。`delivery_error` 把 `DeliveryError` 转换为带错误码的 `ApiError`。

**章节来源**
- [crates/qms-api/src/routes/outbox.rs:33-100](file://crates/qms-api/src/routes/outbox.rs#L33-L100)
- [crates/qms-api/src/routes/outbox.rs:215-330](file://crates/qms-api/src/routes/outbox.rs#L215-L330)

### 7. 与前端 OutboxSection 的数据结构映射

前端 `OutboxSection` 使用 TypeScript 类型 `OutboxMessage` 接收后端 JSON。它只过滤 `status !== 'PUBLISHED'` 的消息，因此"已送达的命令不会出现在工作区中"——这与"已投递的命令不会再被尝试"的设计原则在 UI 侧保持一致。

UI 展示的字段包括：

| 前端字段 | 后端来源 | 说明 |
| --- | --- | --- |
| `status` | `status` | 通过 `t('outbox.status.${status}')` 本地化 |
| `attempts` / `maxAttempts` | `attempts` / `max_attempts` | 显示"尝试 X / Y" |
| `lastError` | `last_error` | 仅在非空时展示 |
| `deadLetteredAt` | `dead_lettered_at` | 仅在非空时展示 |
| `claimedBy` / `claimExpiresAt` | `claimed_by` / `claim_expires_at` | 租约信息 |
| `nextAttemptAt` | `next_attempt_at` | 下次尝试时间 |
| `commandId` | 数据字段 | 命令标识，为空时隐藏 |

测试用例还验证了：重放成功后列表刷新、错误提示翻译、`PUBLISHED` 消息被正确过滤、`DEAD_LETTER` / `EXPIRED` 状态的本地化显示。

**章节来源**
- [apps/web/src/features/outbox/OutboxSection.tsx:1-168](file://apps/web/src/features/outbox/OutboxSection.tsx#L1-L168)
- [apps/web/src/features/outbox/OutboxSection.test.tsx:1-208](file://apps/web/src/features/outbox/OutboxSection.test.tsx#L1-L208)

### 8. Worker 申领与退避策略

内核 `outbox_worker::is_claimable` 要求三点同时满足才可申领：状态为 `Pending`、租约已过期或为空、`next_attempt_at` 已过或未设置。`backoff_seconds(attempts)` 实现指数退避，上限被钳制在 `MAX_BACKOFF_SECONDS = 300` 秒。`lease_deadline` 由 `DEFAULT_LEASE_SECONDS = 60` 计算租约到期时间。这些策略保证崩溃的 Worker 不会独占消息，同时失败不会变成热重试循环。

**章节来源**
- [crates/qms-kernel/src/outbox_worker.rs:20-56](file://crates/qms-kernel/src/outbox_worker.rs#L20-L56)
- [crates/qms-api/src/outbox_worker.rs:1-60](file://crates/qms-api/src/outbox_worker.rs#L1-L60)

## 依赖关系分析

```mermaid
classDiagram
    class DeliveryState {
        +as_str() str
        +parse(value) Option~DeliveryState~
    }
    class DeliveryOutcome {
        +as_str() str
        +parse(value) Option~DeliveryOutcome~
    }
    class DeliveryError {
        +AlreadyDelivered
        +DeadLettered
        +Expired
        +InvalidMaxAttempts
    }
    class DeliveryDecision {
        +state: DeliveryState
        +attempts: i32
    }
    class OutboxRoutes {
        +list_outbox()
        +replay_outbox()
        +delivery_attempt()
        -outbox_json(row)
        -delivery_error(error)
    }
    class Migration04 {
        +last_error: text
        +dead_lettered_at: timestamptz
    }
    class Migration07 {
        +claimed_by: text
        +claimed_at: timestamptz
        +claim_expires_at: timestamptz
        +next_attempt_at: timestamptz
    }
    DeliveryState --> DeliveryDecision : "被赋值到 state"
    DeliveryOutcome --> DeliveryDecision : "驱动迁移分支"
    DeliveryError --> OutboxRoutes : "转换为 ApiError"
    OutboxRoutes --> Migration04 : "读写 last_error / dead_lettered_at"
    OutboxRoutes --> Migration07 : "读写 claimed_by / next_attempt_at"
```

**图示来源**
- [crates/qms-kernel/src/outbox.rs:14-87](file://crates/qms-kernel/src/outbox.rs#L14-L87)
- [crates/qms-api/src/routes/outbox.rs:33-100](file://crates/qms-api/src/routes/outbox.rs#L33-L100)
- [migrations/20261205000004_outbox_delivery.sql:1-6](file://migrations/20261205000004_outbox_delivery.sql#L1-L6)
- [migrations/20261205000007_outbox_worker.sql:1-15](file://migrations/20261205000007_outbox_worker.sql#L1-L15)

依赖特点：

- **低耦合**：状态机完全定义在内核（`qms-kernel::outbox`），API 层仅做请求校验、事务、SQL 映射与错误转换，不含业务决策。
- **无循环依赖**：内核不依赖 API 层；API 层依赖内核；前端依赖 API 返回的 JSON 结构。
- **单一真相源**：`DEFAULT_MAX_ATTEMPTS` 与 `DeliveryState`/`DeliveryOutcome` 的名称常量集中在内核，避免前后端与数据库字符串漂移。

[本节为综合归纳，不单独新增章节来源]

## 性能考量

- **行级锁**：`delivery_attempt` 与 `replay_outbox` 使用 `SELECT ... FOR UPDATE`，在事务内串行处理单条消息，避免竞态。开销与重试次数成正比，但避免了分布式锁网络往返。
- **索引**：`idx_outbox_messages_claimable (tenant_id, created_at) WHERE status = 'PENDING'` 使 Worker 扫描待申领消息的时间复杂度接近 O(log n)，不受历史消息数量影响。
- **退避**：`backoff_seconds` 使用位移运算（`1 << exponent`），时间复杂度 O(1)，上限钳制避免溢出。
- **批处理**：WorkerConfig 的 `batch_size`（默认 10）控制单次认领的消息数量，避免单次轮询负担过重。
- **JSON 序列化**：全部枚举使用 `SCREAMING_SNAKE_CASE` 常量，`as_str()` 返回静态引用，序列化开销极低。

[本节提供一般性指导，不涉及特定文件实现细节，故不提供章节来源]

## 故障排查指南

| 现象 | 可能原因 | 处理方式 |
| --- | --- | --- |
| 重放抛出 `OUTBOX_ALREADY_PUBLISHED` | 消息已是 `PUBLISHED`，已被投递 | 不应重放；若业务需要请重新下发命令 |
| 重放抛出 `OUTBOX_EXPIRED` | 消息已进入 `EXPIRED` 状态 | 已过期命令不再被恢复，需下发新命令 |
| 投递抛出 `OUTBOX_DEAD_LETTERED` | 消息处于 `DEAD_LETTER` | 人工重放以获取新预算 |
| 投递抛出 `OUTBOX_INVALID_MAX_ATTEMPTS` | `max_attempts < 1` | 修正配置，交付上限至少为 1 |
| 连接器反复收到相同消息 | 租约未释放或 `next_attempt_at` 未到期 | 检查 `claimed_by` / `claim_expires_at` / `next_attempt_at` 三列 |
| `last_error` 始终为空 | 上一次尝试结果为 `Delivered` | 预期行为：成功时清空失败详情 |

**章节来源**
- [crates/qms-api/src/routes/outbox.rs:77-100](file://crates/qms-api/src/routes/outbox.rs#L77-L100)
- [crates/qms-api/src/routes/outbox.rs:240-260](file://crates/qms-api/src/routes/outbox.rs#L240-L260)

## 结论

Outbox 消息模型通过四层协作实现了稳健的投递保障：数据库层用 `last_error` 与 `dead_lettered_at` 记录失败与死信时刻；内核层用 `DeliveryState`、`DeliveryOutcome`、`DeliveryError` 与 `record_attempt` 实现确定性的状态迁移；API 层用事务与行级锁保证并发安全，并通过 `delivery_error` 把策略错误转为统一的 HTTP 错误响应；前端用 `OutboxSection` 只显示"未完成"的任务，让"已投递即隐身"的原则贯穿全链路。"已投递的命令不会再被尝试，死信消息不会被自动重试"不是口号，而是由三条硬性断言（`AlreadyDelivered` / `DeadLettered` / `Expired`）+ 人工重放审计共同固化的约束。

[本节总结全文，不分析具体源文件，故不提供章节来源]

## 附录：最小示例与状态迁移表

### 完整状态序列示例

假设 `max_attempts = 5`，一条初始状态为 `PENDING`、`attempts = 0` 的消息经历"3 次 Failed 再 1 次 Delivered"的过程：

| 步骤 | 输入 `(current, attempts, outcome)` | 迁移后 `state` | 迁移后 `attempts` |
| --- | --- | --- | --- |
| 1 | `(PENDING, 0, FAILED)` | `PENDING` | 1 |
| 2 | `(PENDING, 1, FAILED)` | `PENDING` | 2 |
| 3 | `(PENDING, 2, FAILED)` | `PENDING` | 3 |
| 4 | `(PENDING, 3, DELIVERED)` | `PUBLISHED` | 4 |

最终消息停留在 `PUBLISHED`，`attempts = 4`。注意第 4 步虽为成功，但 attempt 计数仍被递增（因为"第 4 次投递"是一次真实尝试）。

若要观察到死信路径，可改为 5 次连续 `FAILED`：第 5 次时 `attempts = 5 >= max_attempts = 5`，状态变为 `DEAD_LETTER`。此后再次调用 `record_attempt` 一律返回 `DeadLettered`。

### 状态迁移规则汇总表

| 当前状态 | 尝试结果 | 条件 | 新状态 | 新尝试数 |
| --- | --- | --- | --- | --- |
| `PENDING` | `Delivered` | — | `PUBLISHED` | `attempts + 1` |
| `PENDING` | `Expired` | — | `EXPIRED` | `attempts + 1` |
| `PENDING` | `Failed` | `attempts + 1 >= max_attempts` | `DEAD_LETTER` | `attempts + 1` |
| `PENDING` | `Failed` | `attempts + 1 < max_attempts` | `PENDING` | `attempts + 1` |
| `PUBLISHED` | 任意 | — | 拒绝，`AlreadyDelivered` | 不变 |
| `DEAD_LETTER` | 任意 | — | 拒绝，`DeadLettered` | 不变 |
| `EXPIRED` | 任意 | — | 拒绝，`Expired` | 不变 |
| 任意 | 任意 | `max_attempts < 1` | — | 拒绝，`InvalidMaxAttempts` |

### 类图视图

```mermaid
classDiagram
    class DeliveryState {
        <<enum>>
        +PENDING
        +PUBLISHED
        +DEAD_LETTER
        +EXPIRED
        +as_str() str
        +parse(value) Option~DeliveryState~
    }
    class DeliveryOutcome {
        <<enum>>
        +DELIVERED
        +FAILED
        +EXPIRED
        +as_str() str
        +parse(value) Option~DeliveryOutcome~
    }
    class DeliveryError {
        <<enum>>
        +ALREADY_DELIVERED
        +DEAD_LETTERED
        +EXPIRED
        +INVALID_MAX_ATTEMPTS
    }
    class DeliveryDecision {
        +state: DeliveryState
        +attempts: i32
    }
    class record_attempt {
        <<function>>
        +record_attempt(current, attempts, max_attempts, outcome) Result~DeliveryDecision, DeliveryError~
    }

    record_attempt ..> DeliveryState
    record_attempt ..> DeliveryOutcome
    record_attempt ..> DeliveryError
    record_attempt ..> DeliveryDecision
    DeliveryState --> DeliveryDecision : "state 字段取值"
    DeliveryOutcome --> DeliveryState : "驱动迁移分支"
    DeliveryError --> DeliveryDecision : "作为错误分支返回"
```

**图示来源**
- [crates/qms-kernel/src/outbox.rs:14-117](file://crates/qms-kernel/src/outbox.rs#L14-L117)

### 端到端调用时序（含 dry_run）

```mermaid
sequenceDiagram
    participant Conn as "连接器/Worker"
    participant Route as "delivery_attempt"
    participant Kernel as "record_attempt"
    participant DB as "outbox_messages"

    Conn->>Route: POST /outbox/{id}/delivery-attempt {outcome, detail, dry_run}
    Route->>DB: BEGIN + SELECT ... FOR UPDATE
    Route->>Kernel: record_attempt(state, attempts, 5, outcome)
    Kernel-->>Route: Decision 或 Error
    alt dry_run = true
        Route->>DB: ROLLBACK
        Route-->>Conn: 预览 {status, attempts, dry_run: true}
    else dry_run = false
        Route->>DB: UPDATE status/attempts/timestamps
        Route->>DB: append_audit OUTBOX_DELIVERY_ATTEMPT
        Route->>DB: COMMIT
        Route-->>Conn: 最终记录
    end
```

**图示来源**
- [crates/qms-api/src/routes/outbox.rs:242-320](file://crates/qms-api/src/routes/outbox.rs#L242-L320)
- [crates/qms-kernel/src/outbox.rs:88-117](file://crates/qms-kernel/src/outbox.rs#L88-L117)

[本节包含实际源码映射，故附带图示来源]