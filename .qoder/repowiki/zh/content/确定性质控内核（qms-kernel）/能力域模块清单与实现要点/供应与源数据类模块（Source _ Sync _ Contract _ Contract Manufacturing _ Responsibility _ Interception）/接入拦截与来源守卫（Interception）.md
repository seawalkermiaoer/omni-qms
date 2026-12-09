# 接入拦截与来源守卫（Interception）

<cite>
**本文引用的文件**   
- [crates/qms-kernel/src/interception.rs](file://crates/qms-kernel/src/interception.rs)
- [crates/qms-api/src/routes/interception.rs](file://crates/qms-api/src/routes/interception.rs)
- [crates/qms-api/src/routes/source.rs](file://crates/qms-api/src/routes/source.rs)
- [crates/qms-kernel/src/source.rs](file://crates/qms-kernel/src/source.rs)
- [crates/qms-api/src/routes/quality.rs](file://crates/qms-api/src/routes/quality.rs)
- [migrations/20261206000023_source_interception.sql](file://migrations/20261206000023_source_interception.sql)
- [migrations/20261206000020_source_deletions_and_ingest_failures.sql](file://migrations/20261206000020_source_deletions_and_ingest_failures.sql)
- [migrations/20261205000001_platform_core.sql](file://migrations/20261205000001_platform_core.sql)
- [crates/qms-kernel/tests/interception.rs](file://crates/qms-kernel/tests/interception.rs)
- [crates/qms-api/tests/source_interception.rs](file://crates/qms-api/tests/source_interception.rs)
- [apps/web/e2e/interception-promise.spec.ts](file://apps/web/e2e/interception-promise.spec.ts)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [关键组件详解](#关键组件详解)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：API 契约参考](#附录api-契约参考)

## 引言

qms-kernel 的 interception 能力域定义了一个“发货阻止承诺”机制，它回答一个问题：**平台能否向调用方保证，针对某个来源系统的冻结命令确实会阻止并发出货**。答案不是简单的是或否，而是一组由来源系统实际行为、竞争测试证据和现场兜底共同决定的准入判定结果。

与之配套的 qms-api routes 模块提供两个对外入口：

- `/api/v1/source-interception/{source_system}`：登记并查询来源系统的拦截能力。
- `/api/v1/source-ingest-failures/{id}/replay`：人工触发失败摄入的回放重试。

拦截规则本身不直接消费下游业务的完整对象模型，而是以轻量 `SourceInterception` 结构表达“来源系统在并发发运场景下做了什么”，由 containment action 链路在“请求发货阻止承诺”时做准入判定。摄入失败（ingest failures）则通过独立的死信表与回放 API 管理，避免坏数据无限重试。

本文的目标是说明这一机制的设计意图、核心数据结构、注册与判定流程、与 source 写入及 ingestion failures 表的关联，以及常见问题与部署注意事项。

## 项目结构

拦截能力分布在三层：

| 层级 | 文件 | 职责 |
| --- | --- | --- |
| 内核（qms-kernel） | `src/interception.rs` | 定义拦截能力枚举、来源拦截记录、评估函数与错误类型；不含持久化 |
| API 路由（qms-api） | `routes/interception.rs` | REST 入口、鉴权、事务、JSON 序列化、审计、数据库读写 |
| 接入网关 | `routes/source.rs` | 接收来源事实、校验、写入源版本、更新摄入失败账本、触发回放 |
| 准入判定点 | `routes/quality.rs` | 创建容错动作时读取拦截评估，决定是否允许承诺阻止发货 |
| 数据存储 | `migrations/*_source_interception.sql`、`*_source_deletions_and_ingest_failures.sql` | `source_interception` 与 `source_ingest_failures` 表结构 |
| 单元测试 | `kernel/tests/interception.rs` | 纯逻辑断言，覆盖各阻断码 |
| 集成与 E2E | `qms-api/tests/source_interception.rs`、`e2e/interception-promise.spec.ts` | 真实 PostgreSQL + Playwright 全流程 |

```mermaid
graph TB
    subgraph "前端与外部调用方"
        WebApp["Web 控制台<br/>供应商资质与拦截登记"]
        SourceClient["来源系统客户端"]
        Operator["运维人员"]
    end

    subgraph "接入网关 qms-api"
        InterceptionRoute["interception.rs<br/>GET/PUT source-interception"]
        SourceRoute["source.rs<br/>POST source-records"]
        FailureList["source.rs<br/>GET source-ingest-failures"]
        FailureReplay["source.rs<br/>POST replay"]
        ContainmentQuality["quality.rs<br/>POST containment-actions"]
    end

    subgraph "内核 qms-kernel"
        InterceptionLib["interception.rs<br/>SourceInterception / assess / validate"]
        SourceLib["source.rs<br/>validate_fact / ingest_failure_status"]
    end

    subgraph "PostgreSQL"
        SrcTable["source_interception"]
        FailTable["source_ingest_failures"]
        RecordTable["source_records"]
        VersionTable["source_record_versions"]
        ActionTable["containment_actions"]
    end

    Operator --> InterceptionRoute
    SourceClient --> SourceRoute
    Operator --> FailureList
    Operator --> FailureReplay
    WebApp --> ContainmentQuality

    InterceptionRoute --> SrcTable
    InterceptionRoute --> InterceptionLib
    ContainmentQuality --> InterceptionLib
    ContainmentQuality --> ActionTable
    SourceRoute --> RecordTable
    SourceRoute --> VersionTable
    SourceRoute --> FailTable
    SourceRoute --> SourceLib
    FailureList --> FailTable
    FailureReplay --> FailTable
    FailureReplay --> SourceRoute
```

**图表数据来源**
- [crates/qms-api/src/routes/interception.rs:1-284](file://crates/qms-api/src/routes/interception.rs#L1-L284)
- [crates/qms-api/src/routes/source.rs:1-800](file://crates/qms-api/src/routes/source.rs#L1-L800)
- [crates/qms-api/src/routes/quality.rs:320-530](file://crates/qms-api/src/routes/quality.rs#L320-L530)
- [crates/qms-kernel/src/interception.rs:1-282](file://crates/qms-kernel/src/interception.rs#L1-L282)
- [crates/qms-kernel/src/source.rs:380-413](file://crates/qms-kernel/src/source.rs#L380-L413)
- [migrations/20261206000023_source_interception.sql:1-31](file://migrations/20261206000023_source_interception.sql#L1-L31)
- [migrations/20261206000020_source_deletions_and_ingest_failures.sql:1-41](file://migrations/20261206000020_source_deletions_and_ingest_failures.sql#L1-L41)

**章节数据来源**
- [crates/qms-kernel/src/interception.rs:1-282](file://crates/qms-kernel/src/interception.rs#L1-L282)
- [crates/qms-api/src/routes/interception.rs:1-284](file://crates/qms-api/src/routes/interception.rs#L1-L284)

## 核心组件

### 来源拦截能力与记录

`InterceptionCapability` 描述一个来源系统面对“冻结命令与并发发运之间的竞态”时的实际行为，只允许三种取值：

| 枚举值 | 含义 | 是否可承诺阻止发货 |
| --- | --- | --- |
| `ATOMIC` | 冻结与发运不会同时胜出，原子可达 | 可能，前提是提供了竞争测试引用 |
| `NOT_ATOMIC` | 发运仍可能在冻结入队期间发出 | 永不承诺 |
| `UNKNOWN` | 来源系统尚未建立该事实 | 永不承诺 |

字符串解析 `parse` 对非法值返回 `None`，使无效能力在 JSON 层即被拒绝。

`SourceInterception` 是来源系统的拦截档案，字段包括：

| 字段 | 类型语义 | 是否为必填 |
| --- | --- | --- |
| `source_system` | 来源系统业务标识 | 必填；空字符会被校验拒绝 |
| `capability` | 三值能力枚举 | 必填 |
| `concurrency_test_ref` | 冻结与发运竞争测试的参考编号 | 声明 ATOMIC 时才用于证明 |
| `remediation` | 整改描述；非原子情况下可替代现场兜底 | 可选 |
| `onsite_fallback.owner_name` | 现场执行者名称 | 存在 `onsite_fallback` 时必填 |
| `onsite_fallback.instruction` | 现场处置指令 | 存在 `onsite_fallback` 时必填 |
| `established_at` | 归档到数据库后的时间戳 | 写入后由数据库填充 |

该结构没有包含 `set_by_actor_id`，因为写入者属于 API 层的审计维度，而非内核领域语义。构造器 `new`、`with_concurrency_test`、`with_remediation`、`with_onsite_fallback` 使用 builder 风格，便于组合验证前的中间状态。

**章节数据来源**
- [crates/qms-kernel/src/interception.rs:11-119](file://crates/qms-kernel/src/interception.rs#L11-L119)

### 准入评估与阻断原因

`assess_interception` 是唯一公开的决策函数。它的输入是一个来源系统名称和可选的已登记记录；`None` 表示从未登记，不等于“具备原子能力”，而是明确的未声明状态。

评估规则按以下顺序累积阻断原因（blockers）：

1. 记录不存在 → `INTERCEPTION_CAPABILITY_UNDECLARED`。
2. 能力为 `Unknown` → `INTERCEPTION_CAPABILITY_UNKNOWN`。
3. 能力为 `Atomic`，但 `concurrency_test_ref` 为空或缺失 → `INTERCEPTION_CONCURRENCY_TEST_MISSING`。
4. 能力为 `NotAtomic` → `INTERCEPTION_NOT_ATOMIC`；此时若既没有有效的 `remediation` 也没有 `onsite_fallback`，额外追加 `INTERCEPTION_FALLBACK_MISSING`。
5. 阻断列表为空 → `may_promise_blocked = true`。

注意第 4 步的两个 blocker 可以并存：一个非原子来源只要缺少兜底，就会同时报告“非原子”和“缺失兜底”。这使问题定位更精确。

`validate_interception` 只在注册阶段使用，负责拒绝空来源、空兜底负责人和空兜底指令。因此，“字段有效性”和“承诺可行性”是两个不同层面的校验。

**章节数据来源**
- [crates/qms-kernel/src/interception.rs:201-282](file://crates/qms-kernel/src/interception.rs#L201-L282)
- [crates/qms-kernel/tests/interception.rs:1-177](file://crates/qms-kernel/tests/interception.rs#L1-L177)

### 摄入失败与最大尝试次数

`MAX_INGEST_ATTEMPTS` 默认值为 3，是自动重试预算的上界。`IngestFailureStatus` 有三态：

| 状态 | 含义 | 是否允许自动重试 |
| --- | --- | --- |
| `OPEN` | 仍处在尝试预算内 | 允许 |
| `DEAD_LETTER` | 预算耗尽 | 仅可由人工回放 |
| `REPLAYED` | 已人工回放完成 | 不可再次回放 |

`ingest_failure_status(attempts, max_attempts)` 使用“尝试次数 ≥ 上界即死信”的比较，使达到上限的第一条失败也进入死信。这个比较是幂等语义的关键：无论外层重复计数多少次，达到阈值后结果始终相同。

**章节数据来源**
- [crates/qms-kernel/src/source.rs:360-413](file://crates/qms-kernel/src/source.rs#L360-L413)

## 架构总览

拦截链路并不在来源摄入处拦截所有请求，而是把“发货阻止承诺”放在容错动作发出的那一刻判断。这样设计的原因很明确：同一份来源数据可能先用于生成质量事件，之后才触发发货冻结；承诺必须在真正可能被下游消费的时刻决定。

```mermaid
flowchart TD
    Request(["来源请求或管控请求"]) --> Kind{"请求类型"}

    Kind -->|"POST source-records"| SourceHandler["source.rs 摄入处理器"]
    Kind -->|"POST containment-actions"| QualityHandler["quality.rs 容错处理器"]

    SourceHandler --> FactValidate["validate_fact 表单与哈希校验"]
    Contract["contract.rs<br/>变更识别方案"] --> FactValidate
    FactValidate --> ValidateOK{"校验成功？"}
    ValidateOK -->|"否"| RecordFailure["record_ingest_failure<br/>写入 source_ingest_failures"]
    ValidateOK -->|"是"| WriteRecord["写入 source_records 与 source_record_versions"]
    WriteRecord --> Resolve["resolve_ingest_failure<br/>关闭 OPEN 失败"]

    QualityHandler --> Assess["assess_for 加载拦截记录"]
    Assess --> Promise{"promise_shipment_block？"}
    Promise -->|"否"| CreateAction["创建 PENDING 容错动作"]
    Promise -->|"是"| Blocked{"阻断列表为空？"}
    Blocked -->|"否"| RefusePromise["返回 INTERCEPTION_PROMISE_REFUSED<br/>记录 SECURITY_INTERCEPTION_PROMISE_REJECTED"]
    Blocked -->|"是"| CreateAction

    CreateAction --> Outbox["插入 outbox 消息"]
    RecordFailure --> DeadLetter{"attempts >= MAX_INGEST_ATTEMPTS？"}
    DeadLetter -->|"是"| StatusDead["置为 DEAD_LETTER"]
    DeadLetter -->|"否"| StatusOpen["保持或更新为 OPEN"]

    SourceHandler --> End(["响应"])
    QualityHandler --> End
    RecordFailure --> End
    Resolve --> End
    StatusDead --> End
    StatusOpen --> End
    RefusePromise --> End
    Outbox --> End
```

**图表数据来源**
- [crates/qms-api/src/routes/source.rs:220-800](file://crates/qms-api/src/routes/source.rs#L220-L800)
- [crates/qms-api/src/routes/quality.rs:320-530](file://crates/qms-api/src/routes/quality.rs#L320-L530)
- [crates/qms-kernel/src/interception.rs:201-282](file://crates/qms-kernel/src/interception.rs#L201-L282)
- [crates/qms-kernel/src/source.rs:380-413](file://crates/qms-kernel/src/source.rs#L380-L413)

## 关键组件详解

### 1. 来源拦截的注册与查询

`GET /api/v1/source-interception/{source_system}` 在事务内读取指定租户下的拦截记录，并调用 `assess_interception` 返回当前可作出的承诺。即使数据库里没有记录，也会返回空的 assessment，其中阻断原因是未声明能力。

`PUT /api/v1/source-interception/{source_system}` 的校验比普通写记录严格得多：

1. 必须先解码请求体，并把路径中的 `{source_system}` 作为待登记记录的来源系统。
2. 必须使用人类身份，Agent 会被拒绝并在安全审计中记一条 `SECURITY_INTERCEPTION_REJECTED`。
3. 必须通过 `SOURCE_INTERCEPTION` 的 `WriteRecord` 授权检查。
4. `capability` 必须由字符串解析成功；否则返回 `INTERCEPTION_CAPABILITY_INVALID`。
5. `onsite_fallback.owner_name` 与 `instruction` 由外层按需从 JSON 取出，再交给内核 `validate_interception`。
6. dry run 模式下不写入数据库，只返回预评估结果。
7. 正常写入走 `INSERT ... ON CONFLICT (tenant_id, source_system) DO UPDATE`，因此更新同名来源系统会覆盖能力与相关文本，同时更新写入者与时间。
8. 成功后重新读回存储记录，再做一次评估，保证返回给调用方的 assessment 与数据库一致。
9. 整个操作通过 `append_audit` 记录 `SOURCE_INTERCEPTION_SET`。

```mermaid
sequenceDiagram
    participant Caller as "管理员或控制台"
    participant Route as "routes/interception.rs"
    participant DB as "PostgreSQL"
    participant Kernel as "qms_kernel::interception"
    participant Audit as "审计日志"

    Caller->>Route: PUT source-interception/{source_system}
    Route->>Route: 解析 JSON 与 capability
    Route->>Route: 检查 actor 是人类
    Route->>Route: 授权 SOURCE_INTERCEPTION
    Route->>Kernel: validate_interception(entry)
    Kernel-->>Route: 通过或返回错误
    Route->>DB: INSERT 或冲突更新
    Route->>DB: SELECT tenant_id, source_system
    DB-->>Route: SourceInterception
    Route->>Kernel: assess_interception(source_system, stored)
    Kernel-->>Route: may_promise_blocked 与 blockers
    Route->>Audit: append_audit SOURCE_INTERCEPTION_SET
    Route-->>Caller: 带 entry 的最终评估
```

**图表数据来源**
- [crates/qms-api/src/routes/interception.rs:148-284](file://crates/qms-api/src/routes/interception.rs#L148-L284)
- [crates/qms-kernel/src/interception.rs:201-282](file://crates/qms-kernel/src/interception.rs#L201-L282)

**章节数据来源**
- [crates/qms-api/src/routes/interception.rs:1-284](file://crates/qms-api/src/routes/interception.rs#L1-L284)
- [crates/qms-kernel/src/interception.rs:201-282](file://crates/qms-kernel/src/interception.rs#L201-L282)

### 2. 来源请求入库与拦截失败的摄入闭环

来源侧的入库入口位于 `create_source_record`，其关键点不在拦截规则匹配，而在“拒绝是否可重试”：

1. 如果请求携带了 `source_system` 与 `source_record_id`，先调用 `dead_lettered` 查询是否处于 DEAD_LETTER。若是，直接返回 `SOURCE_INGEST_DEAD_LETTERED`，不再执行后续入库。
2. 非 dry run 且入库成功时，调用 `resolve_ingest_failure`，把此前同源的 OPEN 失败行标记为 REPLAYED，并回填 `replayed_source_record_id`。
3. 入库失败且不属于确定性重复错误 `SOURCE_RECORD_ALREADY_EXISTS` 时，调用 `record_ingest_failure`。

`record_ingest_failure` 使用独立事务写入 `source_ingest_failures`，目的是让拒绝被记录，即便外层 ingest 事务回滚也不丢失。随后根据新 `attempt_count` 调用内核的 `ingest_failure_status`，把状态更新为 OPEN 或 DEAD_LETTER，最后写审计 `SOURCE_INGEST_REFUSED`。

`resolve_ingest_failure` 只做一行条件更新：仅当当前状态为 OPEN 时才改为 REPLAYED。已经死信的记录不会被这条路径误改。

```mermaid
flowchart TD
    Start(["POST source-records"]) --> Parse["提取 source_system 与 source_record_id"]
    Parse --> DryRun{"dry_run？"}
    DryRun -->|"是"| RenderDry["渲染预览"]
    DryRun -->|"否"| CheckDead{"是否 DEAD_LETTER？"}

    CheckDead -->|"是"| ReturnDead["返回 SOURCE_INGEST_DEAD_LETTERED"]
    CheckDead -->|"否"| Ingest["ingest_record 校验并写入"]
    Ingest --> Success{"入库成功？"}

    Success -->|"是"| Resolve["resolve_ingest_failure<br/>关闭 OPEN 失败"]
    Success -->|"否"| IsConflict{"错误为源记录已存在？"}
    IsConflict -->|"是"| ReturnConflict["返回确定性冲突"]
    IsConflict -->|"否"| Record["record_ingest_failure"]

    Record --> UpdateStatus["INGEST_FAILURE_STATUS = attempts >= MAX"]
    UpdateStatus --> AuditRefused["audit SOURCE_INGEST_REFUSED"]
    AuditRefused --> ReturnError["返回原始错误"]

    Resolve --> ReturnCreated["返回 CREATED 源记录"]
    ReturnDead --> End(["结束"])
    ReturnConflict --> End
    ReturnCreated --> End
    ReturnError --> End
    RenderDry --> End
```

**图表数据来源**
- [crates/qms-api/src/routes/source.rs:220-800](file://crates/qms-api/src/routes/source.rs#L220-L800)
- [crates/qms-kernel/src/source.rs:360-413](file://crates/qms-kernel/src/source.rs#L360-L413)

**章节数据来源**
- [crates/qms-api/src/routes/source.rs:220-800](file://crates/qms-api/src/routes/source.rs#L220-L800)
- [crates/qms-kernel/src/source.rs:360-413](file://crates/qms-kernel/src/source.rs#L360-L413)

### 3. 从拦截规则到发货阻止承诺的调用链

真正的准入判定发生在容错动作创建过程中。`create_containment` 的行为如下：

1. 解析事件 ID、动作类型、冻结原因、目标来源系统、目标对象引用、授权依据与是否要求承诺阻止发货。
2. 校验命令合法性与唯一性。
3. 只有请求中包含 `promise_shipment_block = true` 时，才调用 `interception::assess_for`。
4. 评估失败时回滚事务，记录 `SECURITY_INTERCEPTION_PROMISE_REJECTED` 安全审计，并以 `INTERCEPTION_PROMISE_REFUSED` 返回，同时把目标来源系统和阻断列表作为 details 透出。
5. dry run 模式只返回模拟动作结构。
6. 正常写入后把动作置为初始状态，通过 outbox 发布 `qms.containment.command_issued`，并回写 `outbox_message_id`。
7. 通过 `shipment_block_promised` 把是否作出承诺一起持久化。

这意味着同一命令接口既能下发普通冻结，也能在满足条件时承诺阻止发货；但后者需要额外的拦截评估，而不是默认开启。

```mermaid
sequenceDiagram
    participant Client as "控制台或对接系统"
    participant Quality as "routes/quality.rs"
    participant Interception as "routes/interception.rs"
    participant Kernel as "assess_interception"
    participant DB as "PostgreSQL"
    participant Outbox as "outbox"

    Client->>Quality: POST containment-actions
    Quality->>Quality: 解析 payload 与 promise_shipment_block
    Quality->>Quality: 校验 event 与 command_id 唯一性
    alt 要求承诺阻止发货
        Quality->>Interception: assess_for(tenant, target_source_system)
        Interception->>DB: load source_interception
        DB-->>Interception: 可选拦截记录
        Interception->>Kernel: assess_interception(source_system, entry)
        Kernel-->>Interception: may_promise_blocked 与 blockers
        Interception-->>Quality: 评估结果
    else 不要求承诺
        Quality->>Quality: 跳过拦截评估
    end

    Quality->>Quality: may_promise_blocked？
    alt 阻断存在
        Quality->>DB: rollback
        Quality->>Quality: SECURITY_INTERCEPTION_PROMISE_REJECTED
        Quality-->>Client: 422 INTERCEPTION_PROMISE_REFUSED
    else 允许承诺或无需承诺
        Quality->>DB: INSERT containment_actions
        Quality->>Outbox: insert_outbox
        Quality-->>Client: 201 含 shipment_block_promised
    end
```

**图表数据来源**
- [crates/qms-api/src/routes/quality.rs:320-530](file://crates/qms-api/src/routes/quality.rs#L320-L530)
- [crates/qms-api/src/routes/interception.rs:101-146](file://crates/qms-api/src/routes/interception.rs#L101-L146)
- [crates/qms-kernel/src/interception.rs:201-282](file://crates/qms-kernel/src/interception.rs#L201-L282)

**章节数据来源**
- [crates/qms-api/src/routes/quality.rs:320-530](file://crates/qms-api/src/routes/quality.rs#L320-L530)
- [crates/qms-api/src/routes/interception.rs:101-146](file://crates/qms-api/src/routes/interception.rs#L101-L146)

### 4. 失败回放与回执回写语义

`POST /api/v1/source-ingest-failures/{id}/replay` 是“回执式回放”的核心。它承担三个语义：

| 语义 | 实现方式 |
| --- | --- |
| 回放权归人 | 请求者必须是人类身份，否则返回 `INGEST_REPLAY_HUMAN_ONLY` 并记录 `SECURITY_INGEST_REPLAY_REJECTED` |
| 幂等回放 | 已记录为 REPLAYED 的行返回 `SOURCE_INGEST_ALREADY_REPLAYED` |
| 支持修正后再回放 | 请求体非空时使用新载荷，为空时原样取回 `request_payload` |

成功回放会复用 `ingest_record`，再把失败记录状态更新为 REPLAYED，追加 `attempt_count`，填 `replayed_at`、`replayed_by_actor_id` 与 `replayed_source_record_id`，审计 `SOURCE_INGEST_REPLAYED`，并返回带 `replayed_failure_id` 的新源记录。

回放失败不会静默吞掉错误。它会增加 `attempt_count`，更新最近错误代码、错误消息和请求载荷，写 `SOURCE_INGEST_REPLAY_FAILED` 审计，并继续暴露原始错误。这意味着死信记录上的 `last_error_code`、`last_error_message` 与 `request_payload` 始终保持最新一次失败的上下文。

```mermaid
flowchart TD
    Start(["POST source-ingest-failures/{id}/replay"]) --> ParseId["校验 id 为 uuid"]
    ParseId --> BodyCheck{"请求体是否非空？"}
    BodyCheck -->|"是"| UseRaw["使用请求体载荷"]
    BodyCheck -->|"否"| UseStored["使用 db.request_payload"]

    UseRaw --> ActorKind{"actor 是人类？"}
    UseStored --> ActorKind
    ActorKind -->|"否"| Forbidden["返回 INGEST_REPLAY_HUMAN_ONLY"]
    ActorKind -->|"是"| Authorize["授权 SOURCE_RECORD"]
    Authorize --> Load["按 id 与 tenant 查失败记录"]

    Load --> NotFound{"找到记录？"}
    NotFound -->|"否"| NotFound["返回 SOURCE_INGEST_FAILURE_NOT_FOUND"]
    NotFound -->|"是"| AlreadyChecked{"status == REPLAYED？"}

    AlreadyChecked -->|"是"| Conflict["返回 SOURCE_INGEST_ALREADY_REPLAYED"]
    AlreadyChecked -->|"否"| CallIngest["调用 ingest_record"]

    CallIngest --> IngestOk{"入库成功？"}
    IngestOk -->|"是"| MarkReplayed["UPDATE 为 REPLAYED<br/>回填 replayed_* 字段"]
    MarkReplayed --> AuditOk["审计 SOURCE_INGEST_REPLAYED"]
    AuditOk --> ReturnCreated["返回 201 与 new record"]

    IngestOk -->|"否"| UpdateFail["尝试+1，记录最近错误"]
    UpdateFail --> AuditFailed["审计 SOURCE_INGEST_REPLAY_FAILED"]
    AuditFailed --> ReturnError["返回错误"]

    Forbidden --> End(["结束"])
    NotFound --> End
    Conflict --> End
    ReturnCreated --> End
    ReturnError --> End
```

**图表数据来源**
- [crates/qms-api/src/routes/source.rs:600-800](file://crates/qms-api/src/routes/source.rs#L600-L800)

**章节数据来源**
- [crates/qms-api/src/routes/source.rs:600-800](file://crates/qms-api/src/routes/source.rs#L600-L800)

### 5. 数据模型关系

拦截能力、失败记录与源写入的数据关联集中在两个迁移文件中。

```mermaid
erDiagram
  TENANTS {
    uuid id PK
  }
  SOURCE_INTERCEPTION {
    uuid tenant_id FK
    text source_system
    text capability
    text concurrency_test_ref
    text remediation
    text onsite_fallback_owner
    text onsite_fallback_instruction
    uuid set_by_actor_id
    timestamptz set_at
  }
  CONTAINMENT_ACTIONS {
    uuid id PK
    uuid tenant_id FK
    boolean shipment_block_promised
  }
  SOURCE_RECORDS {
    uuid id PK
    uuid tenant_id FK
    text source_system
    text source_record_id
    int current_version
    text latest_payload_hash
  }
  SOURCE_RECORD_VERSIONS {
    uuid id PK
    uuid source_record_id FK
    int version
    jsonb payload
    text change_scheme
    text change_key
    boolean deletion_marker
    text deletion_reason
  }
  SOURCE_INGEST_FAILURES {
    uuid id PK
    uuid tenant_id FK
    text source_system
    text source_record_id
    text sync_run_id
    int attempt_count
    text status
    text last_error_code
    text last_error_message
    jsonb request_payload
  }

  TENANTS ||--o{ SOURCE_INTERCEPTION : "拥有"
  TENANTS ||--o{ SOURCE_RECORDS : "拥有"
  TENANTS ||--o{ SOURCE_INGEST_FAILURES : "拥有"
  SOURCE_RECORDS ||--o{ SOURCE_RECORD_VERSIONS : "包含版本"
  CONTAINMENT_ACTIONS ||--o{ SOURCE_RECORDS : "通过 source_record 引用影响对象"
```

**图表数据来源**
- [migrations/20261206000023_source_interception.sql:1-31](file://migrations/20261206000023_source_interception.sql#L1-L31)
- [migrations/20261206000020_source_deletions_and_ingest_failures.sql:1-41](file://migrations/20261206000020_source_deletions_and_ingest_failures.sql#L1-L41)
- [migrations/20261205000001_platform_core.sql:199-461](file://migrations/20261205000001_platform_core.sql#L199-L461)

需要注意几点设计约束：

- `source_interception` 的主键是 `(tenant_id, source_system)`，因此每个租户的每个来源系统只能有一条有效拦截档案。
- `source_interception.capability` 有 SQL 级 CHECK 约束，只接受 `ATOMIC`、`NOT_ATOMIC`、`UNKNOWN`，与 Rust 枚举保持一致。
- `source_ingest_failures` 主键是 `id`，但在 `(tenant_id, source_system, source_record_id)` 上有唯一约束；这使得重试或失败累积天然基于“同一来源的同一记录”。
- `containment_actions.shipment_block_promised` 由拦截迁移新增列，默认 `false`，用于防止回执事后伪造承诺。
- 两条表都启用行级安全策略，通过 `qms_current_tenant()` 隔离租户。

**章节数据来源**
- [migrations/20261206000023_source_interception.sql:1-31](file://migrations/20261206000023_source_interception.sql#L1-L31)
- [migrations/20261206000020_source_deletions_and_ingest_failures.sql:1-41](file://migrations/20261206000020_source_deletions_and_ingest_failures.sql#L1-L41)

### 6. 典型使用场景

#### 6.1 供应商资质缺失导致入库拦截

这是摄入失败路径的典型用例。示例流程为：

1. 来源系统发送一批物料数据，其中某些字段的完整性或签名无法通过 `validate_fact` 校验。
2. `record_ingest_failure` 首次写入，`attempt_count` 为 1，`status` 为 OPEN。
3. 自动同步任务在 1 次和 2 次失败后仍可自动重试。
4. 第三次失败后，`attempts >= MAX_INGEST_ATTEMPTS` 使状态变成 DEAD_LETTER。
5. 第四次自动调用被 `dead_lettered` 拒绝，返回 `SOURCE_INGEST_DEAD_LETTERED`。
6. 运维在失败列表中找到对应条目，确认是供应商资质缺失后，选择纠正来源数据，或通过 `/replay` 提交修复后的载荷。
7. 回放成功后，失败记录变为 REPLAYED，并且 `replayed_source_record_id` 指向新的源记录。

这一流程的优点是坏数据不会无限重试，也不会因为重试掩盖原始问题。

#### 6.2 供应商已具备原子拦截能力

如果 WMS 确能原子冻结并发发运，供应商需提供竞争测试引用。管理员通过 PUT 登记 ATOMIC 能力后，查询返回 `may_promise_blocked = true`，后续含 `promise_shipment_block = true` 的容错命令才能通过评估，并在 `containment_actions` 中记录 `shipment_block_promised = true`。

#### 6.3 非原子能力但已有现场兜底

WMS 不能原子拦截时，登记 NOT_ATOMIC 并提供具名 `onsite_fallback`，可以让阻断原因减少为单一的 `INTERCEPTION_NOT_ATOMIC`，但不能产生“阻止发货”的承诺。此时冻结命令仍可下发，只是回执中承诺字段为 false。

**章节数据来源**
- [crates/qms-api/src/routes/source.rs:220-800](file://crates/qms-api/src/routes/source.rs#L220-L800)
- [crates/qms-api/src/routes/interception.rs:148-284](file://crates/qms-api/src/routes/interception.rs#L148-L284)
- [crates/qms-api/src/routes/quality.rs:320-530](file://crates/qms-api/src/routes/quality.rs#L320-L530)
- [apps/web/e2e/interception-promise.spec.ts:1-267](file://apps/web/e2e/interception-promise.spec.ts#L1-L267)

## 依赖关系分析

```mermaid
graph LR
    ApiRoutes["qms-api routes"] --> InterceptRoute["interception.rs"]
    ApiRoutes --> SourceRoute["source.rs"]
    ApiRoutes --> QualityRoute["quality.rs"]

    InterceptRoute --> KernelIntercept["qms_kernel::interception"]
    SourceRoute --> KernelSource["qms_kernel::source"]
    QualityRoute --> KernelIntercept
    QualityRoute --> InterceptRoute
    SourceRoute --> InterceptRoute

    KernelIntercept --> DbTables[("source_interception")]
    KernelSource --> DbFail[("source_ingest_failures")]
    SourceRoute --> DbRecords[("source_records / versions")]
    QualityRoute --> DbActions[("containment_actions")]

    InterceptRoute --> DbIntercept
    SourceRoute --> DbFail
```

**图表数据来源**
- [crates/qms-api/src/routes/interception.rs:1-284](file://crates/qms-api/src/routes/interception.rs#L1-L284)
- [crates/qms-api/src/routes/source.rs:1-800](file://crates/qms-api/src/routes/source.rs#L1-L800)
- [crates/qms-api/src/routes/quality.rs:320-530](file://crates/qms-api/src/routes/quality.rs#L320-L530)

耦合要点：

- `routes/interception.rs` 对外完全依赖 qms-kernel 的三个公开成员：`assess_interception`、`validate_interception`、`OnsiteFallback`、`SourceInterception`、`InterceptionCapability`、`InterceptionAssessment`、`InterceptionBlocker`、`InterceptionError`。
- `routes/quality.rs` 依赖 `routes/interception.rs` 暴露的 `assess_for` 和 `blockers_json`，而不是直接调用 kernel 中的评估函数，从而保证评估和 JSON 展示的一致性。
- `routes/source.rs` 同时依赖 kernel 的 `validate_*`、`IngestFailureStatus` 与常量 `MAX_INGEST_ATTEMPTS`，并通过 `ingest_failure_status` 计算死信边界。
- 数据库方面，拦截表和失败表之间没有外键连接，关联是通过 `tenant_id`、`source_system`、`source_record_id` 等业务字段在运行时对齐。这种松耦合降低了删除风险：删除拦截配置不会级联破坏失败记录。
- 幂等保护来自三条路径：
  - `source_interception` 的唯一约束和 `ON CONFLICT ... DO UPDATE`。
  - `source_ingest_failures` 的 `(tenant_id, source_system, source_record_id)` 唯一约束。
  - `replayed_status` 条件更新与“已回放即拒绝”的判断。

**章节数据来源**
- [crates/qms-api/src/routes/interception.rs:1-284](file://crates/qms-api/src/routes/interception.rs#L1-L284)
- [crates/qms-api/src/routes/source.rs:1-800](file://crates/qms-api/src/routes/source.rs#L1-L800)
- [crates/qms-api/src/routes/quality.rs:320-530](file://crates/qms-api/src/routes/quality.rs#L320-L530)

## 性能考量

### 拦截评估的成本

拦截评估是轻量查找加少量分支判断：

1. 单次按 `tenant_id` 与 `source_system` 索引扫描，主键是两列元组，命中成本低。
2. 能力解析是三次字符串比较。
3. 空白检测只对最多四个候选文本进行 trim 判断。
4. 阻断原因以数组形式构建，最多两个原因。

因此，每次“发货阻止承诺”请求额外增加的一次数据库查询成本很低。真正值得关注的成本在于调用方是否对所有冻结命令都设置 `promise_shipment_block = true`。建议仅在下游消费者确实需要自动阻止发货的业务链路中使用该选项。

### 摄入失败账本的成本

死信查询使用 `(tenant_id, source_system, source_record_id)` 三元唯一约束；首次写入和失败递增使用 `ON CONFLICT` 更新，不需要逐条扫描。每次失败写入包含一次 INSERT 或 UPSERT、一次 UPDATE 和一条审计写入。由于失败通常是低频异常路径，这部分开销不会影响热路径。

### 最大尝试次数的复杂度

`ingest_failure_status` 的时间复杂度是 O(1)，空间 O(1)。它只比较两个整数，没有任何循环或额外分配。

### 部署与维护注意事项

| 事项 | 建议 |
| --- | --- |
| 更新拦截规则是否需要重启 | 不需要。注册通过 HTTP 写入 `source_interception`，下一条评估请求立即读到新值。 |
| 规则生效是否有缓存 | 当前实现无进程内缓存；评估每次都读取会话事务内的记录。 |
| 并发写入拦截规则 | 由表主键与 `ON CONFLICT ... DO UPDATE` 串行化；最终结果是最后一次写入获胜。 |
| 批量历史失败记录的增长 | 失败记录保留最近错误与原始载荷，应配合租户数据保留策略定期清理。 |
| 失败记录过大 | `request_payload` 是 jsonb，大量大负载会放大单行体积；监控 `source_ingest_failures` 的表大小。 |
| 死信重试风暴 | 不要仅靠反复自动重试绕过 MAX 限制；人工回放前应先修复上游原因。 |
| 审计爆炸 | 每次失败和回放都会追加审计行，高频错误会放大审计表增长。 |
| RLS 隔离 | 两条拦截相关表都启用了租户行级安全，应用必须正确设置当前租户。 |

**章节数据来源**
- [crates/qms-api/src/routes/interception.rs:101-284](file://crates/qms-api/src/routes/interception.rs#L101-L284)
- [crates/qms-api/src/routes/source.rs:430-800](file://crates/qms-api/src/routes/source.rs#L430-L800)
- [crates/qms-kernel/src/source.rs:396-413](file://crates/qms-kernel/src/source.rs#L396-L413)
- [migrations/20261206000023_source_interception.sql:1-31](file://migrations/20261206000023_source_interception.sql#L1-L31)
- [migrations/20261206000020_source_deletions_and_ingest_failures.sql:1-41](file://migrations/20261206000020_source_deletions_and_ingest_failures.sql#L1-L41)

## 故障排查指南

### 常见错误与排查步骤

| 错误码 | 出现位置 | 可能原因 | 排查建议 |
| --- | --- | --- | --- |
| `INTERCEPTION_SOURCE_SYSTEM_REQUIRED` | 注册校验 | `source_system` 为空或全空白 | 检查路径参数和请求体是否被上层空字符串替换 |
| `INTERCEPTION_CAPABILITY_INVALID` | 注册解析或行转结构 | JSON 中 capability 不是 ATOMIC/NOT_ATOMIC/UNKNOWN | 核对来源枚举定义与客户端 SDK |
| `INTERCEPTION_FALLBACK_OWNER_REQUIRED` | 注册校验 | `onsite_fallback.owner_name` 为空 | 登记非原子能力时必须提供具名执行人 |
| `INTERCEPTION_FALLBACK_INSTRUCTION_REQUIRED` | 注册校验 | `onsite_fallback.instruction` 为空 | 指令不能只写空格 |
| `INTERCEPTION_CAPABILITY_UNDECLARED` | 准入评估 | 从未为该来源系统登记拦截能力 | 先调用 GET 确认记录是否存在，再登记 |
| `INTERCEPTION_CAPABILITY_UNKNOWN` | 准入评估 | 能力登记为 UNKNOWN | 供应商需确定自身行为后升级为 ATOMIC 或 NOT_ATOMIC |
| `INTERCEPTION_CONCURRENCY_TEST_MISSING` | 准入评估 | 声明 ATOMIC 但竞争测试引用为空 | 补充 `concurrency_test_ref`，并准备实证 |
| `INTERCEPTION_NOT_ATOMIC` | 准入评估 | 能力为非原子 | 这是预期阻断；除非改为原子能力 |
| `INTERCEPTION_FALLBACK_MISSING` | 准入评估 | 非原子且无整改和现场兜底 | 至少登记具名 `onsite_fallback` |
| `INTERCEPTION_PROMISE_REFUSED` | 容错命令 | 准入评估有阻断原因 | 查看响应 details.blockers 并对照拦截记录 |
| `INTERCEPTION_HUMAN_ONLY` | 注册拦截 | 使用 Agent 身份登记 | 改用人类账号 |
| `SECURITY_INTERCEPTION_REJECTED` | 注册拦截 | 非人类身份访问安全受限端点 | 检查调用方身份与应用角色 |
| `SOURCE_INGEST_DEAD_LETTERED` | 来源入库 | 同一记录已超出自动重试预算 | 使用失败列表回放，必要时先修正载荷 |
| `SOURCE_RECORD_ALREADY_EXISTS` | 来源入库 | 幂等返回，不记失败 | 走校正（correction）接口 |
| `SOURCE_INGEST_FAILURE_NOT_FOUND` | 回放 | id 不存在或属其他租户 | 用失败列表精确定位 |
| `SOURCE_INGEST_ALREADY_REPLAYED` | 回放 | 同一失败记录已回放 | 不要再提交同样 id 的回放请求 |
| `INGEST_REPLAY_HUMAN_ONLY` | 回放 | 非人类身份 | 改用管理人员账号 |

### 定位拦截评估失败

当容错命令返回 `INTERCEPTION_PROMISE_REFUSED` 时，应依次检查：

1. 调用拦截查询接口，确认 `entry` 是否为 null。
2. 若 `entry` 为空，说明未登记，应回到供应商沟通或登记 UNKNOWN 作为过渡状态。
3. 若能力为 ATOMIC，查看 `concurrency_test_ref` 是否为有效非空字符串。
4. 若能力为 NOT_ATOMIC，查看是否同时报出 `INTERCEPTION_FALLBACK_MISSING`；如有，补充 `onsite_fallback` 或填写 `remediation`。
5. 若能力为 UNKNOWN，说明来源能力尚未明确，不能承诺。
6. 核查审计日志中的 `SECURITY_INTERCEPTION_PROMISE_REJECTED`，确认是业务拒绝而非权限不足。

### 定位摄入失败

1. 调用失败列表接口，筛选对应 `source_system`、`source_record_id` 和 `status`。
2. 查看 `last_error_code` 与 `last_error_message`，定位校验失败的具体字段。
3. 查看 `attempt_count` 是否已达到 `MAX_INGEST_ATTEMPTS` 对应的死信阈值。
4. 查看 `first_failed_at` 与 `last_failed_at`，确认失败是否持续。
5. 如需人工干预，优先阅读 `request_payload`，必要时构造修正载荷后再调用回放接口。
6. 回放成功后，用 `replayed_source_record_id` 反查新写入的源记录。

### 审计追踪建议

所有关键动作都有审计记录，排查时应按时间线串联：

- `SOURCE_INTERCEPTION_SET`：谁更改了拦截能力。
- `SECURITY_INTERCEPTION_REJECTED`：谁试图用非人类身份登记。
- `SECURITY_INTERCEPTION_PROMISE_REJECTED`：哪条命令试图承诺禁止发货却被拒绝。
- `SOURCE_INGEST_REFUSED`：哪些来源记录被拒绝以及当前状态。
- `SOURCE_INGEST_REPLAYED`：哪个人回放成功以及新记录主键。
- `SOURCE_INGEST_REPLAY_FAILED`：回放为何失败，以及最新错误信息。

**章节数据来源**
- [crates/qms-kernel/src/interception.rs:80-200](file://crates/qms-kernel/src/interception.rs#L80-L200)
- [crates/qms-api/src/routes/interception.rs:128-284](file://crates/qms-api/src/routes/interception.rs#L128-L284)
- [crates/qms-api/src/routes/source.rs:430-800](file://crates/qms-api/src/routes/source.rs#L430-L800)
- [crates/qms-api/src/routes/quality.rs:380-530](file://crates/qms-api/src/routes/quality.rs#L380-L530)

## 结论

qms-kernel 的 interception 能力域并没有把拦截做成黑盒的规则引擎，而是把“来源系统在并发发运场景中的实际行为”建模为一组有限能力，并通过明确的阻断原因给出可解释的结果。核心规则可以浓缩为四句话：

1. 未声明的能力永远不能承诺阻止发货。
2. 声明为 UNKNOWN 也不能承诺。
3. 声明为 ATOMIC 还必须提供非空的竞争测试引用。
4. 非原子能力永远不会承诺，但必须留下整改说明或具名现场兜底。

在接入侧，qms-api 把这两类问题分成了两个接口族：

- `/api/v1/source-interception` 管“来源系统是什么样子”；
- `/api/v1/source-ingest-failures` 管“来源数据是否可靠，以及是否允许人工恢复”。

两者在数据上相互独立，但在业务流中互补。前者决定发货阻止承诺是否成立，后者决定来源数据能否进入源版本体系。容错动作链是二者的汇合点：它既尊重来源记录的状态，又在承诺发货阻止之前强制进行一次拦截评估。

对于使用者而言，最值得记住的操作顺序是：先登记拦截能力，再发起带承诺的冻结命令；先看到失败列表中的诊断，再通过回放完成最终交付。对于运维而言，拦截配置更新无需重启，但应关注失败记录和审计的增长，并在供应商未完成竞争测试前，坚持使用非原子能力加具名现场兜底的保守方案。

## 附录：API 契约参考

### 来源拦截

| 接口 | 方法 | 鉴权要求 | 主要输入 | 主要输出 |
| --- | --- | --- | --- | --- |
| `/api/v1/source-interception/{source_system}` | GET | `SOURCE_INTERCEPTION` 读权限 | 路径参数来源系统 | assessment 与 optional entry |
| `/api/v1/source-interception/{source_system}` | PUT | `SOURCE_INTERCEPTION` 写权限、人类身份 | capability、可选 concurrency_test_ref、remediation、onsite_fallback、dry_run | assessment 与 stored entry |

评估对象返回字段：

| 字段 | 含义 |
| --- | --- |
| `source_system` | 本次评估的来源系统 |
| `may_promise_blocked` | 是否可承诺阻止发货 |
| `blockers[]` | 阻断原因列表，每项含 code 与 message |
| `entry` | 当前登记记录，未登记时为 null |

### 失败摄入

| 接口 | 方法 | 鉴权要求 | 主要输入 | 主要输出 |
| --- | --- | --- | --- | --- |
| `/api/v1/source-ingest-failures` | GET | `SOURCE_RECORD` 读权限 | optional status | items 列表和 total |
| `/api/v1/source-ingest-failures/{id}/replay` | POST | `SOURCE_RECORD` 写权限、人类身份 | optional 修正载荷 | 新源记录或失败详情 |

失败项关键字段：

| 字段 | 含义 |
| --- | --- |
| `id` | 失败记录主键 |
| `source_system` | 来源系统 |
| `source_record_id` | 来源侧记录标识 |
| `sync_run_id` | 同步批次标识 |
| `attempt_count` | 累计失败次数 |
| `status` | OPEN / DEAD_LETTER / REPLAYED |
| `request_payload` | 最近一次请求载荷 |
| `last_error_code` / `last_error_message` | 最近拒绝原因 |
| `first_failed_at` / `last_failed_at` | 开始与最近失败时间 |
| `replayed_*` | 回放完成后的关联信息 |

### 失败状态迁移图

```mermaid
stateDiagram-v2
    [*] --> Open : "第一次拒绝"
    Open --> Open : "尝试数仍小于上限"
    Open --> DeadLetter : "尝试数达到 MAX"
    DeadLetter --> Replayed : "人工回放成功"
    DeadLetter --> DeadLetter : "人工回放失败"
    Replayed --> Replayed : "再次回放请求被拒绝"
```

**图表数据来源**
- [crates/qms-api/src/routes/source.rs:430-800](file://crates/qms-api/src/routes/source.rs#L430-L800)
- [crates/qms-kernel/src/source.rs:360-413](file://crates/qms-kernel/src/source.rs#L360-L413)