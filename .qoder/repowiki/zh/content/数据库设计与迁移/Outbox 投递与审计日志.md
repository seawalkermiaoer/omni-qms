# Outbox 投递与审计日志

<cite>
**本文档引用的文件**   
- [outbox_messages 定义（平台核心迁移）](file://migrations/20261205000001_platform_core.sql)
- [outbox_delivery 扩展示例](file://migrations/20261205000004_outbox_delivery.sql)
- [outbox_worker 扩展示例](file://migrations/20261205000007_outbox_worker.sql)
- [Outbox 投递策略内核](file://crates/qms-kernel/src/outbox.rs)
- [Outbox Worker 调度策略内核](file://crates/qms-kernel/src/outbox_worker.rs)
- [持久化 Outbox Worker API](file://crates/qms-api/src/outbox_worker.rs)
- [Outbox 管理与投递结果路由](file://crates/qms-api/src/routes/outbox.rs)
- [确定性 canonical JSON 与 SM3 哈希](file://crates/qms-kernel/src/canonical.rs)
- [租户审计链模型](file://crates/qms-kernel/src/audit.rs)
- [审计数据访问](file://crates/qms-api/src/db.rs)
- [命令截止时间控制](file://crates/qms-kernel/src/command.rs)
- [有限重试端到端用例](file://apps/web/e2e/outbox-delivery.spec.ts)
- [Worker 出队端到端用例](file://apps/web/e2e/outbox-worker.spec.ts)
</cite>

## 目录
1. [文档目标与范围](#文档目标与范围)
2. [总体数据模型概览](#总体数据模型概览)
3. [Outbox 投递消息表](#outbox-投递消息表)
4. [Outbox 投递状态、失败与死信字段](#outbox-投递状态失败与死信字段)
5. [Outbox Worker 轮询、租约与出队语义](#outbox-worker-轮询租约与出队语义)
6. [审计日志的 append-only 设计](#审计日志的-appendonly-设计)
7. [SM3 哈希链与审计记录计算](#sm3-哈希链与审计记录计算)
8. [模块与数据访问关系](#模块与数据访问关系)
9. [重试、死信与回执回调更新流程](#重试死信与回执回调更新流程)
10. [性能与规模考量](#性能与规模考量)
11. [常见问题排查](#常见问题排查)
12. [结论](#结论)

## 文档目标与范围
本模型文档围绕 Outbox 出站队列和审计日志展开，目标是帮助开发者、运维人员以及非技术人员理解消息从产生、投递、退避、死信到人工重放的数据路径。它同时说明审计日志如何通过 SM3 哈希形成可验证但需外部锚定的完整链条。

需要特别说明：`outbox_messages` 是 Outbox 的核心持久化载体；`outbox_worker` 并非独立业务表，而是对 `outbox_messages` 上的运行时元信息扩展。审计日志实际写入 `audit_records`，并通过序列号和 `prev_hash`/`record_hash` 构成哈希链。

## 总体数据模型概览
Outbox 与审计两条主线共享租户隔离机制：它们都带有 `tenant_id`，并启用行级安全。Outbox 负责“谁的消息、是否已投递、重试了多少次、当前由哪个 worker 持有”，审计负责“谁在什么时间做了什么事、操作载荷是什么、链路是否被篡改”。

```mermaid
graph TB
    subgraph "Outbox 投递域"
        OMB["outbox_messages<br/>message_id / topic / payload / next_retry_at"]
        DELIVERY["投递策略<br/>record_attempt()"]
        WORKER["worker 调度逻辑<br/>claim_next() / deliver()"]
        API_OUTBOX["Outbox REST<br/>list / replay / delivery-attempt"]
    end

    subgraph "审计与哈希链"
        AR["audit_records<br/>subject / action / payload hash"]
        CANON["canonical.rs<br/>SM3 digest"]
        VERIFY["verify_chain()<br/>sequence + prev_hash"]
    end

    KERNEL_OUTBOX["qms-kernel/outbox.rs"]
    KERNEL_WORKER["qms-kernel/outbox_worker.rs"]
    DB_ACCESS["qms-api/db.rs<br/>append_audit"]

    OMB --> DELIVERY
    OMB --> WORKER
    API_OUTBOX --> OMB
    API_OUTBOX --> KERNEL_OUTBOX
    WORKER --> KERNEL_WORKER
    WORKER --> DB_ACCESS
    AR --> CANON
    AR --> VERIFY
```

**图表来源** 
- [outbox_messages 定义（平台核心迁移）:355-363](file://migrations/20261205000001_platform_core.sql#L355-L363)
- [outbox_delivery 扩展示例:1-6](file://migrations/20261205000004_outbox_delivery.sql#L1-L6)
- [outbox_worker 扩展示例:1-15](file://migrations/20261205000007_outbox_worker.sql#L1-L15)
- [Outbox 投递策略内核:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)
- [Outbox Worker 调度策略内核:1-58](file://crates/qms-kernel/src/outbox_worker.rs#L1-L58)
- [确定性 canonical JSON 与 SM3 哈希:1-142](file://crates/qms-kernel/src/canonical.rs#L1-L142)
- [租户审计链模型:1-182](file://crates/qms-kernel/src/audit.rs#L1-L182)

## Outbox 投递消息表
`outbox_messages` 是一个 per-tenant 的行级安全表。其原始结构已经支持基础投递生命周期，后续两个迁移分别增加失败持久化和 worker 租约字段。

| 领域 | 字段或概念 | 作用 |
|---|---|---|
| 标识 | `id` | 出站消息主键，等价于 message_id。 |
| 租户 | `tenant_id` | 租户隔离键，同时受 RLS 保护。 |
| 主题与载荷 | `cloudevent` | 以 JSONB 承载 CloudEvent，既表达事件主题，也承载业务载荷。 |
| 生命周期 | `status` | 初始值为 `PENDING`。 |
| 计数 | `attempts` | 已尝试投递次数，初始为 `0`。 |
| 创建时间 | `created_at` | 生产时间，用于优先出队和可见性排序。 |
| 成功时间 | `published_at` | 成功投递后的时间戳。 |
| 失败原因 | `last_error` | 由 `outbox_delivery` 迁移追加。 |
| 死信时间 | `dead_lettered_at` | 由 `outbox_delivery` 迁移追加。 |
| 过期时间 | `expired_at` | 在投递结果回写时被写入，不在原始建表中。 |
| Worker 锁 | `claimed_by`、`claimed_at`、`claim_expires_at` | 由 `outbox_worker` 迁移追加。 |
| 下次尝试 | `next_attempt_at` | 由 `outbox_worker` 迁移追加。 |
| 索引 | `idx_outbox_messages_claimable` | 仅对 `PENDING` 的 `(tenant_id, created_at)` 建立部分索引。 |

`cloudevent` 是 topic、payload、目标系统和截止时间的统一载体，因此不必维护独立的 `topic` 列。API 层将 `cloudevent` 原样返回给查看界面，同时将 `max_attempts` 补充为常量 `DEFAULT_MAX_ATTEMPTS = 5`。

**章节来源** 
- [outbox_messages 定义（平台核心迁移）:355-363](file://migrations/20261205000001_platform_core.sql#L355-L363)
- [outbox_delivery 扩展示例:1-6](file://migrations/20261205000004_outbox_delivery.sql#L1-L6)
- [outbox_worker 扩展示例:1-15](file://migrations/20261205000007_outbox_worker.sql#L1-L15)
- [Outbox 管理路由:39-69](file://crates/qms-api/src/routes/outbox.rs#L39-L69)

## Outbox 投递状态、失败与死信字段
`status` 的值由内核枚举决定，字符串形式为 `PENDING`、`PUBLISHED`、`DEAD_LETTER`、`EXPIRED`。每个值的变更都由 `record_attempt()` 决策，而不是直接执行无策略的状态更新。

| 状态 | 含义 | 自动重试语义 |
|---|---|---|
| `PENDING` | 尚未成功投递，可能正在等待或可以再次尝试。 | 可以被 worker 拉取，也可以被连接器回调推进。 |
| `PUBLISHED` | 已成功投递。 | 不再允许重复投递或重放。 |
| `DEAD_LETTER` | 已达最大尝试次数且最近结果为失败。 | 不会自动重试。 |
| `EXPIRED` | 超出指令截止时间后被标记。 | 不会自动投递，人工操作会拒绝重放。 |

与之配合的字段语义如下：

| 字段 | 更新时机 | 排错用途 |
|---|---|---|
| `attempts` | 每次投递尝试后递增。 | 观察重试进度和死信边界。 |
| `last_error` | `FAILED` 或 `EXPIRED` 时回写；其他情况置空。 | 查看最近一次失败原因。 |
| `dead_lettered_at` | 进入 `DEAD_LETTER` 时回填。 | 判断死信距今时长。 |
| `expired_at` | 进入 `EXPIRED` 时回填。 | 判断是否因超时不可投递。 |
| `published_at` | 进入 `PUBLISHED` 且为空时回填。 | 确认首次成功投递时刻。 |

`DEFAULT_MAX_ATTEMPTS` 固定为 `5`，这是硬编码的交付上限；死信后再投递会立即返回 `DELIVERED`、`FAILED`、`DEAD_LETTER`、`INVALID_MAX_ATTEMPTS`、`ALREADY_PUBLISHED` 等明确错误语义。

```mermaid
flowchart TD
    Start(["开始记录投递结果"]) --> Validate["校验 max_attempts ≥ 1"]
    Validate --> StateCheck{"当前状态"}
    StateCheck -->|"PUBLISHED"| Already["返回 ALREADY_PUBLISHED"]
    StateCheck -->|"DEAD_LETTER"| DeadLocked["返回 DEAD_LETTERED"]
    StateCheck -->|"EXPIRED"| ExpiredErr["返回 EXPIRED"]
    StateCheck -->|"PENDING"| Increment["attempts + 1"]
    Increment --> Outcome{"投递结果"}
    Outcome -->|"DELIVERED"| Published["state = PUBLISHED"]
    Outcome -->|"EXPIRED"| MarkExpired["state = EXPIRED"]
    Outcome -->|"FAILED 已达上限"| DeadLetter["state = DEAD_LETTER"]
    Outcome -->|"FAILED 未达上限"| PendingAgain["state = PENDING"]
    Published --> End(["返回 DeliveryDecision"])
    MarkExpired --> End
    DeadLetter --> End
    PendingAgain --> End
    Already --> End
    DeadLocked --> End
    ExpiredErr --> End
```

**图表来源** 
- [Outbox 投递策略内核:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)
- [Outbox 管理路由:214-330](file://crates/qms-api/src/routes/outbox.rs#L214-L330)

**章节来源** 
- [Outbox 投递策略内核:12-117](file://crates/qms-kernel/src/outbox.rs#L12-L117)
- [Outbox 管理路由:214-330](file://crates/qms-api/src/routes/outbox.rs#L214-L330)

## Outbox Worker 轮询、租约与出队语义
虽然命名上提到 `outbox_worker`，但真正实现并发出队互斥的对象不是独立表，而是以下四个列和对应部分索引：

| 字段 | 语义 | 并发保护作用 |
|---|---|---|
| `claimed_by` | 当前持有租约的 worker id。 | 让运营者可观测是谁拿到消息。 |
| `claimed_at` | 取得租约的时间。 | 辅助故障排查。 |
| `claim_expires_at` | 租约失效时间。 | worker 崩溃后可被其他实例接管。 |
| `next_attempt_at` | 下一次退避到期时间。 | 避免失败消息形成热点重试循环。 |

出队查询使用条件：

- `tenant_id` 精确匹配；
- `status = 'PENDING'`；
- `claim_expires_at IS NULL OR claim_expires_at <= now()`；
- `next_attempt_at IS NULL OR next_attempt_at <= now()`；
- `cloudevent->'data'->>'target_source_system'` 必须在已配置的目标系统集合内；
- `ORDER BY created_at ASC LIMIT batch_size`；
- `FOR UPDATE SKIP LOCKED`。

`is_claimable()` 要求三个条件同时成立：消息仍为 `PENDING`、现有租约已过期或未持有租约、下次尝试时间已到期或不存在。`backoff_seconds()` 采用指数退避，并以 `MAX_BACKOFF_SECONDS = 300` 封顶。默认租约长度为 `DEFAULT_LEASE_SECONDS = 60`，默认批量出队数量为 `batch_size = 10`。

```mermaid
flowchart TD
    Query["SELECT ... WHERE PENDING<br/>AND 租约已过期<br/>AND 退避已到期<br/>SKIP LOCKED LIMIT batch_size"] --> Rows{"找到候选行"}
    Rows -->|"否"| Empty["本轮无任务"]
    Rows -->|"是"| Pick["逐行检查 is_claimable"]
    Pick --> TargetOK{"target_source_system<br/>已配置?"}
    TargetOK -->|"否"| Skip["跳过该消息"]
    TargetOK -->|"是"| Claim["UPDATE claimed_by / claimed_at<br/>/ claim_expires_at"]
    Claim --> Commit["提交事务"]
    Commit --> ReturnMessage["返回 ClaimedMessage"]
    Skip --> NextRow{"还有候选行?"}
    NextRow -->|"是"| Pick
    NextRow -->|"否"| Empty
    Empty --> End(["结束本轮"])
    ReturnMessage --> End
```

**图表来源** 
- [Outbox Worker 调度策略内核:18-58](file://crates/qms-kernel/src/outbox_worker.rs#L18-L58)
- [持久化 Outbox Worker API:216-310](file://crates/qms-api/src/outbox_worker.rs#L216-L310)
- [outbox_worker 扩展示例:1-15](file://migrations/20261205000007_outbox_worker.sql#L1-L15)

`next_attempt_at` 只在失败或超时时写入。投递成功、死信或过期后，三个字段都会随 `claimed_by`、`claimed_at`、`claim_expires_at`、`next_attempt_at` 一起置空，使消息最终只保留成功、死信或过期终态。

**章节来源** 
- [Outbox Worker 调度策略内核:18-58](file://crates/qms-kernel/src/outbox_worker.rs#L18-L58)
- [持久化 Outbox Worker API:216-310](file://crates/qms-api/src/outbox_worker.rs#L216-L310)
- [outbox_worker 扩展示例:1-15](file://migrations/20261205000007_outbox_worker.sql#L1-L15)

## 审计日志的 append-only 设计
审计日志位于 `audit_records`，关键字段包括 `id`、`tenant_id`、`seq`、`occurred_at`、`actor_kind`、`actor_id`、`action`、`category`、`object_type`、`object_id`、`request_id`、`correlation_id`、`payload`、`prev_hash`、`record_hash`。

| 字段 | 职责 |
|---|---|
| `id` | 记录主键。 |
| `tenant_id` | 每租户独立链条。 |
| `seq` | 单调自增序列号，唯一约束为 `(tenant_id, seq)`。 |
| `occurred_at` | 纳秒微秒截断，保证时间戳与 digest 稳定。 |
| `action` | 例如审计链中用于标识“审计、投递、重放”等行为类别。 |
| `payload` | JSONB 业务上下文。 |
| `prev_hash` | 前一条记录的 `record_hash`。 |
| `record_hash` | 当前记录的 SM3 摘要，由 `prev_hash` + 规范化 JSON 计算得出。 |

附加保护来自触发器：`audit_records` 上存在 `trg_audit_records_append_only`，禁止 UPDATE 和 DELETE，从而强制 append-only。

`AuditRecord::new()` 先构造字段，再调用 `recompute_hash()`。`canonocal_form()` 会序列化一组固定字段，并把 `prev_hash` 作为哈希输入的一部分；这使其天然成为双向引用链的关键节点。

**章节来源** 
- [outbox_messages 定义（平台核心迁移）:307-324](file://migrations/20261205000001_platform_core.sql#L307-L324)
- [审计数据访问:105-230](file://crates/qms-api/src/db.rs#L105-L230)
- [租户审计链模型:1-182](file://crates/qms-kernel/src/audit.rs#L1-L182)

## SM3 哈希链与审计记录计算
`canonical.rs` 提供三部分能力：

1. `canonicalize()`：生成确定性的 JSON，键按字节序排序、不输出多余空白、拒绝浮点数。
2. `to_hex()`：小写十六进制编码。
3. `sm3_hex()`：使用 SM3 摘要并返回 64 位小写十六进制。

审计链的计算方式是：

```mermaid
flowchart LR
    Prev["prev_hash"] --> Join["拼接"]
    Canonical["规范化 JSON"] --> Join
    Join --> Sm3["SM3 摘要"]
    Sm3 --> RecordHash["record_hash"]
    RecordHash --> NextPrev["下一条记录的 prev_hash"]
```

**图表来源** 
- [确定性 canonical JSON 与 SM3 哈希:44-126](file://crates/qms-kernel/src/canonical.rs#L44-L126)
- [租户审计链模型:77-142](file://crates/qms-kernel/src/audit.rs#L77-L142)

验证过程由 `verify_chain()` 完成。它从租户的 `genesis_hash()` 出发，要求传入记录必须严格按 `seq` 升序，否则报错；然后逐项比较 `prev_hash`、重新计算 `record_hash` 并与存储值比对。链断裂时会返回 `broken_at_seq` 与原因。

| 校验失败场景 | 返回值含义 |
|---|---|
| `seq` 不连续 | `broken_at_seq` 指向第一个缺失顺序的记录。 |
| `prev_hash` 不匹配 | `broken_at_seq` 指向破坏链接的记录。 |
| `record_hash` 不匹配 | `broken_at_seq` 指向内容不一致的记录。 |
| 无法规范化 payload | `reason` 中包含 `CanonicalError` 描述。 |

`AuditLimitationNote` 明确指出：SM3 能检测已记录条目的不同步改动，但不证明源事实正确性，也无法抵御整个链被特权方重写；链需要外部锚定才具备更强的抗篡改性。

**章节来源** 
- [确定性 canonical JSON 与 SM3 哈希:1-142](file://crates/qms-kernel/src/canonical.rs#L1-L142)
- [租户审计链模型:9-182](file://crates/qms-kernel/src/audit.rs#L9-L182)

## 模块与数据访问关系
Outbox 和审计涉及四层：数据表、Kernel 纯逻辑、API 路由、后台 worker。

```mermaid
graph LR
    TABLES[("数据库表<br/>outbox_messages / audit_records")]

    KERNEL_OUTBOX["Kernel: qms-kernel/outbox.rs"]
    KERNEL_WORKER["Kernel: qms-kernel/outbox_worker.rs"]
    COMMAND["Kernel: command.rs<br/>deadline 策略"]
    AUDIT_MODEL["Kernel: audit.rs"]
    CANON["Kernel: canonical.rs"]

    ROUTE_LIST["routes/outbox.rs<br/>GET list"]
    ROUTE_REPLAY["routes/outbox.rs<br/>POST replay"]
    ROUTE_DELIVERY["routes/outbox.rs<br/>POST delivery-attempt"]
    WORKER_RUNTIME["outbox_worker.rs<br/>claim / deliver / record_outcome"]

    DB["db.rs<br/>append_audit / read chain"]

    TABLES --> ROUTE_LIST
    TABLES --> ROUTE_REPLAY
    TABLES --> ROUTE_DELIVERY
    TABLES --> WORKER_RUNTIME

    ROUTE_LIST --> KERNEL_OUTBOX
    ROUTE_REPLAY --> ROUTE_REPLAY
    ROUTE_DELIVERY --> KERNEL_OUTBOX
    WORKER_RUNTIME --> KERNEL_OUTBOX
    WORKER_RUNTIME --> KERNEL_WORKER
    WORKER_RUNTIME --> COMMAND
    ROUTE_REPLAY --> DB
    ROUTE_DELIVERY --> DB
    WORKER_RUNTIME --> DB
    DB --> AUDIT_MODEL
    AUDIT_MODEL --> CANON
```

**图表来源** 
- [Outbox 投递策略内核:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)
- [Outbox Worker 调度策略内核:1-58](file://crates/qms-kernel/src/outbox_worker.rs#L1-L58)
- [持久化 Outbox Worker API:1-602](file://crates/qms-api/src/outbox_worker.rs#L1-L602)
- [Outbox 管理路由:1-330](file://crates/qms-api/src/routes/outbox.rs#L1-L330)
- [审计数据访问:105-230](file://crates/qms-api/src/db.rs#L105-L230)

### 路由层职责
- `GET /api/v1/outbox?limit=N`：按 `tenant_id` 分页列出 `outbox_messages`，返回 status、attempts、cloud event、时间戳、worker 锁信息和时间字段。
- `POST /api/v1/outbox/{id}/replay`：人类操作员重放；已投递和已过期会被拒绝；死信会重置 budget，其余消息再计一次 attempt。
- `POST /api/v1/outbox/{id}/delivery-attempt`：连接器记录投递结果，调用内核决策函数，并根据 outcome 更新 status、attempts、error 和时间戳。

### Worker 运行职责
- `claim_next()`：带 `FOR UPDATE SKIP LOCKED` 的事务拉取最多 `batch_size` 条。
- `deliver()`：先检查 `deadline_at`，再通过 HTTP POST 发往源系统业务 API。
- `record_outcome()`：用 `record_attempt()` 做决策，更新 status 和时间戳，写入审计记录，释放租约。
- `run_once()` 和 `run_forever()`：批处理驱动与长时间轮询。

### 命令截止时间
命令可能携带 `deadline_at`。当 worker 发起投递时，如果 `deadline_allows_delivery()` 判定已过时，会立即返回 `EXPIRED`，而不会真的联系源系统。

**章节来源** 
- [Outbox 管理路由:73-330](file://crates/qms-api/src/routes/outbox.rs#L73-L330)
- [持久化 Outbox Worker API:180-602](file://crates/qms-api/src/outbox_worker.rs#L180-L602)
- [命令截止时间控制:160-234](file://crates/qms-kernel/src/command.rs#L160-L234)

## 重试、死信与回执回调更新流程
### 自动出队与投递
后台 worker 的完整一次批处理包括：找出可领取消息 → 校验租约与退避 → 获取 exclusive lock → 写锁 → 发送请求 → 应用 `record_attempt()` 策略 → 更新消息列 → 写入审计条目 → 释放锁。

```mermaid
sequenceDiagram
    participant Scheduler as "轮询调度器"
    participant Pool as "数据库连接池"
    participant Messages as "outbox_messages"
    participant Source as "源系统业务 API"
    participant Audit as "audit_records"

    Scheduler->>Pool: "BEGIN tenant 事务"
    Pool->>Messages: "SELECT FOR UPDATE SKIP LOCKED<br/>WHERE PENDING<br/>AND 租约/退避到期"
    Messages-->>Pool: "候选消息"
    Pool->>Messages: "UPDATE SET claimed_by/<br/>claimed_at/claim_expires_at"
    Pool->>Source: "HTTP POST CloudEvent"
    Source-->>Pool: "HTTP 响应或超时"
    Pool->>Messages: "UPDATE status/attempts/<br/>last_error/published_at/<br/>dead_lettered_at/expired_at/next_attempt_at"
    Pool->>Audit: "append OUTBOX_DELIVERY_ATTEMPT"
    Pool->>Pool: "COMMIT"
```

**图表来源** 
- [持久化 Outbox Worker API:216-500](file://crates/qms-api/src/outbox_worker.rs#L216-L500)
- [Outbox 投递策略内核:88-117](file://crates/qms-kernel/src/outbox.rs#L88-L117)

### 回执回调回写
连接器通过 `delivery-attempt` 上报结果：

1. 解析 `outcome`，拒绝未知值。
2. 读取消息并在事务中做 `FOR UPDATE`。
3. 调用 `record_attempt()`。
4. `DELIVERED` 进入 `PUBLISHED`。
5. `FAILED` 若达上限进入 `DEAD_LETTER`，否则回到 `PENDING`。
6. `EXPIRED` 进入 `EXPIRED`。
7. 失败分支写入 `last_error`，成功分支置空。
8. 写入 `OUTBOX_DELIVERY_ATTEMPT` 审计事件。

```mermaid
flowchart TD
    Entry(["回调入口"]) --> Parse["解析 outcome 与 detail"]
    Parse --> Lock["FOR UPDATE 读取 outbox_messages"]
    Lock --> Policy["record_attempt(current, attempts, DEFAULT_MAX_ATTEMPTS, outcome)"]
    Policy --> DryRun{"dry_run?"}
    DryRun -->|"是"| Preview["返回新 status 与 attempts"]
    DryRun -->|"否"| Update["UPDATE status/attempts/<br/>last_error/time stamps"]
    Update --> Audit["写入 OUTBOX_DELIVERY_ATTEMPT"]
    Audit --> Result(["返回更新后的消息视图"])
    Preview --> Result
```

**图表来源** 
- [Outbox 管理路由:214-330](file://crates/qms-api/src/routes/outbox.rs#L214-L330)
- [Outbox 投递策略内核:88-117](file://crates/qms-kernel/src/outbox.rs#L88-L117)

### 人工重放
重放只适用于仍有可能投递的消息：

- `PUBLISHED` 或有 `published_at`：拒绝并重试次数不变。
- `EXPIRED`：拒绝重放。
- `DEAD_LETTER`：attempts 重置为 `0`。
- 其他 `PENDING`：attempts 加一。
- 重置后会清除 `claimed_by`、`claimed_at`、`claim_expires_at`、`next_attempt_at`，并清空上一次错误和死信时间。

这保证了人工介入不会覆盖 `published_at`，也不会制造重复“成功投递”假象。

**章节来源** 
- [Outbox 管理路由:128-213](file://crates/qms-api/src/routes/outbox.rs#L128-L213)
- [有限重试端到端用例:31-115](file://apps/web/e2e/outbox-delivery.spec.ts#L31-L115)

## 性能与规模考量
### 索引建议
目前已定义的 `idx_outbox_messages_claimable` 是部分索引，条件是 `status = 'PENDING'`，键为 `(tenant_id, created_at)`。它能有效服务 worker 的优先出队。

长期增长时可考虑：

| 使用场景 | 建议索引 | 理由 |
|---|---|---|
| 管理员按 tenant 全量扫描 | `(tenant_id, created_at DESC)` | 减少列表查询的全表扫描成本。 |
| 快速定位死信 | `(tenant_id, status, dead_lettered_at)` | 加快死信堆积分析。 |
| 快速查找过期 | `(tenant_id, status, expired_at)` | 快速筛选过期未交付命令。 |
| 按 last_error 聚合 | `(tenant_id, status)` | 支撑按状态聚合统计。 |
| 审计链 | `seq` 本身已通过 `(tenant_id, seq)` 唯一约束获得有序访问 | 通常不需要额外索引，除非频繁跳读。 |

### 批量出队
`batch_size` 默认 `10`，可通过 `QMS_OUTBOX_BATCH_SIZE` 调整。批量越大，单次事务开销越小，但单个 long-running 事务也可能更久。建议结合网络往返时间和外网源系统延迟分压调节。

### 大 payload 存储策略
CloudEvent 以 JSONB 存储在 `cloudevent` 列中，这意味着主题、目标系统、payload、command_id 和 deadline_at 都随同一行增长。若未来出现很大二进制附件，应考虑：

- 将大型附件移出 `cloudevent`，只保留对象标识；
- 对外部附件建立独立存储空间，并在审计 payload 中保存 `payload_hash`；
- 对历史 Outbox 消息进行归档或清理策略，避免所有投递历史持续增长。

### 超时与幂等
Worker 不使用通用 HTTP client，而是手工构建 HTTP/1.1 请求并关闭连接，因此不会有长连接池泄漏风险。请求通过 `Idempotency-Key` 发送到源系统，key 优先取 `data.command_id`，否则退化为 CloudEvent `id`。这降低了一次网络超时导致重复投递的风险，但平台侧仍需依赖 `record_attempt()` 的状态机防止重复落库。

**章节来源** 
- [outbox_worker 扩展示例:1-15](file://migrations/20261205000007_outbox_worker.sql#L1-L15)
- [持久化 Outbox Worker API:440-602](file://crates/qms-api/src/outbox_worker.rs#L440-L602)

## 常见问题排查

### 重复投递
**症状：**同一命令似乎被多次发给源系统，或者同一 `outbox_message_id` 有异常行为。

**根因与排查方向：**
- 正常幂等情况：网络超时后 worker 退出，另一 worker 取得过期租约重试，可能再次发送。此时应信任源系统的 `Idempotency-Key`。
- 非法二次投递：消息已是 `PUBLISHED` 或 `DEAD_LETTER` 时仍调用投递回调。`record_attempt()` 会抛出明确错误，路由层返回冲突码。
- 排查步骤：
  1. 读取 `status`、`attempts`、`published_at`、`claimed_by`、`claim_expires_at`。
  2. 查看最近一次 `OUTBOX_DELIVERY_ATTEMPT` 审计条目。
  3. 检查源系统收到的 `Idempotency-Key`。
  4. 对测试环境使用 dry run 预演，避免真实副作用。

**章节来源** 
- [Outbox 投递策略内核:62-117](file://crates/qms-kernel/src/outbox.rs#L62-L117)
- [持久化 Outbox Worker API:380-470](file://crates/qms-api/src/outbox_worker.rs#L380-L470)
- [有限重试端到端用例:117-143](file://apps/web/e2e/outbox-delivery.spec.ts#L117-L143)

### 死信堆积
**症状：**`outbox_messages` 中存在大量 `DEAD_LETTER` 记录。

**根因与排查方向：**
- `attempts` 达到 `DEFAULT_MAX_ATTEMPTS = 5` 且最近结果为失败。
- 最后一次 `last_error` 仍然保留，可作为修复源系统配置的依据。
- `dead_lettered_at` 表明已进入不可自动恢复状态。

**处理建议：**
- 不要直接更新 status；使用 `replay` 接口恢复预算。
- 检查 `claimed_by` 是否为遗留进程，必要时等待租约过期或由运维终止 worker。
- 修复上游后重新回放，随后观察是否从 `PENDING` 走向 `PUBLISHED`。

**章节来源** 
- [Outbox 投递策略内核:12-56](file://crates/qms-kernel/src/outbox.rs#L12-L56)
- [Outbox 管理路由:128-213](file://crates/qms-api/src/routes/outbox.rs#L128-L213)
- [有限重试端到端用例:48-90](file://apps/web/e2e/outbox-delivery.spec.ts#L48-L90)

### 审计链断裂
**症状：**审计验真提示哈希不完整，或前端报 `记录哈希不匹配`、`prev_hash 不匹配`、`seq 异常`。

**排查思路：**
1. 用 `tenant_id` 过滤并按 `seq` 升序取出全部审计记录。
2. 检查是否存在缺失的 `seq`。
3. 从 `broken_at_seq` 向前看上一条的 `record_hash`，应与下一条 `prev_hash` 一致。
4. 对问题记录使用 `canonical_form()` + `sm3_hex()` 重新计算，并与 `record_hash` 比对。
5. 若 `record_hash` 正确而 `prev_hash` 错误，说明链条在此处被断开。
6. 若两者都不匹配，说明记录内容或哈希计算环节受损。

需要注意，`occurred_at` 会以微秒精度截断，目的是让 timestamptz 往返不改变 digest；因此时间微调不应影响一致性。

**章节来源** 
- [租户审计链模型:37-182](file://crates/qms-kernel/src/audit.rs#L37-L182)
- [确定性 canonical JSON 与 SM3 哈希:44-126](file://crates/qms-kernel/src/canonical.rs#L44-L126)
- [审计数据访问:200-230](file://crates/qms-api/src/db.rs#L200-L230)

### Worker 一直拉不到消息
**排查清单：**
- `tenant_id` 是否正确。
- `status` 是否为 `PENDING`。
- `claim_expires_at` 是否大于当前时间。
- `next_attempt_at` 是否大于当前时间。
- `cloudevent->data->target_source_system` 是否在 `QMS_OUTBOX_ENDPOINTS` 中。
- `batch_size` 是否为正值。
- 是否存在僵尸 `claimed_by` 未过期；等待 `claim_expires_at` 或使用 `replay` 重置锁字段。

**章节来源** 
- [持久化 Outbox Worker API:216-310](file://crates/qms-api/src/outbox_worker.rs#L216-L310)
- [outbox_worker 扩展示例:1-15](file://migrations/20261205000007_outbox_worker.sql#L1-L15)

### 审计与 Outbox 的关联
每条 Outbox 投递尝试和人工重放都会写入一条 `OUTBOX_DELIVERY_ATTEMPT` 或 `OUTBOX_REPLAYED` 审计记录。审计记录中的 `payload.outbox_message_id` 可反向关联到 `outbox_messages.id`，再结合 `status`、`attempts`、`last_error`、`dead_lettered_at` 等字段还原投递叙事。

```mermaid
erDiagram
  OUTBOX_MESSAGES {
    uuid id PK
    uuid tenant_id FK
    jsonb cloudevent
    text status
    integer attempts
    timestamptz created_at
    timestamptz published_at
    text last_error
    timestamptz dead_lettered_at
    timestamptz expired_at
    text claimed_by
    timestamptz claimed_at
    timestamptz claim_expires_at
    timestamptz next_attempt_at
  }

  AUDIT_RECORDS {
    uuid id PK
    uuid tenant_id FK
    bigint seq UK
    timestamptz occurred_at
    string actor_kind
    uuid actor_id
    string action
    string category
    string object_type
    uuid object_id
    uuid request_id
    uuid correlation_id
    jsonb payload
    string prev_hash
    string record_hash
  }

  TENANTS {
    uuid id PK
  }

  TENANTS ||--o{ OUTBOX_MESSAGES : "拥有"
  TENANTS ||--o{ AUDIT_RECORDS : "拥有"
  AUDIT_RECORDS ||--o{ OUTBOX_MESSAGES : "payload.outbox_message_id"
```

**图表来源** 
- [outbox_messages 定义（平台核心迁移）:307-363](file://migrations/20261205000001_platform_core.sql#L307-L363)
- [租户审计链模型:37-90](file://crates/qms-kernel/src/audit.rs#L37-L90)

## 结论
Outbox 投递与审计日志的设计强调三点：

1. **状态机驱动而非自由更新。** `outbox_messages.status` 只能由 `record_attempt()` 决定，从而阻止已送达消息被覆盖、死信被静默重试、过期命令被继续投递。
2. **持久化租约与退避保证多 worker 并发安全。** `claim_expires_at` 和 `next_attempt_at` 把临界区下沉到数据库，崩溃不会丢消息，也不会导致热点重试。
3. **append-only 审计链保证可验真。** `audit_records` 通过 `seq` 与 SM3 哈希串接，任何错位或改写都能被 `verify_chain()` 精确定位到具体记录。

面向下一步演进，建议关注：大 payload 外置、死信与过期分区查询、审计链外部锚定方案，以及在大规模部署中对 `batch_size`、`lease_seconds`、`next_attempt_at` 退避上限和 `DEFAULT_MAX_ATTEMPTS` 的策略性调优。