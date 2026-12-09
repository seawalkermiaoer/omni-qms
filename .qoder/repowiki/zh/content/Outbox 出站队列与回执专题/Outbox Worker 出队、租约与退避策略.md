# Outbox Worker 出队、租约与退避策略

<cite>
**本文档引用的文件**
- [20261205000007_outbox_worker.sql](file://migrations/20261205000007_outbox_worker.sql)
- [outbox_worker.rs（内核策略）](file://crates/qms-kernel/src/outbox_worker.rs)
- [outbox.rs（投递状态机）](file://crates/qms-kernel/src/outbox.rs)
- [outbox_worker.rs（API 进程实现）](file://crates/qms-api/src/outbox_worker.rs)
- [outbox.rs（出站可见性与重放路由）](file://crates/qms-api/src/routes/outbox.rs)
- [qms-outbox-worker.rs（进程入口）](file://crates/qms-api/src/bin/qms-outbox-worker.rs)
- [outbox_worker.rs（内核测试）](file://crates/qms-kernel/tests/outbox_worker.rs)
- [outbox-worker.spec.ts（端到端用例）](file://apps/web/e2e/outbox-worker.spec.ts)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构中的出站任务位置](#项目结构中的出站任务位置)
3. [数据模型与索引语义](#数据模型与索引语义)
4. [可认领判定与租约边界](#可认领判定与租约边界)
5. [指数退避与下次尝试时间](#指数退避与下次尝试时间)
6. [消息出队流程](#消息出队流程)
7. [目标源系统提取规则](#目标源系统提取规则)
8. [WorkerConfig 与运行环境变量](#workerconfig-与运行环境变量)
9. [崩溃恢复与时序示例](#崩溃恢复与时序示例)
10. [故障排查](#故障排查)
11. [结论](#结论)

## 引言

Outbox Worker 是平台侧的持久化出站执行器。它通过租户隔离的数据库行保护同一命令只被一个 Worker 处理，用租约让崩溃的 Worker 释放任务，再用有界退避避免失败导致的热重试循环。成功写入源系统业务接口后，消息进入已发布状态；超过最大重试次数后才进入死信队列，自动出队逻辑不会再次尝试。

该机制的核心不是“尽力发送”，而是：

- **并发安全**：`claimed_by`、`claimed_at`、`claim_expires_at` 构成锁与租约。
- **失败可见**：`attempts`、`last_error`、`next_attempt_at` 记录每次尝试结果。
- **崩溃自愈**：超期租约被其他 Worker 接管。
- **退避限速**：失败时按指数增长设置 `next_attempt_at`。
- **目标选择**：只有携带 `target_source_system` 的命令才会被自动投递，平台通知不参与竞争。
- **人类干预入口**：重放重置租约和退避，并给出新的尝试预算。

## 项目结构中的出站任务位置

| 职责 | 路径 | 说明 |
|---|---|---|
| 数据库变更 | [20261205000007_outbox_worker.sql](file://migrations/20261205000007_outbox_worker.sql) | 为 `outbox_messages` 增加四列及 claimable 部分唯一条件索引 |
| 内核策略 | [outbox_worker.rs（内核策略）](file://crates/qms-kernel/src/outbox_worker.rs) | 租约截止、可认领判断、指数退避、目标系统提取 |
| 投递状态机 | [outbox.rs（投递状态机）](file://crates/qms-kernel/src/outbox.rs) | `Pending`、`Published`、`DeadLetter`、`Expired` 及 `record_attempt` |
| Worker 主循环 | [outbox_worker.rs（API 进程实现）](file://crates/qms-api/src/outbox_worker.rs) | `claim_next`、`deliver`、`record_outcome`、`run_once`、`run_forever` |
| REST 查询与重放 | [outbox.rs（出站可见性与重放路由）](file://crates/qms-api/src/routes/outbox.rs) | 列出消息、校验重放前提、清空租约与退避字段 |
| 进程启动 | [qms-outbox-worker.rs（进程入口）](file://crates/qms-api/src/bin/qms-outbox-worker.rs) | 读取环境变量、建立连接池、执行单次或常驻轮询 |

```mermaid
graph TB
    DB["outbox_messages<br/>tenant_id / status / attempts<br/>claimed_by / claimed_at<br/>claim_expires_at / next_attempt_at"]
    API["API 进程<br/>列出与重放"]
    WORKER["qms-outbox-worker<br/>租约 + 业务 API + 退避"]
    SOURCE["源系统业务接口"]
    
    API --> DB
    WORKER --> DB
    WORKER --> SOURCE
    SOURCE -- "HTTP 响应" --> WORKER
```

**图示来源**
- [20261205000007_outbox_worker.sql:1-15](file://migrations/20261205000007_outbox_worker.sql#L1-L15)
- [outbox_worker.rs（API 进程实现）:230-360](file://crates/qms-api/src/outbox_worker.rs#L230-L360)
- [outbox_worker.rs（内核策略）:10-58](file://crates/qms-kernel/src/outbox_worker.rs#L10-L58)
- [qms-outbox-worker.rs（进程入口）:1-100](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L1-L100)

**节来源**
- [20261205000007_outbox_worker.sql:1-15](file://migrations/20261205000007_outbox_worker.sql#L1-L15)
- [qms-outbox-worker.rs（进程入口）:1-100](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L1-L100)

## 数据模型与索引语义

### 新增字段的语义

| 字段 | 类型 | 是否可为空 | 语义 |
|---|---|---|---|
| `claimed_by` | `text` | 是 | 持有当前租约的 Worker 标识，用于人类排障 |
| `claimed_at` | `timestamptz` | 是 | 租约取得时间 |
| `claim_expires_at` | `timestamptz` | 是 | 租约截止时间；为空表示没有有效租约 |
| `next_attempt_at` | `timestamptz` | 是 | 下一次尝试可用时间；为空表示可以立即尝试 |

这四列共同构成持久化检查点：即使 Worker 进程崩溃，数据库仍保留谁在哪个时间点取得了哪条消息，以及失败后的最早重试时间。

### 租约如何防止双写

单条消息只能同时被一个 Worker 处理。判定的关键条件是：

- `status = 'PENDING'`
- `claim_expires_at IS NULL OR claim_expires_at <= now()`
- `next_attempt_at IS NULL OR next_attempt_at <= now()`

`FOR UPDATE SKIP LOCKED` 保证数据库层面不会把同一条待领消息同时交给多个 Worker。拿到数据后，应用层再用 `UPDATE ... SET claimed_by / claimed_at / claim_expires_at` 落锁；若更新受影响行为为 0，则该轮次不返回这条消息。

### next_attempt_at 如何阻止热重试

如果某次发送失败、网络错误或服务不可达，`next_attempt_at` 会被写入未来时间。下一条轮询会把它视作尚未到期的任务，从而避免每条轮询都立刻重新投递。

### 索引的作用

```sql
CREATE INDEX idx_outbox_messages_claimable
ON outbox_messages (tenant_id, created_at)
WHERE status = 'PENDING';
```

该索引是一个**局部索引**，只包含状态为 `PENDING` 的行。其作用包括：

1. **快速定位可认领窗口**：Worker 使用 `(tenant_id, created_at)` 顺序查找最早创建的消息，索引可以覆盖排序。
2. **缩小扫描范围**：`status = 'PENDING'` 的过滤条件由部分索引表达，不会维护已发布、已过期、已死信行的索引项。
3. **避免全表扫描**：租户级别的批量出队主要依赖 `tenant_id` 前导键；配合 SQL 中显式的 `tenant_id = $1 AND status = 'PENDING'` 条件，可显著降低锁竞争和数据搬运成本。
4. **不影响已投递消息的性能**：`PUBLISHED`、`DEAD_LETTER`、`EXPIRED` 行完全不在索引内，对高吞吐归档场景更友好。

需要注意的是，SQL 中还额外使用了 `claim_expires_at` 和 `next_attempt_at` 上的可选谓词。这两个条件通常依赖内存比较，真正决定能否找到候选行的仍然是 `tenant_id`、`created_at` 和 `status`。

**节来源**
- [20261205000007_outbox_worker.sql:1-15](file://migrations/20261205000007_outbox_worker.sql#L1-L15)
- [outbox_worker.rs（API 进程实现）:230-275](file://crates/qms-api/src/outbox_worker.rs#L230-L275)
- [outbox.rs（投递状态机）:20-47](file://crates/qms-kernel/src/outbox.rs#L20-L47)

## 可认领判定与租约边界

### is_claimable 的三个条件

`is_claimable` 要求以下三个条件**同时成立**：

| 序号 | 条件 | 含义 |
|---|---|---|
| 1 | `state == Pending` | 已发布的命令不再重试，已死信的由人工接管，已过期的永不投递 |
| 2 | 租约已过期或未持有 | `claim_expires_at IS NULL OR claim_expires_at <= now()` |
| 3 | 退避间隔已过 | `next_attempt_at IS NULL OR next_attempt_at <= now()` |

第二个条件解释崩溃恢复：只要 `claim_expires_at` 早于当前时间，另一 Worker 就可以接管这条消息。第三个条件解释退避：即使租约空闲，也必须等待至少 `backoff_seconds(attempts)` 秒。

### lease_deadline 与 DEFAULT_LEASE_SECONDS

| 概念 | 取值 | 说明 |
|---|---|---|
| `DEFAULT_LEASE_SECONDS` | `60` | 默认租约长度 60 秒 |
| `lease_deadline(now, lease_seconds)` | `now + lease_seconds.max(1)` | 租约截止时间一定在未来 |
| 下限钳制 | `lease_seconds >= 1` | 当配置为 0 或负数时，租约不会被立即视为过期 |
| 失效语义 | `claim_expires_at <= now()` | 过期即可被下一个 Worker 抢占 |

下限钳制非常重要：如果租约计算允许过去时间，那么任何 Worker 都会认为它是有效的且永远不过期，消息就会永久挂起。`max(1)` 保证失败配置不会产生“永驻锁”。

### 单元测试验证的关键分支

- 无租约的 `Pending` 消息可以被认领。
- 未来租约禁止第二份 Worker 认领。
- 历史租约可被接管。
- 已发布、已死信消息不可认领。
- 未到期退避时间阻塞认领；到达到期时刻后可认领。
- 任意 `lease_seconds` 都产生未来截止时间。

**节来源**
- [outbox_worker.rs（内核策略）:10-58](file://crates/qms-kernel/src/outbox_worker.rs#L10-L58)
- [outbox_worker.rs（内核测试）:30-101](file://crates/qms-kernel/tests/outbox_worker.rs#L30-L101)
- [outbox.rs（投递状态机）:20-47](file://crates/qms-kernel/src/outbox.rs#L20-L47)

## 指数退避与下次尝试时间

### backoff_seconds 的计算

`backoff_seconds` 的公式为：

1. 将尝试次数钳制到 `[0, 16]`。
2. 计算 `2^clamp(0, 16)`。
3. 再将结果与 `MAX_BACKOFF_SECONDS = 300` 取较小值。

因此：

| 尝试次数 | 指数 | 理论秒数 | 实际秒数 |
|---|---|---|---|
| 0 | `2^0` | 1 | 1 |
| 1 | `2^1` | 2 | 2 |
| 2 | `2^2` | 4 | 4 |
| 3 | `2^3` | 8 | 8 |
| 4 | `2^4` | 16 | 16 |
| 5 | `2^5` | 32 | 32 |
| 6 | `2^6` | 64 | 64 |
| 7 | `2^7` | 128 | 128 |
| 8 | `2^8` | 256 | 256 |
| 9 | `2^9` | 512 | 300（上限） |
| ≥9 | 不超过 `2^16` | ≤65536 | 300 |

#### 为什么钳制到 16

`2^16` 已经远大于 `MAX_BACKOFF_SECONDS`。钳制上界可以避免整型位移溢出，也让调用点无需再判断超大幂次。钳制下界保证 `attempts < 0` 时仍然获得合理最小延迟。

### next_attempt_at 的回填时机

`next_attempt_at` 只在以下情况回填：

- 投递结果为 `Failed` 或 `Expired`；
- 并且 `record_attempt` 返回的新状态仍是 `Pending`。

一旦消息转为 `Published`、`DeadLetter` 或 `Expired`，`due_at` 就是 `NULL`。重放路径同样会把 `next_attempt_at` 设为 `NULL`，以便人类触发后立即具备重试资格。

### record_attempt 的状态转移

| 当前状态 | 结果 | 新状态 | 原因 |
|---|---|---|---|
| `Published` | 任意 | 报错 `AlreadyDelivered` | 已发布的命令不允许再次提交 |
| `DeadLetter` | 任意 | 报错 `DeadLettered` | 自动重试预算已耗尽 |
| `Expired` | 任意 | 报错 `Expired` | 命令决策已经失效 |
| `Pending` | `Delivered` | `Published` | 投递成功 |
| `Pending` | `Expired` | `Expired` | 命令超出自身截止时间 |
| `Pending` | `Failed` 且 `attempts >= max_attempts` | `DeadLetter` | 达到 `DEFAULT_MAX_ATTEMPTS` |
| `Pending` | `Failed` 且 `attempts < max_attempts` | `Pending` | 继续安排下次尝试 |

其中 `DEFAULT_MAX_ATTEMPTS` 默认值为 `5`。

```mermaid
flowchart TD
    Start(["开始一次投递"]) --> CheckState{"当前状态是否为 Pending"}
    CheckState -->|"否"| PolicyError["返回策略错误<br/>已发布 / 已死信 / 已过期"]
    CheckState -->|"是"| Outcome{"投递结果"}
    Outcome -->|"Delivered"| Published["状态改为 Published<br/>记录 published_at"]
    Outcome -->|"Expired"| Expired["状态改为 Expired<br/>记录 expired_at"]
    Outcome -->|"Failed 已达最大次数"| DeadLetter["状态改为 DeadLetter<br/>记录 dead_lettered_at"]
    Outcome -->|"Failed 未达最大次数"| PendingRetry["保持 Pending<br/>回填 next_attempt_at"]
    Published --> End(["结束"])
    Expired --> End
    DeadLetter --> End
    PendingRetry --> End
```

**图示来源**
- [outbox.rs（投递状态机）:60-117](file://crates/qms-kernel/src/outbox.rs#L60-L117)
- [outbox_worker.rs（API 进程实现）:360-435](file://crates/qms-api/src/outbox_worker.rs#L360-L435)

**节来源**
- [outbox_worker.rs（内核策略）:35-58](file://crates/qms-kernel/src/outbox_worker.rs#L35-L58)
- [outbox.rs（投递状态机）:5-19](file://crates/qms-kernel/src/outbox.rs#L5-L19)
- [outbox.rs（投递状态机）:60-117](file://crates/qms-kernel/src/outbox.rs#L60-L117)
- [outbox_worker.rs（内核测试）:77-88](file://crates/qms-kernel/tests/outbox_worker.rs#L77-L88)

## 消息出队流程

### 核心阶段

```mermaid
sequenceDiagram
    participant Scheduler as "轮询循环"
    participant DB as "outbox_messages"
    participant Worker as "claim_next"
    participant Network as "源系统业务接口"
    participant Recorder as "record_outcome"
    
    Scheduler->>DB: "查询 tenant_id + PENDING + 租约与退避满足 + SKIP LOCKED"
    DB-->>Scheduler: "候选消息"
    Scheduler->>Worker: "is_claimable 二次判定"
    Worker->>DB: "UPDATE claimed_by / claimed_at / claim_expires_at"
    Worker-->>Scheduler: "ClaimedMessage"
    Scheduler->>Network: "POST CloudEvent"
    alt "2xx 响应"
        Network-->>Scheduler: "Success"
        Scheduler->>Recorder: "Delivered → Published"
    else "非 2xx / 网络错误 / 超时"
        Network-->>Scheduler: "Failure or Error"
        Scheduler->>Recorder: "Failed / Expired → Pending / DeadLetter / Expiry"
    end
```

**图示来源**
- [outbox_worker.rs（API 进程实现）:230-435](file://crates/qms-api/src/outbox_worker.rs#L230-L435)

### claim_next 的处理细节

1. 先取 Worker 已配置的源系统集合。若为空，直接返回无任务。
2. 以租户上下文执行事务。
3. 查询 `tenant_id` 匹配的 `PENDING` 消息，并按 `created_at ASC` 优先出队。
4. SQL 层预先过滤：
   - 租约缺失或已过期；
   - `next_attempt_at` 缺失或已到期；
   - `cloudevent.data.target_source_system` 属于已配置系统。
5. 使用 `FOR UPDATE SKIP LOCKED LIMIT batch_size` 获取一批未锁定行。
6. 应用层再次调用 `is_claimable`，防御时间窗口中的竞态。
7. 调用 `command_target`，缺少目标系统的消息被跳过。
8. 检查 Worker 是否有该目标系统的 `Endpoint`，否则跳过。
9. 更新 `claimed_by`、`claimed_at`、`claim_expires_at`，然后提交事务。
10. 返回第一条成功认领的消息，由调用方循环处理。

注意 `batch_size` 控制一轮最多认领多少条，但返回值是单条消息。外层 `run_once` 循环直至认领数量达到上限。

### deliver 的拒绝点

`deliver` 在进入 HTTP 之前会拒绝以下情形：

| 拒绝原因 | 结果 |
|---|---|
| 命令的 `deadline_at` 已过 | `DeliveryOutcome::Expired` |
| Worker 未配置对应目标系统 | `DeliveryOutcome::Failed` |
| HTTP 非 2xx | `DeliveryOutcome::Failed` |
| 连接、写入、读取或超时异常 | `DeliveryOutcome::Failed` |

这意味着：**服务端错误不会变成成功**。这一点保障了退避机制能被正常激活。

**节来源**
- [outbox_worker.rs（API 进程实现）:230-330](file://crates/qms-api/src/outbox_worker.rs#L230-L330)
- [outbox_worker.rs（API 进程实现）:330-360](file://crates/qms-api/src/outbox_worker.rs#L330-L360)
- [outbox_worker.rs（API 进程实现）:435-450](file://crates/qms-api/src/outbox_worker.rs#L435-L450)

## 目标源系统提取规则

`command_target` 从 CloudEvent JSON 中提取目标系统名称：

```mermaid
flowchart LR
    Event["CloudEvent"] --> Data["data 对象"]
    Data --> Target["target_source_system"]
    Target --> System["目标源系统名称"]
    Notification["平台通知<br/>不含 data.target_source_system"] --> None["command_target 返回 None"]
    Empty["空或非对象"] --> None
```

**图示来源**
- [outbox_worker.rs（内核策略）:44-58](file://crates/qms-kernel/src/outbox_worker.rs#L44-L58)
- [outbox_worker.rs（API 进程实现）:270-280](file://crates/qms-api/src/outbox_worker.rs#L270-L280)
- [outbox_worker.rs（内核测试）:90-101](file://crates/qms-kernel/tests/outbox_worker.rs#L90-L101)

### 三种典型输入

| CloudEvent 形状 | `command_target` 返回值 | 是否可能被 Worker 认领 |
|---|---|---|
| 包含 `data.target_source_system` 的指令事件 | 源系统名称 | 若 Worker 配置了对应 Endpoint 则可能认领 |
| 平台通知 | `None` | 不会进入投递流程 |
| 缺少 `data` 或 `target_source_system` | `None` | 会被跳过 |

这一设计使平台内部通知不需要 Worker 投递，同时也不影响真正的跨源控制指令。

### SQL 层的系统过滤

SQL 中使用：

```sql
AND cloudevent->'data'->>'target_source_system' = ANY($2)
```

即仅对 Worker 已声明的系统发起认领。即使 `command_target` 能解析出系统名，Worker 没有配置对应的 Endpoint，也会被跳过。

**节来源**
- [outbox_worker.rs（内核策略）:44-58](file://crates/qms-kernel/src/outbox_worker.rs#L44-L58)
- [outbox_worker.rs（API 进程实现）:230-280](file://crates/qms-api/src/outbox_worker.rs#L230-L280)
- [outbox_worker.rs（内核测试）:90-101](file://crates/qms-kernel/tests/outbox_worker.rs#L90-L101)

## WorkerConfig 与运行环境变量

### WorkerConfig 字段

| 字段 | 类型 | 默认值 | 用途 |
|---|---|---|---|
| `tenant_id` | `Uuid` | 必填 | Worker 服务单一租户，其余依赖行级安全 |
| `worker_id` | `String` | `qms-outbox-worker` | 写入 `claimed_by`，方便定位持有者 |
| `endpoints` | `BTreeMap<String, Endpoint>` | 必填 | 源系统名称到 HTTP Endpoint 的映射 |
| `lease_seconds` | `i64` | `DEFAULT_LEASE_SECONDS = 60` | 租约保护时长 |
| `request_timeout` | `Duration` | 10 秒 | 一次完整请求的超时，包括连接、写入和响应读取 |
| `batch_size` | `i64` | 10 | 一轮最多认领的消息数 |

`Endpoint` 保存基础地址、路径和可选 Bearer token。它要求协议为明文 `http`，因为 TLS 应由前置代理承担；任何非 `http` 方案都会被拒绝。内核侧还会拒绝试图直写源数据库的 URL。

### from_env 的读取规则

| 环境变量 | 是否必填 | 转换与校验 |
|---|---|---|
| `QMS_OUTBOX_TENANT_ID` | 是 | 去掉空白后按 UUID 解析 |
| `QMS_OUTBOX_ENDPOINTS` | 是 | 用 `;` 切分，每段按 `=` 拆成 `SYSTEM=url` |
| `QMS_OUTBOX_WORKER_ID` | 否 | 为空时使用 `qms-outbox-worker` |
| `QMS_OUTBOX_LEASE_SECONDS` | 否 | 覆写 `lease_seconds` |
| `QMS_OUTBOX_TIMEOUT_MS` | 否 | 转为毫秒；小于等于 0 时会强制为 1 |
| `QMS_OUTBOX_BATCH_SIZE` | 否 | 转换为 `i64`，并钳制为至少 1 |

`from_env` 的错误形式是 `WorkerError::Config`。进程入口会在配置解析失败时输出信息并返回退出码 2，而不是用未知配置运行 Worker。

### 进程入口的关键行为

```mermaid
flowchart TD
    Start(["qms-outbox-worker 启动"]) --> LoadConfig["WorkerConfig::from_env"]
    LoadConfig --> ConfigOK{"配置正确?"}
    ConfigOK -->|"否"| Exit2["打印错误<br/>退出码 2"]
    ConfigOK -->|"是"| ReadDB["读取 QMS_DATABASE_URL"]
    ReadDB --> Connect["PgPool 最大连接数 4"]
    Connect --> Once{"QMS_OUTBOX_ONCE=1 ?"}
    Once -->|"是"| RunOnce["run_once"]
    Once -->|"否"| Forever["run_forever + poll_interval"]
    RunOnce --> Report["输出 claimed / delivered / failed / dead-lettered"]
    Forever --> Signal{"收到中断或完成?"}
    Signal -->|"信号"| Stop["关闭连接池"]
    Report --> Stop
```

**图示来源**
- [qms-outbox-worker.rs（进程入口）:1-100](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L1-L100)
- [outbox_worker.rs（API 进程实现）:200-225](file://crates/qms-api/src/outbox_worker.rs#L200-L225)

`QMS_OUTBOX_POLL_MS` 默认为 1000 毫秒，且会被钳制为至少 50 毫秒。只有当本轮没有认领到任务时才休眠；认领任务之间不主动休眠，避免失败后长时间不重试。

**节来源**
- [outbox_worker.rs（API 进程实现）:140-200](file://crates/qms-api/src/outbox_worker.rs#L140-L200)
- [outbox_worker.rs（API 进程实现）:200-225](file://crates/qms-api/src/outbox_worker.rs#L200-L225)
- [qms-outbox-worker.rs（进程入口）:1-100](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L1-L100)

## 崩溃恢复与时序示例

### 为何崩溃不会卡住命令

如果持有租约的 Worker 在发送过程中被杀死：

1. 事务已完成，`claimed_by`、`claimed_at`、`claim_expires_at` 已持久化。
2. 由于进程不存在，它无法继续延长租约。
3. `claim_expires_at <= now()` 最终变为真。
4. 下一个 Worker 查到的 `PENDING` 行仍可匹配索引。
5. `is_claimable` 认为租约已过期，于是接管。
6. 重复 `record_outcome`，直到成功、超期或达到死信上限。

因此，消息永远不会因 Worker 崩溃而永久挂起。唯一的例外是：租约配置为 0 或负数并被错误放行。代码用 `lease_seconds.max(1)` 保证了租约截止时间一定在未来。

### 退避不会形成热重试

如果发送频繁失败：

1. 第一次失败：`attempts` 变为 1，`next_attempt_at = now + 1 秒`。
2. 第二次失败：`attempts` 变为 2，`next_attempt_at = now + 2 秒`。
3. 后续失败持续翻倍，直到达到 300 秒上限。
4. 直到 `next_attempt_at <= now()`，该消息才可被 `is_claimable` 接受。
5. 第 5 次失败进入 `DeadLetter`，不再有自动重试。

### 时序示例：租约接管

| 时间点 | 动作 | 数据库中状态 |
|---|---|---|
| T+0s | Worker A 取得消息，写入 `claimed_by=A`，`claim_expires_at = T+60s` | `PENDING` + 租约 |
| T+30s | Worker A 正在发送，进程崩溃 | 租约仍然有效，但不活跃 |
| T+60s | Worker B 轮询 | `claim_expires_at <= now()` 成立 |
| T+60s | Worker B 认领并发送 | 不会出现两个 Worker 同时投递 |
| T+60s+N | 发送失败 | `attempts` 递增，`next_attempt_at` 推到未来 |

### 时序示例：退避与死信

| 尝试次数 | 回退秒数 | 下一轮最早尝试 |
|---|---|---|
| 1 | 1 | +1 秒 |
| 2 | 2 | +2 秒 |
| 3 | 4 | +4 秒 |
| 4 | 8 | +8 秒 |
| 5 | 16 | +16 秒 |
| 失败 5 次 | 达到 `DEFAULT_MAX_ATTEMPTS` | 转死信，不再自动重试 |

### 重放的修复语义

REST 重放 `/api/v1/outbox/{id}/replay` 会：

- 拒绝已发布、已过期消息；
- 死信重放把 `attempts` 归零，赋予新的预算；
- 普通重试把 `attempts + 1`；
- 清空 `claimed_by`、`claimed_at`、`claim_expires_at`、`next_attempt_at`；
- 写审计日志。

这相当于人工确认问题后重启投递预算，而不是盲目无限重试。

```mermaid
stateDiagram-v2
    [*] --> Pending
    Pending --> Published : "2xx 投递成功"
    Pending --> Expired : "命令已超过 deadline_at"
    Pending --> Pending : "Failed 且未达最大次数"
    Pending --> DeadLetter : "Failed 且达到 DEFAULT_MAX_ATTEMPTS"
    Published --> [*]
    Expired --> [*]
    DeadLetter --> Pending : "人类操作 OUTBOX_REPLAYED"
```

**图示来源**
- [outbox.rs（投递状态机）:20-117](file://crates/qms-kernel/src/outbox.rs#L20-L117)
- [outbox.rs（出站可见性与重放路由）:165-200](file://crates/qms-api/src/routes/outbox.rs#L165-L200)

**节来源**
- [outbox_worker.rs（内核策略）:28-58](file://crates/qms-kernel/src/outbox_worker.rs#L28-L58)
- [outbox.rs（投递状态机）:5-19](file://crates/qms-kernel/src/outbox.rs#L5-L19)
- [outbox.rs（投递状态机）:60-117](file://crates/qms-kernel/src/outbox.rs#L60-L117)
- [outbox.rs（出站可见性与重放路由）:1-55](file://crates/qms-api/src/routes/outbox.rs#L1-L55)
- [outbox.rs（出站可见性与重放路由）:165-200](file://crates/qms-api/src/routes/outbox.rs#L165-L200)

## 故障排查

| 现象 | 可能原因 | 建议检查 |
|---|---|---|
| Worker 启动后立即退出并返回错误码 2 | `QMS_OUTBOX_TENANT_ID` 不是合法 UUID，或缺少 `QMS_OUTBOX_ENDPOINTS` | 确认 `from_env` 返回的是 `WorkerError::Config` |
| `from_env` 报无 Endpoint | `QMS_OUTBOX_ENDPOINTS` 为空或格式不是 `SYSTEM=url` | 确认各条目形如 `WMS=http://host:port/api/v1/commands` |
| Worker 一直认领不到消息 | `status` 不是 `PENDING`；租约未过期；`next_attempt_at` 未到；无目标系统；无对应 Endpoint | 检查 `idx_outbox_messages_claimable` 对应的四列 |
| 同一命令始终不被投递 | `command_target` 返回了 `None` | 检查 CloudEvent 的 `data.target_source_system` |
| 频繁重试但未加重退避 | `attempts` 被外部重置或 `next_attempt_at` 被置空 | 检查是否存在重复 `OUTBOX_REPLAYED` 或数据库修正 |
| 发送成功后状态仍未变化 | Worker 卡在 `deliver` 或 `record_outcome` 之前 | 观察 `last_error`、`attempts`、`claimed_by` |
| Worker 崩溃后长期不恢复 | `QMS_OUTBOX_LEASE_SECONDS` 配置过小或为 0 | 当前实现已通过 `max(1)` 保护，但仍需确保配置为正数 |
| 目标系统收不到请求 | 未配置该系统的 Endpoint，或协议为 `https` | Worker 只允许 `http`；系统名称必须出现在 `ENDPOINTS` |
| 重试过于频繁 | 轮询间隔太短 | 调整 `QMS_OUTBOX_POLL_MS`，注意它只在不产出任务时生效 |

### 诊断要点

1. 查看 `claimed_by`：若不为空，当前有 Worker 持有租约。
2. 查看 `claim_expires_at`：若为空且 `status = PENDING`，说明租约已被清理。
3. 查看 `next_attempt_at`：若为未来时间，当前不应尝试；已到时间才可继续。
4. 查看 `attempts`：结合 `DEFAULT_MAX_ATTEMPTS = 5` 判断是否已进死信。
5. 查看 `published_at`、`dead_lettered_at`、`expired_at`：判断投递生命周期。
6. 查看审计事件 `OUTBOX_DELIVERY_ATTEMPT`：包含 worker id、目标系统、结果和详情。

**节来源**
- [outbox_worker.rs（API 进程实现）:140-225](file://crates/qms-api/src/outbox_worker.rs#L140-L225)
- [outbox_worker.rs（API 进程实现）:360-435](file://crates/qms-api/src/outbox_worker.rs#L360-L435)
- [outbox.rs（出站可见性与重放路由）:20-55](file://crates/qms-api/src/routes/outbox.rs#L20-L55)
- [outbox.rs（出站可见性与重放路由）:165-200](file://crates/qms-api/src/routes/outbox.rs#L165-L200)
- [qms-outbox-worker.rs（进程入口）:1-100](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L1-L100)

## 结论

Outbox Worker 的出队、租约与退避策略由迁移脚本、内核策略函数和 API 进程三部分共同落实：

- **`outbox_messages` 的四列**把“谁在处理”和“何时能再试”变成可持久化的检查点。
- **`idx_outbox_messages_claimable`** 只服务于 `PENDING` 消息，并以租户和创建时间作为有序出队的基础。
- **`is_claimable(state, claim_expires_at, next_attempt_at, now)`** 把状态、租约、退避三件事统一成一个布尔判定。
- **`lease_deadline` + `DEFAULT_LEASE_SECONDS = 60`** 提供安全的过期门限，并用 `max(1)` 防止坏配置制造永驻锁。
- **`backoff_seconds(attempts)`** 使用 `2^clamp(0, 16)` 并裁剪到 300 秒，既抑制瞬时失败又避免无限上涨。
- **`next_attempt_at`** 只在失败且仍需重试时回填，从而避免热点重试。
- **`command_target`** 使平台通知天然排除在自动投递之外，只有真正的跨源指令才参与竞争。
- **`WorkerConfig` 与环境变量** 提供了租户、端点、标识、租约、超时和批量的明确入口。

这套设计的核心收益是：**崩溃可自愈、失败可见、重试有界、平台通知不污染投递通道，且人类可以通过重放安全地接管死信。** 对于不熟悉底层实现的运维人员而言，`claimed_by`、`claim_expires_at`、`next_attempt_at`、`attempts` 和 `OUTBOX_DELIVERY_ATTEMPT` 审计事件已经足够判断消息处于哪一阶段，以及下一步应该关注租约还是重试预算。

[无节来源；本节为总结性内容]