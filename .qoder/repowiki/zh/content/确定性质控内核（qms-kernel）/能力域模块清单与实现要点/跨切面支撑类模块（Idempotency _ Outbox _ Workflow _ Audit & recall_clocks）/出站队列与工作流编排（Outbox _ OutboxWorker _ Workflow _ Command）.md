# 出站队列与工作流编排（Outbox / OutboxWorker / Workflow / Command）

<cite>
**本文引用的文件**
- [outbox.rs](file://crates/qms-kernel/src/outbox.rs)
- [outbox_worker.rs](file://crates/qms-kernel/src/outbox_worker.rs)
- [workflow.rs](file://crates/qms-kernel/src/workflow.rs)
- [command.rs](file://crates/qms-kernel/src/command.rs)
- [20261205000004_outbox_delivery.sql](file://migrations/20261205000004_outbox_delivery.sql)
- [20261205000007_outbox_worker.sql](file://migrations/20261205000007_outbox_worker.sql)
- [20261206000021_control_command_preconditions.sql](file://migrations/20261206000021_control_command_preconditions.sql)
- [routes/events.rs](file://crates/qms-api/src/routes/events.rs)
- [routes/objects.rs](file://crates/qms-api/src/routes/objects.rs)
- [db.rs](file://crates/qms-api/src/db.rs)
- [routes/outbox.rs](file://crates/qms-api/src/routes/outbox.rs)
- [outbox_worker.rs（API 层）](file://crates/qms-api/src/outbox_worker.rs)
- [outbox_worker.rs（kernel 单元测试）](file://crates/qms-kernel/tests/outbox_worker.rs)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能与可靠性考量](#性能与可靠性考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 引言

本专题文档聚焦 qms-kernel 与 qms-api 中负责「跨系统出站交付」与「对象生命周期编排」的两组内核能力：`outbox`、`outbox_worker`、`workflow` 与 `command`。它们共同回答一个生产级问题：**业务侧的变更决定如何被可靠地写回它并不拥有的上游源系统，而不会在崩溃或网络失败后丢失状态。**

这套设计的关键约束有三条：

- **出队 ≠ 已生效**。向目标系统发送 HTTP 成功只是「投递尝试完成」，不表示库存已被隔离。真正的解除由源系统的回执确认，因此状态机里存在 `PUBLISHED` 和 `DEAD_LETTER` 这类不可自动回退的状态。
- **重试有界，失败可见**。默认最多 5 次尝试，之后消息进入死信表并记录最后错误；再次自动重试只会把问题隐藏起来。
- **只有人类可以复活死信**。死信必须由授权的人通过 API 重新入队，从而留下审计痕迹与一次新的重试预算。

## 项目结构

这组模块分布在 kernel 的领域逻辑层和 API 的运行器层之间，迁移脚本提供数据库持久面。

```mermaid
graph TB
    subgraph "API 路由层"
        events["routes/events.rs"]
        objects["routes/objects.rs"]
        outbox_api["routes/outbox.rs"]
    end

    subgraph "内核领域层"
        workflow_mod["workflow.rs"]
        command_mod["command.rs"]
        outbox_mod["outbox.rs"]
        worker_policy["outbox_worker.rs"]
    end

    subgraph "API 运行器"
        api_worker["api/outbox_worker.rs"]
        db_layer["db.rs<br/>cloudevent / insert_outbox"]
    end

    subgraph "数据库迁移"
        mig_delivery["outbox_delivery.sql"]
        mig_worker["outbox_worker.sql"]
        mig_precondition["control_command_preconditions.sql"]
    end

    events --> objects
    objects --> workflow_mod
    objects --> db_layer
    events --> db_layer
    db_layer --> outbox_mod
    api_worker --> outbox_mod
    api_worker --> worker_policy
    api_worker --> command_mod
    workflow_mod --> command_mod
    outbox_mod -.-> mig_delivery
    worker_policy -.-> mig_worker
    command_mod -.-> mig_precondition
```

**图示来源**
- [db.rs:166-201](file://crates/qms-api/src/db.rs#L166-L201)
- [outbox.rs:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)
- [outbox_worker.rs:1-58](file://crates/qms-kernel/src/outbox_worker.rs#L1-L58)
- [workflow.rs:1-200](file://crates/qms-kernel/src/workflow.rs#L1-L200)
- [routes/outbox.rs:1-330](file://crates/qms-api/src/routes/outbox.rs#L1-L330)

**章节来源**
- [db.rs:166-201](file://crates/qms-api/src/db.rs#L166-L201)
- [outbox.rs:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)
- [outbox_worker.rs:1-58](file://crates/qms-kernel/src/outbox_worker.rs#L1-L58)
- [workflow.rs:1-200](file://crates/qms-kernel/src/workflow.rs#L1-L200)
- [command.rs:1-251](file://crates/qms-kernel/src/command.rs#L1-L251)
- [routes/outbox.rs:1-330](file://crates/qms-api/src/routes/outbox.rs#L1-L330)
- [routes/objects.rs:1-990](file://crates/qms-api/src/routes/objects.rs#L1-L990)

## 核心组件

| 模块 | 职责 | 关键常量 | 主要输出 |
| --- | --- | --- | --- |
| `outbox` | 单次投递尝试的决策函数与状态机 | `DEFAULT_MAX_ATTEMPTS = 5` | `DeliveryDecision { state, attempts }` |
| `outbox_worker` | claim 保护期、可出队判定与指数退避上限 | `DEFAULT_LEASE_SECONDS = 60`、`MAX_BACKOFF_SECONDS = 300` | claimable 布尔值、`next_attempt_at` |
| `workflow` | 谁能在什么状态下写出哪个对象，以及是否需要电子签名 | `SOURCE_OWNED` 白名单、`HIGH_RISK_TRANSITIONS` 表 | `Action`、`SigningMeaning`、`WorkflowError` |
| `command` | 控制命令的前置校验、有效期与通道白名单 | `AUTHORIZATION_KINDS`、`SOURCE_DATABASE_SCHEMES` | `CommandError` |

**章节来源**
- [outbox.rs:14-117](file://crates/qms-kernel/src/outbox.rs#L14-L117)
- [outbox_worker.rs:16-58](file://crates/qms-kernel/src/outbox_worker.rs#L16-L58)
- [workflow.rs:25-190](file://crates/qms-kernel/src/workflow.rs#L25-L190)
- [command.rs:16-251](file://crates/qms-kernel/src/command.rs#L16-L251)

## 架构总览

从请求到源系统的完整链路中，四个内核组件依次出场：路由层先做网关权限检查，再交给工作流确认状态是否合法，工作流根据对象归属决定 Action；通过后写入本地 object_record 与审计链，并把 CloudEvent 投入事务内的 outbox 表。独立进程 `qms-outbox-worker` 通过 claim + lease 拉取待投递消息，调用源系统业务 API，再用 `record_attempt` 推进状态。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant EventsApi as "events.rs"
    participant ObjectsApi as "objects.rs"
    participant Workflow as "workflow.rs"
    participant Guard as "gate.rs + fsm.rs"
    participant DB as "object_records + audit"
    participant Outbox as "outbox_messages"
    participant Worker as "api/outbox_worker.rs"
    participant Source as "源系统业务 API"

    Client->>ObjectsApi: "PATCH /records/{id}"
    ObjectsApi->>Workflow: "check_transition(from, to)"
    Workflow->>Guard: "identity_guard + authorize"
    Guard-->>Workflow: "动作是否允许"
    Workflow->>Workflow: "signing_meaning + guards"
    Workflow-->>ObjectsApi: "通过 / IllegalTransition"
    ObjectsApi->>DB: "写新版本 + 审计"
    ObjectsApi->>Outbox: "INSERT cloudevent(PENDING)"
    Worker->>Outbox: "claim_next(skip locked)"
    Worker->>Source: "POST CloudEvent(含 command_id)"
    Source-->>Worker: "HTTP 状态码"
    Worker->>Worker: "record_attempt(...) + record_outcome"
    Worker-->>Client: "最终由回执确认业务结果"
```

**图示来源**
- [routes/objects.rs:680-990](file://crates/qms-api/src/routes/objects.rs#L680-L990)
- [db.rs:166-201](file://crates/qms-api/src/db.rs#L166-L201)
- [outbox_worker.rs（API 层）:380-602](file://crates/qms-api/src/outbox_worker.rs#L380-L602)

## 详细组件分析

### 1. Outbox 生命周期状态机

`outbox` 是整个出站策略的最小实现。它只暴露一个决策函数，其余全部是类型与辅助解析方法。

#### 1.1 DeliveryState 四态

| 枚举成员 | JSON 字符串 | 含义 | 是否可被 worker 再次取出 |
| --- | --- | --- | --- |
| `Pending` | `PENDING` | 已入库但尚未由 worker 消费 | 是 |
| `Published` | `PUBLISHED` | 某次投递返回 2xx，记录已不再尝试 | 否 |
| `DeadLetter` | `DEAD_LETTER` | 重试次数耗尽，等待人类重新分发 | 否 |
| `Expired` | `EXPIRED` | 命令超过截止时间才被读到 | 否 |

`parse` 和 `as_str` 是双向映射，任何未识别的字符串都会解析为 `None`，用于对脏数据保持安全降级。

#### 1.2 record_attempt 的推进决策

`record_attempt(current, attempts, max_attempts, outcome)` 是唯一的状态推进点。其输入输出如下：

| 参数名 | 类型 | 语义 |
| --- | --- | --- |
| `current` | `DeliveryState` | 这条记录在当前行的真实状态 |
| `attempts` | `i32` | 历史已计数，**不包含本次** |
| `max_attempts` | `i32` | 最大尝试数；小于 1 直接拒绝 |
| `outcome` | `DeliveryOutcome` | 连接器报告的一次投递结果 |

返回值 `DeliveryDecision` 包含推进后的 `state` 和 `attempts`（= 原 attempts + 1）。

状态推进规则等价于以下流程图：

```mermaid
flowchart TD
    Start(["record_attempt 入口"]) --> CheckMax{"max_attempts >= 1 ?"}
    CheckMax -->|否| ErrInvalid["返回 InvalidMaxAttempts"]
    CheckMax -->|是| CheckCurrent{"当前状态"}
    CheckCurrent -->|Published| ErrAlready["返回 AlreadyDelivered"]
    CheckCurrent -->|DeadLetter| ErrDead["返回 DeadLettered"]
    CheckCurrent -->|Expired| ErrExpired["返回 Expired"]
    CheckCurrent -->|Pending| Inc["attempts = attempts + 1"]
    Inc --> Outcome{"outcome"}
    Outcome -->|Delivered| ToPub["state = Published"]
    Outcome -->|Expired| ToExp["state = Expired"]
    Outcome -->|Failed 且 attempts >= max_attempts| ToDl["state = DeadLetter"]
    Outcome -->|Failed 且未达到上限| ToPend["state = Pending"]
    ToPub --> Ok(["返回 Decision"])
    ToExp --> Ok
    ToDl --> Ok
    ToPend --> Ok
```

**图示来源**
- [outbox.rs:73-117](file://crates/qms-kernel/src/outbox.rs#L73-L117)

边界要点：

- `DEFAULT_MAX_ATTEMPTS = 5` 在 API 层 `replay_outbox` 和 worker 的 `record_outcome` 两处都引用，避免硬编码分散。
- 首次失败时 `attempts` 变为 1，当第 5 次仍然 `Failed` 时进入死信。
- `Expired` 不是失败分支，因此不会再设置下一次尝试时间。

#### 1.3 DeliveryOutcome 与失败分支

`DeliveryOutcome` 描述的是**这一次投递的结果**，而不是记录最终状态。其中 `Expired` 的语义容易混淆：它表示命令在投递时被判定已过期，而不是网络失败；因此调用方会把对应记录标记为 `EXPIRED`，且不再自动重试。

失败分支的语义汇总如下：

| 错误 | 触发条件 | 消费者行为 |
| --- | --- | --- |
| `AlreadyDelivered` | 当前状态已经是 `Published` | 说明有人已经成功过，不能再次投递 |
| `DeadLettered` | 当前状态是 `DEAD_LETTER` | 必须走人类 replay 才能恢复 |
| `Expired` | 当前状态是 `EXPIRED` | 命令已过期，应发出新命令 |
| `InvalidMaxAttempts` | `max_attempts < 1` | 属于配置错误，需要运维干预 |

API 层的 `delivery_error` 把这些内部错误转为稳定的 HTTP 语义，例如 `OUTBOX_ALREADY_PUBLISHED`、`OUTBOX_DEAD_LETTERED`、`OUTBOX_EXPIRED`、`OUTBOX_INVALID_MAX_ATTEMPTS`。

**章节来源**
- [outbox.rs:14-117](file://crates/qms-kernel/src/outbox.rs#L14-L117)
- [routes/outbox.rs:40-90](file://crates/qms-api/src/routes/outbox.rs#L40-L90)

### 2. outbox_worker 策略层

`qms-kernel::outbox_worker` 不负责 I/O，只提供「能不能取、多久再取、取到哪里」的策略计算。真正发起 HTTP 请求的是 API 层 `qms-api::outbox_worker`。

#### 2.1 Claim 保护期与 MAX_BACKOFF_SECONDS

| 名称 | 类型 | 默认值 | 用途 |
| --- | --- | --- | --- |
| `DEFAULT_LEASE_SECONDS` | `i64` | `60` | 一次 claim 的保护窗口；到期后被其他 worker 覆盖 |
| `MAX_BACKOFF_SECONDS` | `i64` | `300` | 指数退避的上限秒数 |
| `lease_deadline(now, seconds)` | 函数 | — | 保证至少返回未来时间 |
| `is_claimable(...)` | 函数 | — | 判断一条记录是否可以被认领 |
| `backoff_seconds(attempts)` | 函数 | — | 返回 `[1, 300]` 内的退避秒数 |
| `next_attempt_at(now, attempts)` | 函数 | — | 基于退避算出的下次尝试时间 |
| `command_target(cloudevent)` | 函数 | — | 若这是命令则返回目标源系统名 |

#### 2.2 is_claimable 的三个必要条件

```mermaid
flowchart TD
    S(["is_claimable(state, claim_expires_at, next_attempt_at, now)"]) --> StateCheck{"state == Pending ?"}
    StateCheck -->|否| FalseNode["false"]
    StateCheck -->|是| LeaseCheck{"claim 为空 或 已过期 ?"}
    LeaseCheck -->|否| FalseNode
    LeaseCheck -->|是| BackoffCheck{"next_attempt 为空 或 已到 ?"}
    BackoffCheck -->|否| FalseNode
    BackoffCheck -->|是| TrueNode["true"]
```

**图示来源**
- [outbox_worker.rs:33-43](file://crates/qms-kernel/src/outbox_worker.rs#L33-L43)

三个条件的顺序很重要：必须先排除非 `Pending`，再检查 claim 是否还活着，最后检查退避是否结束。测试用例验证了：

- 无 claim 的 pending 消息可被认领。
- 存活 claim 阻止第二个 worker。
- 已过期 claim 会被接替，防止崩溃后消息被卡住。
- `Published` 和 `DeadLetter` 都不会被自动认领。
- `next_attempt_at` 未到时间时仍不可认领。
- `lease_deadline` 对非法参数会保底到未来时间。

#### 2.3 backoff_seconds 的计算与 clamp

退避采用 2 的幂增长，即 `2^attempts`，但在求幂之前先把 `attempts` 钳制到 `[0, 16]`，最后再整体钳制到 `[1, MAX_BACKOFF_SECONDS]`。这意味着：

- `attempts = -1` 与 `0` 都退避约 1 秒。
- `attempts = 16` 得到 300 秒；更大的尝试数仍落在 300 秒。
- 随着尝试次数增加，失败不会被压成热重试循环，而是形成越来越长的冷却间隔。

worker 仅在 outcome 为 `Failed` 或 `Expired` 且新状态仍是 `Pending` 时才写入 `next_attempt_at`。

#### 2.4 command_target 的提取规则

`command_target` 会从 CloudEvent 中提取嵌套路径 `data.target_source_system`，只有在 `data` 和目标字段都存在时返回 `Some(String)`。对于平台通知事件（如 `qms.event.created`、`qms.object_record.transitioned`），这个路径不存在，因此 worker 会在 claim 阶段就跳过——这些事件由其它订阅者处理，不应占用同一投递池。

#### 2.5 「出队 ≠ 已生效」语义

这一点在整个 worker 流程中被刻意维持：

1. `deliver` 拿到 `DeliveryOutcome` 后不做任何内存状态修改。
2. `record_outcome` 才调用 `record_attempt` 并更新 `status`、`last_error`、`published_at`、`dead_lettered_at`、`expired_at`、`claimed_by`、`next_attempt_at`。
3. 即使 HTTP 返回 2xx，记录的 `published_at` 也会只写一次；后续重放不会再次改变成功标记。
4. 真正解除库存依赖回执确认，而非这次出站调用本身。

**章节来源**
- [outbox_worker.rs:1-58](file://crates/qms-kernel/src/outbox_worker.rs#L1-L58)
- [outbox_worker.rs（kernel 单元测试）:1-101](file://crates/qms-kernel/tests/outbox_worker.rs#L1-L101)
- [outbox_worker.rs（API 层）:240-480](file://crates/qms-api/src/outbox_worker.rs#L240-L480)

### 3. workflow 所有权与动作选择

`workflow` 把对象注册表中的「有哪些状态、哪些转移、有哪些必填字段」变成可执行的编排规则，并附加所有权与电子签名判断。

#### 3.1 Ownership 与 SOURCE_OWNED 白名单

| 类型 | 含义 | 写入主体 |
| --- | --- | --- |
| `Ownership::QmsOwned` | QMS 拥有主记录 | 人（通过业务 API） |
| `Ownership::SourceOwned` | 源系统拥有主记录，QMS 只做镜像 | 源系统（通过 source fact / 镜像通道） |

`ownership(object)` 依据白名单判定：

| 对象 | 所有权 |
| --- | --- |
| `TrainingRecord` | `SourceOwned` |
| `ComplianceParty` | `SourceOwned` |
| `ProductReference` | `SourceOwned` |
| `LotGenealogy` | `SourceOwned` |
| 其余所有基础对象 | `QmsOwned` |

这个白名单体现了核心设计原则：QMS 管理质量决策，但从不接管源系统的财务 / 主数据账本。

#### 3.2 HIGH_RISK_TRANSITIONS 与 Action 选择

| 对象 | from | to | Action | 是否需要签名 |
| --- | --- | --- | --- | --- |
| ChangeControl | UNDER_REVIEW | APPROVED | Sign | Approval |
| ChangeControl | APPROVED | EFFECTIVE | Release | Release |
| ChangeControl | EFFECTIVE | CLOSED | CloseRecord | Close |
| RiskItem | ASSESSED | ACCEPTED | Sign | Approval |
| RiskItem | MITIGATED | CLOSED | CloseRecord | Close |
| RiskItem | ACCEPTED | CLOSED | CloseRecord | Close |
| AuditCase | REPORTED | CLOSED | CloseRecord | Close |
| InspectionSpec | DRAFT | EFFECTIVE | Release | Release |

除了这张表的组合之外，转移使用对象的默认 create action：QmsOwned 为 `WriteRecord`，SourceOwned 为 `RecordSourceFact`。

#### 3.3 signing_meaning 的决定逻辑

```mermaid
flowchart TD
    A(["signing_meaning(object, from, to)"]) --> B["transition_action(object, from, to)"]
    B --> C{"action 是什么？"}
    C -->|Sign| D["SigningMeaning::Approval"]
    C -->|Release| E["SigningMeaning::Release"]
    C -->|CloseRecord| F["SigningMeaning::Close"]
    C -->|其他| G["None"]
```

**图示来源**
- [workflow.rs:158-190](file://crates/qms-kernel/src/workflow.rs#L158-L190)

返回 `None` 表示该转移不需要人类签名，应由普通 transition 端点处理；返回 Some 时 `esign_record` 才接受密码重认证与签名。

#### 3.4 identity_guard 的反向禁令检查

`identity_guard(actor, object, action)` 先做所有权反向判断，再做通用 gate 授权：

| 情形 | 结果 |
| --- | --- |
| SourceOwned + Human | `Gate(HumanNotPermitted)` |
| QmsOwned + System | `Gate(SystemNotPermitted)` |
| 其它组合 | 调用 `authorize(actor, action)`，失败也包装为 `WorkflowError::Gate` |

这条规则保证了镜像类对象只能由系统账户写入，QMS 自身的管理对象不被系统后台绕过。

#### 3.5 check_create 的必填字段与 SourceBinding

`check_create` 的流程是：

1. `lookup(object)` 查注册表；未知对象返回 `UnknownObject`。
2. 找不到已实现工作流返回 `ObjectWorkflowNotImplemented`。
3. 执行 `identity_guard`。
4. 收集除 `status` 以外的空必填字段，返回 `RequiredFieldsMissing { fields }`。
5. 若是 `SourceOwned`，则要求 `source_system` 在注册的源系统列表中，并且不能为空；随后要求 `source_record_ref` 不为空；最后校验调用者确实被允许访问该 `source_system`。

#### 3.6 check_transition 的非法转移、签名守卫与业务 guard

转移校验的核心分支包括：

| 校验项 | 失败分支 |
| --- | --- |
| from/to 不在 states 或转移表中 | `IllegalTransition` |
| 所有权禁止主体 | `Gate(...)` |
| 高风险转移且缺少签名 | `GuardFailed("SIGNATURE_REQUIRED")` |
| ChangeControl APPROVED → EFFECTIVE | `change_effectiveness` |
| InspectionSpec EFFECTIVE → SUPERSEDED | `spec_supersede` |
| RiskItem ASSESSED → ACCEPTED | 检查 `acceptance_reason` |
| AuditCase REPORTED → CLOSED | `audit_closure` |
| TrainingRecord IN_PROGRESS → QUALIFIED | 检查 `assessment_ref` |

各业务 guard 的具体分支：

| guard | 可能失败原因 |
| --- | --- |
| `change_effectiveness` | 声明 `training_not_required` 却没有记录原因；没有 training 记录；training 仍有未完成项 |
| `spec_supersede` | 后继规格不存在；不是 effective；不属于同一 spec_no；与当前版本相同 |
| `audit_closure` | `findings` 不是数组；仍存在 open 的 finding |

`WorkflowError` 的 `code()` 提供了稳定的机器可读码，`message()` 提供面向操作的说明。

**章节来源**
- [workflow.rs:25-190](file://crates/qms-kernel/src/workflow.rs#L25-L190)
- [workflow.rs:201-435](file://crates/qms-kernel/src/workflow.rs#L201-L435)
- [routes/objects.rs:30-100](file://crates/qms-api/src/routes/objects.rs#L30-L100)
- [routes/objects.rs:640-780](file://crates/qms-api/src/routes/objects.rs#L640-L780)

### 4. command 前置条件校验

控制命令是「平台请求上游执行某个操作」的请求，因此必须在发出阶段和投递阶段都做严格的形参与语义校验。

#### 4.1 ControlCommand 字段

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `command_id` | String | 调用方的唯一命令 ID，防重复 |
| `target_source_system` | String | 目标源系统名称 |
| `target_ref` | String | 目标具体对象 |
| `target_version` | String | 做决策时所针对的版本，接收时必须比对 |
| `authorization` | `AuthorizationBasis` | 凭据类型与参考记录 |
| `deadline_at` | DateTime<Utc> | 超过后不再投递 |

`AuthorizationKind` 必须是 `"G3_SIGNATURE"`、`"POLICY"`、`"DELEGATION"`、`"HUMAN_DECISION"` 之一。

#### 4.2 validate_command 的校验链

```mermaid
flowchart TD
    Entry(["validate_command(command, issued_command_ids, now)"]) --> Id{"command_id 非空白 ?"}
    Id -->|否| E1["EmptyCommandId"]
    Id -->|是| Dup{"issued_command_ids 中有重复 ?"}
    Dup -->|是| E2["DuplicateCommandId"]
    Dup -->|是| Target{"target_system + target_ref 非空白 ?"}
    Target -->|否| E3["MissingTarget"]
    Target -->|是| Version{"target_version 非空白 ?"}
    Version -->|否| E4["MissingTargetVersion"]
    Version -->|是| Auth{"authorization.kind + reference 非空白 ?"}
    Auth -->|否| E5["MissingAuthorizationBasis"]
    Auth -->|是| Kind{"kind 在白名单内 ?"}
    Kind -->|否| E6["UnknownAuthorizationKind"]
    Kind -->|是| Past{"deadline_at > now ?"}
    Past -->|否| E7["DeadlineInPast"]
    Past -->|是| Ok(["Ok(()), 命令可发出"])
```

**图示来源**
- [command.rs:150-210](file://crates/qms-kernel/src/command.rs#L150-L210)

#### 4.3 assert_deliverable 与版本预条件

投递前只关心有效期：

- `assert_deliverable(command, now)` 委托给 `deadline_allows_delivery`。
- 若 `now > deadline_at`，返回 `Expired { deadline_at, now }`。

回执阶段用 `check_target_version` / `assert_target_version(expected, actual)` 比较：实际版本为空或与期望不一致时返回 `TargetVersionMismatch { expected, actual }`，使上游已完成升级的目标不会被陈旧命令误隔离。

#### 4.4 业务通道白名单

`SOURCE_DATABASE_SCHEMES` 列出了 12 种数据库 / 缓存直连方案：postgres、postgresql、mysql、mariadb、mssql、sqlserver、oracle、mongodb、redis、jdbc、odbc、file。

`assert_business_api_channel(channel)` 的行为：

1. 取 scheme，缺失时视为空。
2. scheme 为空、命中数据库列表或不是 `http` / `https`，直接返回 `DirectSourceDatabaseWrite`。
3. 运行时 worker 还会额外拒绝非 http 的方案，因为出站 worker 不支持 TLS 降级。

这条规则实现了平台的一个绝对约束：**永远不从外部渠道写入源系统的业务主库。**

**章节来源**
- [command.rs:16-251](file://crates/qms-kernel/src/command.rs#L16-L251)
- [outbox_worker.rs（API 层）:40-100](file://crates/qms-api/src/outbox_worker.rs#L40-L100)

### 5. 调用路径：从路由到出队

#### 5.1 objects.rs 中的 create / revise / transition

`create_record` 的顺序为：

1. `require_contract` → `parse_body` → 剥离保留键。
2. `ctx.authorize(create_action(&object_type))`。
3. `begin_tenant` 开启事务。
4. 可选 `linked_refs` 校验与 normalize。
5. `check_create(ctx.actor(), &object_type, &payload)` —— 失败则 rollback 并转成 API error。
6. dry_run 分支直接返回模拟结构。
7. INSERT `object_records` 初始状态 + `version = 1`。
8. `insert_revision(record_id, version=1, ..., reason="created")`。
9. `append_audit("OBJECT_RECORD_CREATED", category=QMS_OWNED/SOURCE)`。
10. `insert_outbox("qms.object_record.created", payload={object_type, record_id, status})`。
11. commit 并返回 `CREATED`。

`revise_record` 复用同样的模式，区别在于：先用 `IF-MATCH` 版本号头进行乐观锁校验，再把 `patch` merge 进 payload，然后 `check_create` 应用在合并后的 payload 上，最后 UPDATE 并 append 修订和审计日志。

`plan_transition` 负责准备 `from`、`to`、payload、linked_refs 与当前版本；`apply_transition` 负责 UPDATE 新版状态、写入修订、审计日志，以及投递 `qms.object_record.transitioned` 事件。`transition_record` 的执行顺序是：

1. `plan_transition` 读取 from 与目标 to。
2. `ctx.authorize(transition_action(&object_type, &from, &to))`。
3. `resolve_linked` 填充 `LinkedRecord`。
4. 构造 `TransitionRequest`，其中 `signature_present = false`。
5. `check_transition` —— 失败立即 rollback。
6. dry_run 分支返回 `planned_state`。
7. `apply_transition` 并提交。

`esign_record` 在 dry_run 之后追加密码校验、`SigningMeaning` 合法性校验，以及在带 to_state 的情况下强制要求 `signing_meaning` 与请求一致；`TransitionRequest.signature_present` 此时设为 `true`，使 `check_transition` 能通过签名守卫。

#### 5.2 routes/outbox.rs 中的 replay

`replay_outbox(message_id, reason)` 的决策过程如下：

```mermaid
flowchart TD
    Start(["replay_outbox(id, reason, dry_run)"]) --> Auth["Authorize IssueContainmentCommand on OUTBOX_MESSAGE"]
    Auth --> Load["SELECT * FROM outbox_messages WHERE tenant_id AND id"]
    Load --> Found{"找到 ?"}
    Found -->|否| NotFound["OUTBOX_MESSAGE_NOT_FOUND"]
    Found -->|是| Status{"status == PUBLISHED 或 published_at 有值 ?"}
    Status -->|是| Already["OUTBOX_ALREADY_PUBLISHED"]
    Status -->|否| Expiry{"status == EXPIRED ?"}
    Expiry -->|是| Expired["OUTBOX_EXPIRED"]
    Expiry -->|否| Attempts{"记录是 DEAD_LETTER ?"}
    Attempts -->|是| ZeroBudget["next_attempts = 0"]
    Attempts -->|否| PlusOne["next_attempts = attempts + 1"]
    ZeroBudget --> Dry{"dry_run ?"}
    PlusOne --> Dry
    Dry -->|是| Preview["返回 PENDING + next_attempts 预览"]
    Dry -->|否| Update["UPDATE attempts/status/last_error/clear claim"]
    Update --> ReplayAudit["append_audit OUTBOX_REPLAYED"]
```

**图示来源**
- [routes/outbox.rs:100-330](file://crates/qms-api/src/routes/outbox.rs#L100-L330)

关键点：死信 re-play 会把 attempts 重置为 0，从而获得一次全新的 5 次预算；普通未送达消息只是把 attempts + 1。Dry run 会清空 `last_error` 和 `dead_lettered_at`，但不提交事务。

#### 5.3 outbox_worker 运行环

```mermaid
sequenceDiagram
    participant Runner as "run_once"
    participantclaimer as "claim_next"
    participant Worker as "deliver / record_outcome"
    participant Kernel as "record_attempt"
    participant Policy as "outbox_worker.is_claimable + backoff"

    Runner->>claimer: "FOR UPDATE SKIP LOCKED LIMIT batch_size"
    claimer->>Policy: "is_claimable(state, claim, next_attempt_at, now)"
    Policy-->>claimer: "boolean"
    claimer->>claimer: "command_target(cloudevent)"
    claimer->>claimer: "UPDATE claimed_by/claimed_at/claim_expires_at"
    claimer-->>Runner: "ClaimedMessage"
    Runner->>Worker: "deliver"
    Worker->>Kernel: "record_attempt(current, attempts, 5, outcome)"
    Kernel-->>Worker: "DeliveryDecision"
    Worker->>Policy: "next_attempt_at(now, decision.attempts)"
    Worker->>Worker: "append_audit OUTBOX_DELIVERY_ATTEMPT"
```

**图示来源**
- [outbox_worker.rs（API 层）:240-480](file://crates/qms-api/src/outbox_worker.rs#L240-L480)

**章节来源**
- [routes/objects.rs:430-780](file://crates/qms-api/src/routes/objects.rs#L430-L780)
- [routes/objects.rs:780-990](file://crates/qms-api/src/routes/objects.rs#L780-L990)
- [routes/outbox.rs:100-330](file://crates/qms-api/src/routes/outbox.rs#L100-L330)
- [outbox_worker.rs（API 层）:240-480](file://crates/qms-api/src/outbox_worker.rs#L240-L480)

### 6. 数据库字段映射

#### 6.1 outbox_delivery.sql

第二次迁移为已有的 `outbox_messages` 补充死亡路径追踪：

| 列 | 作用 |
| --- | --- |
| `last_error` text | 最近一次失败时的 detail；成功后归空 |
| `dead_lettered_at` timestamptz | 进入死信的时间 |

#### 6.2 outbox_worker.sql

第三次迁移引入 claim 与退避索引：

| 列 | 作用 |
| --- | --- |
| `claimed_by` text | 当前持有 claim 的 worker_id |
| `claimed_at` timestamptz | claim 建立时间 |
| `claim_expires_at` timestamptz | 保护期结束时间 |
| `next_attempt_at` timestamptz | 退避到期时间 |

同时创建过滤索引：

```sql
CREATE INDEX IF NOT EXISTS idx_outbox_messages_claimable
    ON outbox_messages (tenant_id, created_at)
    WHERE status = 'PENDING';
```

SQL 查询中的两行判空 `claim_expires_at <= now()` 和 `next_attempt_at <= now()`，正是 `is_claimable` 在查询侧的精确复制，避免了在应用层重复做大量时间比较。

#### 6.3 control_command_preconditions.sql

第四次迁移补齐命令生命周期需要的元数据：

| 表 | 新增列 | 作用 |
| --- | --- | --- |
| `containment_actions` | `target_version text` | 发出命令时所针对的版本 |
| `containment_actions` | `authorization_basis jsonb` | `kind + reference` |
| `containment_acks` | `target_version text` | 回执中实际作用的版本 |
| `outbox_messages` | `expired_at timestamptz` | 何时因超时而停止投递 |

#### 6.4 outbox_messages 列到 Rust 字段的映射

| 数据库列 | Rust 字段 | 备注 |
| --- | --- | --- |
| `status` | `DeliveryState` | 由 `parse` 转换，无法解析退化为 `Pending` |
| `attempts` | `attempts: i32` | 每次 attempt 均 +1 |
| `max_attempts` | 常量 `DEFAULT_MAX_ATTEMPTS = 5` | 不存列 |
| `cloudevent` | `Value` | 被序列化成 JSON 后读写 |
| `published_at` | `Option<DateTime<Utc>>` | 第一次成功时写入 |
| `last_error` | `Option<String>` | failed 时写、success 时归空 |
| `dead_lettered_at` | `Option<DateTime<Utc>>` | dead letter 时写入 |
| `expired_at` | `Option<DateTime<Utc>>` | expired 时写入 |
| `claimed_by` | `Option<String>` | 释放 claim 时置 null |
| `claimed_at` | `Option<DateTime<Utc>>` | 同上 |
| `claim_expires_at` | `Option<DateTime<Utc>>` | 每次 claim 重新计算 |
| `next_attempt_at` | `Option<DateTime<Utc>>` | 仅失败且仍 pending 时写入 |

**章节来源**
- [20261205000004_outbox_delivery.sql:1-6](file://migrations/20261205000004_outbox_delivery.sql#L1-L6)
- [20261205000007_outbox_worker.sql:1-15](file://migrations/20261205000007_outbox_worker.sql#L1-L15)
- [20261206000021_control_command_preconditions.sql:1-18](file://migrations/20261206000021_control_command_preconditions.sql#L1-L18)
- [routes/outbox.rs:30-70](file://crates/qms-api/src/routes/outbox.rs#L30-L70)

## 依赖关系分析

四个内核模块的依赖方向是单向的，没有任何循环依赖。

```mermaid
graph LR
    outbox["outbox.rs<br/>状态与决策"]
    worker_policy["outbox_worker.rs<br/>策略"]
    command["command.rs<br/>命令校验"]
    workflow["workflow.rs<br/>对象编排"]

    workflow --> command
    workflow --> outbox
    worker_policy --> outbox
    worker_policy --> command
    outbox --> worker_policy
    command --> worker_policy

    worker_policy -.uses time types .-> chrono
    outbox -.uses time types .-> serde
```

**图示来源**
- [workflow.rs:18-24](file://crates/qms-kernel/src/workflow.rs#L18-L24)
- [outbox_worker.rs:8-12](file://crates/qms-kernel/src/outbox_worker.rs#L8-L12)
- [command.rs:12-15](file://crates/qms-kernel/src/command.rs#L12-L15)

跨 crate 调用关系总结如下：

| 调用方 | 被调用方 | 使用的符号 |
| --- | --- | --- |
| `qms-api::outbox_worker` | `qms_kernel::outbox` | `record_attempt`、`DeliveryOutcome`、`DeliveryState`、`DEFAULT_MAX_ATTEMPTS` |
| `qms-api::outbox_worker` | `qms_kernel::outbox_worker` | `command_target`、`is_claimable`、`lease_deadline`、`next_attempt_at`、`DEFAULT_LEASE_SECONDS` |
| `qms-api::outbox_worker` | `qms_kernel::command` | `assert_business_api_channel`、`deadline_allows_delivery` |
| `qms-api::routes::objects` | `qms_kernel::workflow` | `check_create`、`check_transition`、`create_action`、`ownership`、`signing_meaning`、`transition_action` |
| `qms-api::db` | 内核序列化模型 | `CloudEvent Value` 作为 `cloudevent` JSON 列 |

**章节来源**
- [outbox_worker.rs（API 层）:24-36](file://crates/qms-api/src/outbox_worker.rs#L24-L36)
- [routes/objects.rs:14-28](file://crates/qms-api/src/routes/objects.rs#L14-L28)

## 性能与可靠性考量

- **claim + skip locked + FOR UPDATE**：`claim_next` 在同一事务内 SELECT 锁定、UPDATE 落盘 claim，再提交事务后才开始网络请求。这样崩溃 worker 只会留下一个即将过期的 claim，另一 worker 可以在保护期结束后接手。
- **claim 早于网络 I/O**：因为 claim 已经提交，另一个实例不会重复投递同一条命令；即使网络超时导致 worker 以为失败，也不会产生重复调用，幂等性由 `Idempotency-Key` 保证。
- **退避抑制热点重试**：`next_attempt_at` 配合 `WHERE next_attempt_at IS NULL OR next_attempt_at <= now()` 让失败的命令按指数退避调度，而不是一直轮询。
- **批量拉取**：`batch_size` 默认 10，每个周期最多处理 10 条；当本轮没有 claim 时进入睡眠，而不是忙轮询。
- **连接关闭**：手工实现的 HTTP/1.1 POST 主动发送 `Connection: close`，不借用连接池，避免因底层 socket 长时间空闲导致的半开连接。
- **`last_error` 只写失败**：成功投递时通过 CASE WHEN 置空上次错误，使运营界面始终能看到最后一次异常原因。
- **迁移的幂等性**：全部 `ALTER TABLE ... ADD COLUMN IF NOT EXISTS`，可重复执行而不破坏数据。
- **`DEFAULT_MAX_ATTEMPTS` 集中一处**：所有状态切换都引用同一个常量，避免迁移策略与应用代码不同步。

[本节为通用指导，无需特定源码来源]

## 故障排查指南

| 现象 | 可能原因 | 建议处置 |
| --- | --- | --- |
| 投递后记录仍在 `PENDING` | 网络断开、连接超时、远端拒绝解析 | 查看 `last_error`；`run_once` 中 `failed` 会自动安排 `next_attempt_at` |
| 记录停留在 `DEAD_LETTER` | 连续 5 次失败 | 授权人员调用 `/api/v1/outbox/{id}/replay`，获得 0 起点的新预算；失败会收到 `OUTBOX_DEAD_LETTERED` |
| 记录停留在 `EXPIRED` | 命令超过 `deadline_at` | 不允许 re-play，必须发出新命令；replay 返回 `OUTBOX_EXPIRED` |
| 提示 `OUTBOX_ALREADY_PUBLISHED` | 曾有一次 2xx 响应 | 不要再投递，改用 new call；重试无意义 |
| 提示 `ILLEGAL_TRANSITION` | from/to 不在注册表或转移表 | 先通过 `/api/v1/objects` 契约接口确认允许的目标状态 |
| 提示 `REQUIRED_FIELDS_MISSING` | create 缺少必填字段 | API 返回字段清单，补全后重试 |
| 提示 `SIGNATURE_REQUIRED` | 高风险转移但没有电子签名 | 使用 `esign_record` 端点；普通 transition 端点无法满足 |
| 提示 `COMMAND_SOURCE_DATABASE_WRITE_REFUSED` | channel scheme 命中数据库黑名单 | 改为 HTTP 业务 API，不要直连源数据库 |
| 提示 `TARGET_VERSION_MISMATCH` | 回执版本与发出命令不一致 | 上游已经完成升级；下发新命令重新捕获当前版本 |
| 提示 `COMMAND_AUTHORIZATION_KIND_UNKNOWN` | authorization.kind 不在已知集合 | 从 `G3_SIGNATURE`、`POLICY`、`DELEGATION`、`HUMAN_DECISION` 中选择 |

调试时优先按以下顺序观察 outbox 行：

1. `status` 决定能否被认领。
2. `claimed_by` 和 `claim_expires_at` 决定当前是否有活跃 worker。
3. `next_attempt_at` 决定退避是否结束。
4. `last_error` 给出最近一次失败细节。
5. `dead_lettered_at` / `expired_at` 区分两种不可自动恢复终态。
6. `published_at` 确认是否曾经成功。

**章节来源**
- [routes/outbox.rs:60-120](file://crates/qms-api/src/routes/outbox.rs#L60-L120)
- [outbox_worker.rs（API 层）:380-480](file://crates/qms-api/src/outbox_worker.rs#L380-L480)
- [command.rs:70-210](file://crates/qms-kernel/src/command.rs#L70-L210)

## 结论

这四个模块以极小的内核实现承担了整个出站路径的安全承诺：`outbox` 用一次 `record_attempt` 定义了可预测的生命周期，`outbox_worker` 用 lease、backoff 与 `next_attempt_at` 把退化和崩溃从随机错误变成可观测状态，`workflow` 通过所有权白名单与高风险转移表把“谁能改什么”变成编译期可读的数据结构，而 `command` 通过版本预条件和通道白名单切断了平台直接改写源主数据的所有可能路径。

实践中最容易出现的误解是把 `PUBLISHED` 当成业务生效信号。正确的理解应当是：**出站调用成功只代表「我们发出了消息」，而「库存是否真的被隔离」要等到源系统回执中的 `target_version` 匹配才能成立**。在这两个环节之间，`PENDING`、`DEAD_LETTER` 与 `EXPIRED` 才是系统真实的确定性视图。