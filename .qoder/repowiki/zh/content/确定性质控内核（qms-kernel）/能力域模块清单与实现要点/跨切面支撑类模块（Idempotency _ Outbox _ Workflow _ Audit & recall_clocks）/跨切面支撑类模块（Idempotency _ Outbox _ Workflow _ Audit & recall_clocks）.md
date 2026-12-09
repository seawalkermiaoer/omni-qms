# 跨切面支撑类模块（Idempotency / Outbox / Workflow / Audit & recall_clocks）

<cite>
**本文档引用的文件**   
- [qms-kernel lib.rs](file://crates/qms-kernel/src/lib.rs)
- [idempotency.rs](file://crates/qms-kernel/src/idempotency.rs)
- [canonical.rs](file://crates/qms-kernel/src/canonical.rs)
- [outbox.rs](file://crates/qms-kernel/src/outbox.rs)
- [outbox_worker.rs](file://crates/qms-kernel/src/outbox_worker.rs)
- [workflow.rs](file://crates/qms-kernel/src/workflow.rs)
- [gate.rs](file://crates/qms-kernel/src/gate.rs)
- [signature.rs](file://crates/qms-kernel/src/signature.rs)
- [closure.rs](file://crates/qms-kernel/src/closure.rs)
- [fsm.rs](file://crates/qms-kernel/src/fsm.rs)
- [audit.rs](file://crates/qms-kernel/src/audit.rs)
- [recall_clocks.rs](file://crates/qms-kernel/src/recall_clocks.rs)
- [traits.rs](file://crates/qms-kernel/src/traits.rs)
- [schema.rs](file://crates/qms-kernel/src/schema.rs)
- [command.rs](file://crates/qms-kernel/src/command.rs)
- [routes/outbox.rs](file://crates/qms-api/src/routes/outbox.rs)
- [routes/audit.rs](file://crates/qms-api/src/routes/audit.rs)
- [outbox_delivery.sql](file://migrations/20261205000004_outbox_delivery.sql)
- [outbox_worker.sql](file://migrations/20261205000007_outbox_worker.sql)
- [recall_statutory.sql](file://migrations/20261205000006_recall_statutory.sql)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能与正确性考虑](#性能与正确性考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 引言

qms-kernel 是 OMNI-QMS 的确定性规则内核。它不直接做 I/O，而是把权限、状态机变更、审计链完整性、召回时钟和出站投递等关键决策实现为可纯测试的函数。本专题聚焦以下跨切面支撑模块：

| 模块 | 主要职责 | 典型调用方 |
|---|---|---|
| `canonical` | 确定性 JSON 规范形式与 SM3 哈希 | `audit`、`idempotency`、`signature`、`schema` |
| `traits` + `schema` | 受控的 JSON Schema 子集校验与 Trait 元数据 | `traits.rs` 内部注册表 |
| `gate` | G0 至 G3 授权门与 Actor、代理委托模型 | `workflow`、`fsm`、API 鉴权层 |
| `signature` | 人类签名语义与不可由 Agent 构造的人签数据 | `workflow` |
| `fsm` + `gate` + `closure` | QualityEvent 状态机、前置守卫与关闭阻塞项 | `fsm.rs` |
| `workflow` | 业务对象创建工作流、转换策略及高风行为判断 | API 路由层 |
| `command` | 控制命令字段校验、授权类型白名单与交付期限检查 | 出站投递与控制命令路径 |
| `idempotency` | HTTP 幂等键指纹 | API 幂等键计算 |
| `outbox` + `outbox_worker` | 有限重试、死信与过期；租约与退避出队 | `routes/outbox.rs`、`qms-outbox-worker` |
| `audit` | 租户级 SM3 审计链追加与顺序验真 | `routes/audit.rs`、Auto-OQ 自检 |
| `recall_clocks` | 法定召回时钟快照与过期判定 | 召回业务路由与 Auto-OQ 自检 |

## 项目结构

从仓库视角看，qms-kernel 位于 `crates/qms-kernel/src`，对外通过 `lib.rs` 暴露公共能力，尤其是规范化与 SM3 输出工具。qms-api 中的 `routes/outbox.rs` 与 `routes/audit.rs` 负责把数据库行转为 HTTP JSON，并调用 kernel 的业务规则。迁移文件则提供出站消息、工作器租约、召回法定时间戳等存储基础。

```mermaid
graph TB
    api["qms-api 路由"]
    outbox_route["出站可见性与重放<br/>routes/outbox.rs"]
    audit_route["审计列表与链验证<br/>routes/audit.rs"]
    kernel["qms-kernel 内核"]
    canon["canonical<br/>JSON 规范形式与 SM3"]
    schema_mod["schema<br/>严格 JSON Schema 子集校验"]
    traits_mod["traits<br/>Trait 注册与负载校验"]
    gate_mod["gate<br/>Actor、Gate 与 Denial"]
    sig_mod["signature<br/>人类签名语义"]
    closure_mod["closure<br/>关闭阻塞项"]
    fsm_mod["fsm<br/>QualityEvent 状态机"]
    workflow_mod["workflow<br/>对象创建与转换"]
    command_mod["command<br/>控制命令前置校验"]
    idem_mod["idempotency<br/>幂等指纹"]
    outbox_mod["outbox<br/>投递生命周期"]
    worker_mod["outbox_worker<br/>出队、租约与退避"]
    audit_mod["audit<br/>SM3 审计链"]
    recall_mod["recall_clocks<br/>法定召回时钟"]
    db_outbox[("outbox_messages")]
    db_audit[("audit_records")]
    db_recall[("recalls")]

    api --> outbox_route
    api --> audit_route
    outbox_route --> outbox_mod
    outbox_route --> worker_mod
    audit_route --> audit_mod
    audit_route --> canon
    workflow_mod --> gate_mod
    workflow_mod --> sig_mod
    workflow_mod --> closure_mod
    fsm_mod --> gate_mod
    fsm_mod --> closure_mod
    command_mod --> db_outbox
    outbox_mod --> db_outbox
    worker_mod --> outbox_mod
    audit_mod --> canon
    recall_mod --> db_recall
    schema_mod --> traits_mod
    canon --> idem_mod
```

**图表来源**

- [qms-kernel lib.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)
- [routes/outbox.rs:1-100](file://crates/qms-api/src/routes/outbox.rs#L1-L100)
- [routes/audit.rs:1-80](file://crates/qms-api/src/routes/audit.rs#L1-L80)
- [outbox.rs:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)
- [audit.rs:1-70](file://crates/qms-kernel/src/audit.rs#L1-L70)

**小节来源**

- [qms-kernel lib.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)
- [outbox_delivery.sql:1-6](file://migrations/20261205000004_outbox_delivery.sql#L1-L6)
- [outbox_worker.sql:1-15](file://migrations/20261205000007_outbox_worker.sql#L1-L15)

## 核心组件

本节给出跨切面模块的核心数据结构、对外函数、输入输出语义、失败分支以及错误类型。

### canonical：确定性 JSON 与 SM3 摘要

`canonical.rs` 提供三个关键能力：

| 符号 | 输入 | 输出 | 失败 |
|---|---|---|---|
| `to_hex` | 字节切片 | 小写十六进制字符串 | 无 |
| `sm3_hex` | 字节切片 | 长度为 64 的小写十六进制 SM3 摘要 | 无 |
| `canonicalize` | JSON Value | 按键排序、无多余空白且拒绝浮点数的 JSON 文本 | `CanonicalError::FloatNotSupported` 或 `UnsupportedNumber` |
| `digest_value` | JSON Value | 该值的 SM3 十六进制摘要 | 同上 |

核心约束包括：

1. 对象键按字节排序。
2. 数组保持插入顺序。
3. 整数以 `to_string()` 渲染，保证 PostgreSQL JSONB 往返结果一致。
4. `f64` 被显式拒绝，因为 JSONB 不会保留浮点数字面值。
5. 所有错误携带当前 `path`，便于定位问题节点。

**小节来源**

- [canonical.rs:1-142](file://crates/qms-kernel/src/canonical.rs#L1-L142)

### idempotency：HTTP 幂等指纹

`fingerprint(method, path, body)` 将方法、路径与请求体原字节拼接，再以换行符分隔后送入 SM3。这使得相同幂等键配上不同请求体会被识别为不同指纹，避免“用旧键覆盖新业务”的重放风险。返回值为 SM3 十六进制字符串。

失败方面，该函数本身返回 `String`，真正的错误来自底层 `canonical::sm3_hex` 使用的密码学过程，而此实现不产生业务错误分支。

**小节来源**

- [idempotency.rs:1-18](file://crates/qms-kernel/src/idempotency.rs#L1-L18)
- [canonical.rs:1-142](file://crates/qms-kernel/src/canonical.rs#L1-L142)

### outbox：投递生命周期与决策函数

投递状态枚举包括 `Pending`、`Published`、`DeadLetter`、`Expired`，对应字符串常量 `PENDING`、`PUBLISHED`、`DEAD_LETTER`、`EXPIRED`。尝试结果分为 `Delivered`、`Failed`、`Expired`。

`record_attempt(current, attempts, max_attempts, outcome)` 的规则如下：

| 当前状态 | 下一结果 | 尝试数 | 最终状态 |
|---|---|---|---|
| 任何非 `Pending` | 任意 | 不变 | 报错 |
| `Published` | — | — | `AlreadyDelivered` |
| `DeadLetter` | — | — | `DeadLettered` |
| `Expired` | — | — | `Expired` |
| `Pending` | `Delivered` | 递增 | `Published` |
| `Pending` | `Expired` | 递增 | `Expired` |
| `Pending` | `Failed` 且未达到上限 | 递增 | `Pending` |
| `Pending` | `Failed` 且达到或超过上限 | 递增 | `DeadLetter` |

默认最大尝试数为 5，若 `max_attempts < 1` 则直接返回 `InvalidMaxAttempts`。

**小节来源**

- [outbox.rs:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)

### outbox_worker：出队不等于已生效

出站工作器的关键语义是：**工作器成功领取并处理一次消息，不代表目标系统已成功执行业务命令**。因此模块只管理出队的条件、租约边界和退避时间，真正的生效由下游连接器回报决定。

| 符号 | 参数 | 语义 | 返回值 |
|---|---|---|---|
| `lease_deadline` | `now`、租约秒数 | 当前时间加上至少 1 秒的保护窗口 | 租约到期时间 |
| `is_claimable` | 状态、租约结束时间、下次尝试时间、当前时间 | 必须是 `Pending`、租约已过期或未持租、下次尝试已到达 | `bool` |
| `backoff_seconds` | 当前尝试次数 | 指数退避，范围限制在 `[1, MAX_BACKOFF_SECONDS]` | 秒数 |
| `next_attempt_at` | 当前时间与尝试次数 | 本次失败后的下次执行时间 | UTC 时间点 |
| `command_target` | CloudEvent 值 | 提取 `data.target_source_system` | `Option<String>` |

**出队≠已生效的三条证据：**

1. `OutboxOutcome` 允许 `Expired`，说明命令可能在交付时已过期的边界附近。
2. `OutboxDeliveryState` 存在显式的 `Expired` 终态，使过期的命令不会被自动再次出队。
3. `OutboxWorker::command_target` 仅对命令提取 `target_source_system`；平台通知若无目标则不被工作器认领。

**小节来源**

- [outbox_worker.rs:1-58](file://crates/qms-kernel/src/outbox_worker.rs#L1-L58)
- [outbox.rs:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)

### workflow：组合 gate、signature、closure 与_fsm_

`workflow.rs` 不负责底层状态机定义，而是把对象契约、所有权、门禁与业务守卫组合成统一的创建与转换决策。

核心数据结构：

| 结构 | 作用 |
|---|---|
| `Ownership` | 区分 QMS 自建记录与源系统镜像记录 |
| `LinkedRecord` | 业务守卫需要查看的关联对象快照 |
| `TransitionRequest` | 描述待执行的对象、转换前状态、目标状态、原因、负载、关联对象及签名是否已提供 |
| `WorkflowError` | 未知对象、未实现工作流、非法转换、必填字段缺失、源绑定要求、业务守卫失败或门禁拒绝 |

对外函数及其语义：

| 函数 | 输入 | 输出 | 失败分支 |
|---|---|---|---|
| `ownership` | 对象名 | `QmsOwned` 或 `SourceOwned` | 无 |
| `create_action` | 对象名 | 写入所需 `Action` | 无 |
| `transition_action` | 对象名、前后状态 | 转换所需动作；高风行为映射为 `Sign`、`Release`、`CloseRecord` | 无 |
| `signing_meaning` | 对象名、前后状态 | 是否需要人签及签字含义 | 非高风险时无需签名 |
| `check_create` | Actor、对象名、JSON 负载 | 成功或 `WorkflowError` | 必填字段缺失、源绑定校验失败、Agent 误用 |
| `check_transition` | Actor、`TransitionRequest` | 成功或 `WorkflowError` | 状态不在契约中、身份不合法、缺少人签、业务守卫失败 |

它依赖：

- `gate::authorize` 做最终权限放行。
- `signature::SigningMeaning` 把 `Sign`、`Release`、`CloseRecord` 转换为审批、发布、关闭等人类意图。
- `gate::Denial` 通过 `WorkflowError::Gate` 向 API 层返回可映射的错误码。
- `objects::ObjectContract` 提供状态、转换与必填字段声明。

**小节来源**

- [workflow.rs:1-100](file://crates/qms-kernel/src/workflow.rs#L1-L100)
- [workflow.rs:201-435](file://crates/qms-kernel/src/workflow.rs#L201-L435)
- [gate.rs:1-200](file://crates/qms-kernel/src/gate.rs#L1-L200)
- [signature.rs:1-68](file://crates/qms-kernel/src/signature.rs#L1-L68)

### fsm：QualityEvent 状态机与守卫

`fsm.rs` 定义 `EventState` 枚举及 `Guard` 集合，并用静态规则表驱动转换判定。它把 `Gate` 放在守卫之前校验，这样即使业务守卫满足，Agent 也不能进入需要人类授权的转换。

| 组件 | 内容 |
|---|---|
| `EventState` | AI 草稿、开放、围堵进行中、调查、CAPA 进行中、有效性审查、关闭、取消 |
| `Guard` | 无守卫、无未完成围堵、已记录 CAPA 有效性、关闭就绪、草案接受 |
| `TransitionContext` | 汇总围堵计数、CAPA 有效性、有效性审查完成情况及关闭阻塞项 |
| `check_transition` | 先查门禁，再检查守卫和业务前提 |
| `FsmError` | 非法转换、守卫失败或门禁拒绝 |

重要分支：

- 从 AI 草稿开放需要 `DraftAcceptance` 守卫。
- 开放到调查可直接允许，适合自动化流水线。
- 从调查中进入 CAPA 进度不需要额外守卫。
- 从 CAPA 进入有效性审查需要已记录 CAPA 有效性。
- 从有效性审查关闭需要关闭就绪；关闭动作要求更严格的门禁语义。

```mermaid
stateDiagram-v2
    [*] --> AiDrafted
    AiDrafted --> Open : "草案接受"
    AiDrafted --> Cancelled : "不接受并取消"
    Open --> ContainmentInProgress : "实施围堵"
    Open --> Investigation : "开始调查"
    Open --> Cancelled : "取消"
    ContainmentInProgress --> Investigation : "无待处理围堵"
    ContainmentInProgress --> Cancelled : "取消"
    Investigation --> CapaInProgress : "启动 CAPA"
    Investigation --> Cancelled : "取消"
    CapaInProgress --> EffectivenessReview : "记录有效性"
    CapaInProgress --> Investigation : "重新调查"
    EffectivenessReview --> Closed : "关闭就绪"
    EffectivenessReview --> Investigation : "继续调查"
    EffectivenessReview --> Cancelled : "取消"
```

**图表来源**

- [fsm.rs:1-200](file://crates/qms-kernel/src/fsm.rs#L1-L200)

**小节来源**

- [fsm.rs:1-200](file://crates/qms-kernel/src/fsm.rs#L1-L200)

### closure：关闭阻塞项

`closure.rs` 不是独立的状态机，而是回答一个问题：一个事件是否已经准备好关闭？

| 输入字段 | 语义 |
|---|---|
| `tests` | 必需测试项及状态 |
| `evidence` | 每个证据的采集时间、最大可接受年龄与是否必需 |
| `containment` | 围堵动作、持有原因及当前状态 |
| `capa` | CAPA 是否存在且有效 |
| `effectiveness_reviewed` | 有效性审查是否已完成 |
| `source_sync` | 依赖源系统的同步健康情况 |
| `as_of` | 评估基准时间 |

`ClosureBlocker` 会把缺失测试、异常测试、未审测试、过期测试、过期证据、未解除围堵、CAPA 无效、有效性审查缺失、源数据从未同步或不同步、合同未就绪等问题统一编码为机器可读码。

关键规则包括：

- 释放一个围堵不得释放其他独立围堵。
- 必需测试必须正常或通过评审。
- 证据必须在 `as_of` 前的可接受寿命内。
- 未完成的源同步或证据老化会阻止关闭。

**小节来源**

- [closure.rs:1-200](file://crates/qms-kernel/src/closure.rs#L1-L200)

### signature：人类签名语义

`Signature` 由 `Signature::human` 构造，强制使用 `SIGNER_KIND_HUMAN`。外部传入非人类标识无法构造合法的电子签名对象。

`SigningMeaning` 支持 `Review`、`Approval`、`Close`、`Release`、`Effectiveness`。它把业务动作翻译为“我要确认什么”的人类意图，使 API、审计与 UI 能一致解释同一份签名。

**小节来源**

- [signature.rs:1-68](file://crates/qms-kernel/src/signature.rs#L1-L68)

### command：控制命令的前置条件校验

控制命令是平台对源系统发出“扣留库存、停机或冻结批次”的业务请求。模块保证这类请求携带唯一 ID、目标系统、目标引用、目标版本、授权基础和截止时间。

| 函数 | 输入 | 输出 | 错误类型 |
|---|---|---|---|
| `validate_command` | 命令、历史命令 ID 集合、现在时间 | 成功或 `CommandError` | 空命令 ID、重复 ID、缺目标、缺目标版本、缺授权基础、授权类型未知、截止日期早于签发时刻 |
| `assert_deliverable` | 命令、现在时间 | 成功或 `CommandError` | `Expired` |
| `deadline_allows_delivery` | 截止时间、现在时间 | 成功或 `CommandError` | `Expired` |
| `check_target_version` | 命令与实际版本 | 成功或 `CommandError` | `TargetVersionMismatch` |
| `assert_business_api_channel` | 目标通道 | 成功或 `CommandError` | 直写数据库或不受协议 |

允许的授权类型为 `G3_SIGNATURE`、`POLICY`、`DELEGATION`、`HUMAN_DECISION`。如果当前时间已超过 `deadline_at`，则不能签发过期命令；若在交付时机仍超时，则标记命令已过期并由出站模块放入 `Expired` 分支。

```mermaid
flowchart TD
    Start(["签发或交付命令"]) --> IdCheck["检查命令 ID 非空"]
    IdCheck --> Duplicate{"是否与已有命令重复"}
    Duplicate -->|是| DuplicateErr["返回重复命令 ID 错误"]
    Duplicate -->|否| TargetCheck["检查目标系统和目标引用"]
    TargetCheck --> VersionCheck["检查目标版本"]
    VersionCheck --> AuthCheck["检查授权基础类型是否在白名单"]
    AuthCheck --> DeadlineIssue{"签发时截止日期是否已过期"}
    DeadlineIssue -->|是| PastDeadline["返回截止日期早于签发时刻错误"]
    DeadlineIssue -->|否| DeliverCheck["交付时检查是否已过期"]
    DeliverCheck --> Expired{"是否超过截止时间"}
    Expired -->|是| ExpiredErr["返回命令已过期错误"]
    Expired -->|否| VersionAtRecv["接收回执时核对目标版本"]
    VersionAtRecv --> ChannelCheck["禁止直写源系统数据库"]
    ChannelCheck --> End(["放行或拒绝"])
    DuplicateErr --> End
    PastDeadline --> End
    ExpiredErr --> End
```

**图表来源**

- [command.rs:1-200](file://crates/qms-kernel/src/command.rs#L1-L200)
- [command.rs:201-251](file://crates/qms-kernel/src/command.rs#L201-L251)

**小节来源**

- [command.rs:1-251](file://crates/qms-kernel/src/command.rs#L1-L251)

### schema：严格闭合的 JSON Schema 校验器

`schemarender.rs` 实现了“失败即编译错误”的 JSON Schema 子集。支持的关键词包括类型、必填、属性、附加属性、数组约束、枚举、常量、数值范围、字符串长度、`uuid`、`date-time`、`date` 格式、`$defs` 局部引用、`oneOf`、`anyOf`、`allOf`。未被列入白名单的关键词如 `pattern`、`not`、`if/then/else`、`multipleOf` 会在编译期报错。

| 符号 | 输入 | 输出 | 失败 |
|---|---|---|---|
| `Schema::compile` | JSON 模式 | 已编译 `Schema` | `SchemaError` |
| `Schema::root` | 无 | 原始模式值 | 无 |
| `Schema::validate` | JSON 实例 | 成功或问题列表 | `Vec<ValidationIssue>` |

这个模块为 `traits.rs` 提供了统一的基础验证原语，也让未来扩展 Trait 负载时可集中复用相同的严格模式。

**小节来源**

- [schema.rs:1-200](file://crates/qms-kernel/src/schema.rs#L1-L200)

### traits：版本化 Trait 负载注册

`traits.rs` 把 Trait 名称、版本、语义、审计义务、索引预算、作用域和 JSON 模式集中注册。目前已注册的食物场景 Trait：

- `food.temperature_excursion`
- `food.inspection_result`

对外函数：

| 符号 | 输入 | 输出 | 失败 |
|---|---|---|---|
| `trait_definition` | Trait 名称 | 可选的 TraitDefinition | 不存在则返回 None |
| `validate_trait_payload` | Trait 名称、JSON 负载 | 成功或 `TraitError` | `UnknownTrait` 或 `Invalid` |

错误语义稳定：

| 错误 | code | message 语义 |
|---|---|---|
| `TraitError::UnknownTrait` | `TRAIT_NOT_FOUND` | 注册的 Trait 中找不到该名称 |
| `TraitError::Invalid` | `TRAIT_PAYLOAD_INVALID` | 负载校验失败并附带所有 `ValidationIssue` |

**小节来源**

- [traits.rs:1-165](file://crates/qms-kernel/src/traits.rs#L1-L165)
- [schema.rs:1-200](file://crates/qms-kernel/src/schema.rs#L1-L200)

### audit：SM3 审计链追加与验真

审计记录包含租户、序列号、发生时间、执行者、动作、类别、对象上下文、请求与相关性 ID、规范化负载，以及 `prev_hash` 与 `record_hash`。

核心流程：

1. `genesis_hash(tenant_id)` 为租户生成起点摘要。
2. `AuditRecord::new(...)` 使用 `prev_hash` 构建记录，并通过 `recompute_hash` 计算 `record_hash`。
3. 哈希输入是 `prev_hash` 加上一条键排序、无浮动浮点的标准化表单。
4. `verify_chain(tenant_id, records)` 从第一条记录起依次校验序列号连续性、`prev_hash` 衔接以及各记录的 `record_hash`。

返回的 `ChainVerification` 包含：

| 字段 | 含义 |
|---|---|
| `valid` | 整条链是否完整 |
| `checked` | 已检查的记录数量 |
| `broken_at_seq` | 首次发现断裂的位置 |
| `reason` | 具体断裂原因 |

需要注意：审计链检测的是“已记录条目后续被不同步地修改”，并不证明数据来源本身绝对正确，也不抵抗特权攻击者重写整个链；这一点通过常量 `AUDIT_LIMITATION_NOTE` 对外公开。

```mermaid
sequenceDiagram
    participant Writer as "写入端"
    participant Chain as "AuditRecord"
    participant Canon as "canonical"
    participant Verifier as "verify_chain"
    participant Api as "审计验证接口"

    Writer->>Chain: "携带 prev_hash 创建新记录"
    Chain->>Canon: "规范化字段"
    Canon-->>Chain: "确定性 JSON 文本"
    Chain->>Chain: "recompute_hash() 计算 record_hash"
    Api->>Verifier: "读取链条并按 seq 顺序验证"
    Verifier->>Chain: "校验 seq 连续性"
    Verifier->>Chain: "校验 prev_hash 链接"
    Verifier->>Chain: "重新计算并比对 record_hash"
    Verifier-->>Api: "ChainVerification"
```

**图表来源**

- [audit.rs:1-182](file://crates/qms-kernel/src/audit.rs#L1-L182)
- [canonical.rs:1-142](file://crates/qms-kernel/src/canonical.rs#L1-L142)

**小节来源**

- [audit.rs:1-182](file://crates/qms-kernel/src/audit.rs#L1-L182)

### recall_clocks：时钟快照与过期判定

召回时钟由 `StatutoryMilestones` 表达，记录以下里程碑：

- `risk_known_at`：已知风险的时间
- `started_at`：规定启动步骤完成时间
- `plan_reported_at`：召回计划上报时间
- `completed_at`：召回完成时间
- `summary_reported_at`：总结报告提交时间
- `last_progress_report_at`：最近进度报告时间
- `progress_report_exempt`：是否豁免进度报告
- `extension_regulator_ref`、`extension_until`：监管机构延期登记
- `sold_to_consumers`、`notification_sufficient`、`notification_failed_at`：通知相关事实

`RecallLevel` 决定三种法定时限：

| 级别 | 启动小时 | 完成天数 | 进度报告间隔天 | 可能豁免进度报告 |
|---|---|---|---|---|
| Level1 | 24 | 10 | 1 | 否 |
| Level2 | 36 | 20 | 5 | 是 |
| Level3 | 48 | 30 | 10 | 是 |

公共摘要报告的法定截止时间为召回完成后 5 天。

`assess(level, milestones, now)` 产出 `ClockAssessment`，其中包含每条发现、是否需要公开通知、以及整体是否逾期。常见发现包括：

- `START_OVERDUE`：启动步骤超过法定窗口。
- `START_PENDING`：启动步骤仍然开放。
- `COMPLETION_OVERDUE`、`COMPLETION_PENDING`：完成时限评估。
- `EXTENSION_NOT_APPROVED`：声称延长期但监管参考未获批准。
- `SUMMARY_REPORT_OVERDUE`、`SUMMARY_REPORT_PENDING`：总结报告时效。
- `PROGRESS_REPORT_MISSING`、`PROGRESS_REPORT_OVERDUE`、`PROGRESS_EXEMPTION_NOT_ALLOWED`：进度报告问题。
- `NOTIFICATION_FAILED`：通知失败。
- `PUBLIC_NOTICE_REQUIRED`：未能免除公开通知。

`may_claim_no_public_notice` 只有在“未销售给消费者”“认为通知充分”且“没有失败通知”时才允许免除公开通知，默认保守。

**小节来源**

- [recall_clocks.rs:1-200](file://crates/qms-kernel/src/recall_clocks.rs#L1-L200)
- [recall_clocks.rs:201-297](file://crates/qms-kernel/src/recall_clocks.rs#L201-L297)

## 架构总览

跨切面依赖方向应遵守“基础设施向下依赖，业务规则向上消费”的原则。`canonical`、`schema`、`traits`、`gate`、`signature` 属于低层原语；`fsm`、`closure`、`workflow`、`command`、`outbox`、`outbox_worker`、`audit`、`recall_clocks`、`idempotency` 在其之上组装策略。

```mermaid
graph LR
    canonical["canonical"]
    schema["schema"]
    traits["traits"]
    gate["gate"]
    signature["signature"]
    closure["closure"]
    fsm["fsm"]
    command["command"]
    workflow["workflow"]
    idem["idempotency"]
    outbox["outbox"]
    worker["outbox_worker"]
    audit["audit"]
    recall["recall_clocks"]

    canonical --> idem
    canonical --> audit
    canonical --> traits
    schema --> traits
    traits --> canonical
    schema --> traits
    gate --> fsm
    gate --> workflow
    signature --> workflow
    closure --> fsm
    closure --> workflow
    workflow --> gate
    workflow --> signature
    workflow --> closure
    workflow --> objects
    idem --> api_route
    outbox --> api_route
    outbox_worker --> api_route
    audit --> api_route
    recall --> api_route
```

**图表来源**

- [lib.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)
- [workflow.rs:1-100](file://crates/qms-kernel/src/workflow.rs#L1-L100)
- [fsm.rs:1-40](file://crates/qms-kernel/src/fsm.rs#L1-L40)
- [audit.rs:1-25](file://crates/qms-kernel/src/audit.rs#L1-L25)
- [traits.rs:1-40](file://crates/qms-kernel/src/traits.rs#L1-L40)

为避免循环依赖，建议遵循以下边界：

1. `canonical` 不得依赖业务模块。
2. `gate` 只依赖 uuid、chrono 与序列化原语。
3. `workflow` 可以依赖 `gate`、`signature`、`closure` 和对象契约，但不反过来依赖 `outbox`、`audit` 或 `recall`。
4. `fsm` 可以依赖 `gate` 和 `closure`，不应依赖高层 API 路由。
5. `outbox` 与 `outbox_worker` 只共享投递策略，不要反向依赖 `workflow`。
6. `audit` 仅依赖 `canonical`，不依赖业务流程。
7. `recall_clocks` 仅依赖时间原语，不依赖审计或出站模块。
8. `command` 只负责控制命令的前置校验与协议安全。
9. `traits` 依赖 `schema`，不再依赖工作流或权限。

**小节来源**

- [lib.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)
- [schema.rs:1-200](file://crates/qms-kernel/src/schema.rs#L1-L200)
- [traits.rs:1-165](file://crates/qms-kernel/src/traits.rs#L1-L165)

## 详细组件分析

### 模块间调用路径

#### 幂等键指纹调用路径

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Api as "API 鉴权路由"
    participant Identity as "幂等模块"
    participant Hash as "canonical"

    Client->>Api: "带幂等键的 POST 请求"
    Api->>Identity: "method、path、body"
    Identity->>Hash: "sm3_hex()"
    Hash-->>Identity: "六十四位十六进制摘要"
    Identity-->>Api: "幂等键指纹"
    Api->>Api: "与幂等键存储匹配"
    Api-->>Client: "已处理的响应或新的幂等结果"
```

该路径的关键在于：相同请求方法、路径和请求体会得到确定性的指纹，而载荷变化不会命中旧结果。

**图表来源**

- [idempotency.rs:1-18](file://crates/qms-kernel/src/idempotency.rs#L1-L18)
- [canonical.rs:1-142](file://crates/qms-kernel/src/canonical.rs#L1-L142)

**小节来源**

- [idempotency.rs:1-18](file://crates/qms-kernel/src/idempotency.rs#L1-L18)

#### 出站投递与重放调用路径

```mermaid
sequenceDiagram
    participant Operator as "操作员"
    participant Route as "POST /api/v1/outbox/:id/replay"
    participant WorkerPolicy as "outbox_worker"
    let Delivery as "outbox.record_attempt"
    participant Db as "outbox_messages"

    Operator->>Route: "重放未送达的命令"
    Route->>Db: "加载租户下的消息"
    alt 已发布或已过期
        Route-->>Operator: "冲突：禁止重放已发布或过期命令"
    else 死信或其他待定消息
        Route->>Delivery: "记录尝试"
        Delivery-->>Route: "下一状态与尝试数"
        Route->>Db: "重置 claimed_by、claim_expires_at、next_attempt_at"
        Route-->>Operator: "返回 PENDING 预览或实际更新结果"
    end
```

**图表来源**

- [routes/outbox.rs:1-200](file://crates/qms-api/src/routes/outbox.rs#L1-L200)
- [outbox.rs:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)

**小节来源**

- [routes/outbox.rs:1-200](file://crates/qms-api/src/routes/outbox.rs#L1-L200)
- [outbox.rs:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)

#### 审计链导出与验真调用路径

```mermaid
sequenceDiagram
    participant Client as "外部核验方"
    participant Route as "GET /api/v1/audit/verify"
    participant Db as "audit_records"
    participant Kernel as "verify_chain"
    participant Genesis as "genesis_hash"

    Client->>Route: "按租户查询校验接口"
    Route->>Db: "按租户和序列号读取链"
    Route->>Kernel: "传入租户 ID 与有序记录"
    Kernel->>Genesis: "计算起点摘要"
    Kernel->>Kernel: "逐条校验 seq、prev_hash、record_hash"
    Kernel-->>Route: "ChainVerification"
    Route-->>Client: "valid、checked、broken_at_seq、reason 及局限说明"
```

**图表来源**

- [routes/audit.rs:1-140](file://crates/qms-api/src/routes/audit.rs#L1-L140)
- [audit.rs:1-182](file://crates/qms-kernel/src/audit.rs#L1-L182)

**小节来源**

- [routes/audit.rs:1-200](file://crates/qms-api/src/routes/audit.rs#L1-L200)
- [audit.rs:1-182](file://crates/qms-kernel/src/audit.rs#L1-L182)

#### 召回时钟评估调用路径

```mermaid
flowchart TD
    Input["传入 RecallLevel、StatutoryMilestones、now"] --> Known{"是否存在风险已知时间"}
    Known -->|是| Start["计算启动截止时刻"]
    Known -->|否| PlanReported{"是否存在计划上报时间"}
    Start --> CheckStart{"已开始且是否超窗"}
    CheckStart -->|是| StartOverdue["添加 START_OVERDUE"]
    CheckStart -->|否| CheckStartPending{"尚未开始且已超窗"}
    CheckStartPending -->|是| StartOverdue
    CheckStartPending -->|否| CheckStartOpen["添加 START_PENDING"]
    CheckStartOpen --> PlanReported
    PlanReported -->|是| Completion["根据完成天数或批准延期计算有效截止"]
    PlanReported -->|否| Progress["检查进度报告"]
    Progress --> Summary{"是否已完成并提交总结报告"}
    Summary --> ReportOverdue["报告超期或待报"]
    Summary --> PublicNotice["评估是否需要公开通知"]
    Completion --> CompletionOverdue["完成超期或待完成"]
    PublicNotice --> Assessment["生成 ClockAssessment"]
    ReportOverdue --> Assessment
    StartOverdue --> Assessment
```

**图表来源**

- [recall_clocks.rs:1-297](file://crates/qms-kernel/src/recall_clocks.rs#L1-L297)

**小节来源**

- [recall_clocks.rs:1-297](file://crates/qms-kernel/src/recall_clocks.rs#L1-L297)

## 依赖关系分析

各模块的依赖呈单向分层，重点在于避免业务层反依赖基础设施。

| 上游模块 | 下游模块 | 依赖语义 |
|---|---|---|
| `canonical` | `idempotency`、`audit` | 提供确定性 JSON 规范与小写十六进制 SM3 |
| `schema` | `traits` | 提供严格 JSON Schema 编译与校验 |
| `traits` | `schema`、`canonical` | 注册元数据、编译模式并校验负载 |
| `gate` | `uuid`、`chrono`、序列化 | 描述 Actor、Gate、Denial 与预授权 |
| `closure` | `capa`、`containment`、`sync` | 聚合检查所需的事实快照 |
| `fsm` | `gate`、`closure` | 门禁先于守卫，守卫结合闭包阻塞项 |
| `workflow` | `gate`、`signature`、`closure`、对象契约 | 组合所有权、身份、高风险人签和业务守卫 |
| `outbox` | 无业务模块 | 只维护投递状态机 |
| `outbox_worker` | `outbox` | 复用投递状态，增加租约与退避 |
| `command` | 无业务模块 | 控制命令字段与渠道安全 |
| `audit` | `canonical` | 生成和验证链 |
| `recall_clocks` | `chrono` | 纯时间判定，不反依赖审计或出站 |

为避免循环依赖，推荐将以下组合定义为独立协作接口：

- `WorkflowEngine`：封装 `check_create`、`check_transition`、`transition_action`、`signing_meaning`。
- `FsmBridge`：封装 `check_transition`、`TransitionContext`、`EventState`。
- `DeliveryPolicy`：封装 `record_attempt` 与 `DEFAULT_MAX_ATTEMPTS`。
- `WorkerPolicy`：封装 `is_claimable`、`lease_deadline`、`backoff_seconds`、`next_attempt_at`。
- `AuditService`：封装 `genesis_hash`、`AuditRecord::new`、`verify_chain`。
- `RecallClockService`：封装 `assess`、`may_claim_no_public_notice` 及 `RecallLevel` 方法。
- `CommandGuard`：封装 `validate_command`、`assert_deliverable`、`check_target_version`、`assert_business_api_channel`。
- `SchemaValidator`：封装 `Schema::compile` 和 `Schema::validate`。
- `TraitValidator`：封装 `validate_trait_payload` 与 `trait_definition`。

目前库已按模块组织这些原语；上层可以进一步抽取协作适配器，从而消除模块间的隐式横向耦合。

**小节来源**

- [lib.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)
- [workflow.rs:1-100](file://crates/qms-kernel/src/workflow.rs#L1-L100)
- [fsm.rs:1-40](file://crates/qms-kernel/src/fsm.rs#L1-L40)
- [outbox.rs:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)
- [outbox_worker.rs:1-58](file://crates/qms-kernel/src/outbox_worker.rs#L1-L58)

## 性能与正确性考虑

### 时间复杂度

| 操作 | 复杂度 | 说明 |
|---|---|---|
| `canonicalize` | O(n log k) | n 为节点数，k 为对象键数量；每次对象节点需对键排序 |
| `digest_value` | O(n log k) | 规范化后再做一次 SM3 扫描 |
| `sm3_hex` | O(n) | 单遍密码学哈希 |
| `record_attempt` | O(1) | 常数时间状态机决策 |
| `backoff_seconds` | O(1) | 指数左移后被上界截断 |
| `verify_chain` | O(c × (n log k)) | c 为记录数，每条记录需完整规范化并重算摘要 |
| `assess` | O(m) | m 为 StatutoryMilestones 中的字段数 |
| `check_transition` | O(k) | k 为转换规则表大小；实际实现通常较短 |
| `lookup` 工作流对象 | O(1)~O(k) | 取决于对象契约表的查找方式 |

### 正确性要点

1. **幂等指纹必须包含请求体**，否则不同业务请求会互相覆盖。
2. **哈希必须排除浮点数**，防止 JSONB 往返后语义改变摘要。
3. **审计链必须按升序 `seq` 验证**，否则 `verify_chain` 不能保证一致性。
4. **出站已发布消息不可再次投递或重放**，否则会违反 `already delivered` 承诺。
5. **死信必须由人类重放**，否则自动重试违背“失败不隐藏”的设计。
6. **工作器领取≠目标系统已生效**，连接器回报后才可推进到 `Published`。
7. **命令必须有目标版本**，否则无法保证下游回执对应正确的决策基线。
8. **控制命令不能通过数据库直写通道回写**，只能走 HTTP 业务 API。
9. **召回时钟采用保守默认**：未明确免例外时仍认为需要公开通知。
10. **`check_transition` 门禁优先于守卫**，确保 Agent 不能绕过人类高风行为限制。

## 故障排查指南

### idempotency 相关问题

| 症状 | 检查点 | 处理方式 |
|---|---|---|
| 相同请求多次写入不同结果 | 幂等指纹是否包含 method、path、body | 使用 `fingerprint`，避免跳过请求体 |
| 同一请求命中错误记录 | 幂等键存储是否绑定租户 | 确保租户维度隔离幂等键空间 |
| 日志中出现浮点规范化错误 | 请求负载中是否有 `f64` | 在入库前把浮点改为整数或字符串表示 |

**小节来源**

- [idempotency.rs:1-18](file://crates/qms-kernel/src/idempotency.rs#L1-L18)
- [canonical.rs:1-142](file://crates/qms-kernel/src/canonical.rs#L1-L142)

### outbox 与 outbox_worker 问题

| 症状 | 可能原因 | 处置 |
|---|---|---|
| 重复发送命令 | 调用方未检查 `published_at` 或状态 | 先查 `status` 与 `published_at`，命中已发布即拒绝 |
| 死信无法恢复 | 期望自动重试 | 由授权用户调用重放；死信会被视为耗尽预算后的新鲜重试 |
| 命令一直不出队 | 处于租约保护、未到下一次尝试或不是 `Pending` | 检查 `claim_expires_at`、`next_attempt_at`、`status` |
| 退出后立即重复执行 | 工作器崩溃后未重置租约 | 使用 `lease_deadline` 和 `claim_expires_at` 让其他工作器接管 |
| 高频重试 | 退避计算错误或未持久 `next_attempt_at` | 使用 `backoff_seconds` 与 `next_attempt_at` |
| 目标系统不知道要写哪个源 | CloudEvent 无 `data.target_source_system` | 由 `command_target` 解析；平台通知不应由出站工作器认领 |

`record_attempt` 的错误码可直接映射为 HTTP 冲突或参数错误：

| `DeliveryError` | API 表现 |
|---|---|
| `AlreadyDelivered` | `OUTBOX_ALREADY_PUBLISHED`，永不二次尝试 |
| `DeadLettered` | `OUTBOX_DEAD_LETTERED`，需人工重放 |
| `Expired` | `OUTBOX_EXPIRED`，需重新签发命令 |
| `InvalidMaxAttempts` | `OUTBOX_INVALID_MAX_ATTEMPTS` |

**小节来源**

- [outbox.rs:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)
- [outbox_worker.rs:1-58](file://crates/qms-kernel/src/outbox_worker.rs#L1-L58)
- [routes/outbox.rs:1-200](file://crates/qms-api/src/routes/outbox.rs#L1-L200)

### workflow 与 fsm 问题

| 症状 | 可能原因 | 排查 |
|---|---|---|
| 提示未实现工作流 | 对象不在契约或 `workflow_status` 非已实现 | 检查 `lookup` 返回的 `ObjectContract` |
| 非法转换 | 状态不在对象契约的状态或转换表中 | 打印 `from`、`to` 并对照契约 |
| 要求人签 | 高风险转换但未提供 `signature_present` | 检查 `transition_action` 与 `signing_meaning` |
| Agent 被拒 | `Gate` 不足或 `IdentityKind` 不允许 | 查看 `WorkflowError::Gate` 中的 `Denial` |
| ChangeControl 不能生效 | 训练未完成或缺少培训理由 | 检查 `change_effectiveness` 的关联训练记录 |
| 规格版次覆盖失败 | 后继规格无效、不属于同一规范或版本号相同 | 检查 `spec_supersede` 的 `superseded_by`、`spec_no`、`version` |
| 审核案例不能关闭 | 仍有开放发现 | 检查 `audit_closure` 的 `findings` 数组 |
| FSM 守卫失败 | 围堵未清零、CAPA 有效性未记录、关闭条件不满足 | 打印 `FsmError::GuardFailed` 的具体守卫名 |

**小节来源**

- [workflow.rs:201-435](file://crates/qms-kernel/src/workflow.rs#L201-L435)
- [fsm.rs:1-200](file://crates/qms-kernel/src/fsm.rs#L1-L200)
- [gate.rs:1-200](file://crates/qms-kernel/src/gate.rs#L1-L200)

### command 问题

| 错误码 | 含义 | 修复 |
|---|---|---|
| `COMMAND_ID_REQUIRED` | 命令 ID 为空 | 生成唯一命令 ID |
| `COMMAND_ID_NOT_UNIQUE` | 重复命令 ID | 刷新命令 ID |
| `COMMAND_TARGET_REQUIRED` | 缺少目标系统或目标引用 | 填写 `target_source_system` 与 `target_ref` |
| `COMMAND_TARGET_VERSION_REQUIRED` | 缺少目标版本 | 填写决策时的 `target_version` |
| `COMMAND_AUTHORIZATION_BASIS_REQUIRED` | 缺少授权基础 | 填写 `kind` 与 `reference` |
| `COMMAND_AUTHORIZATION_KIND_UNKNOWN` | 非白名单授权类型 | 只使用 `G3_SIGNATURE`、`POLICY`、`DELEGATION`、`HUMAN_DECISION` |
| `COMMAND_DEADLINE_IN_PAST` | 签发时已过期 | 使用未来截止时间 |
| `COMMAND_EXPIRED` | 交付时已超过截止时间 | 改用新命令 |
| `COMMAND_TARGET_VERSION_MISMATCH` | 接收版本不一致 | 使用命令中记录的 `target_version` 核对回执 |
| `COMMAND_SOURCE_DATABASE_WRITE_REFUSED` | 直写受保护的数据库协议 | 改用 HTTP 业务 API |

**小节来源**

- [command.rs:1-251](file://crates/qms-kernel/src/command.rs#L1-L251)

### audit 链问题

| 现象 | 可能原因 | 处理方式 |
|---|---|---|
| `broken_at_seq` 指向第 1 条 | 起点摘要不匹配租户 | 使用同租户 `genesis_hash` |
| `prev_hash does not match the preceding record` | 历史记录被部分篡改或未同步 | 对比相邻记录 `record_hash` 并重新捕获 |
| `record_hash does not match the record content` | 负载或时间微秒舍入发生变化 | 使用 `truncate_to_micros` 并确保 `occurred_at` 固定 |
| `record could not be canonicalised` | 负载含 `f64` 或非标准数字 | 使用 `canonicalize` 失败信息修正负载 |
| 外部系统收到不同哈希 | 键排序、浮点处理或时间精度不一致 | 全链路采用 `canonical`，不使用 JSON 默认转储顺序 |

**小节来源**

- [audit.rs:1-182](file://crates/qms-kernel/src/audit.rs#L1-L182)

### recall_clocks 问题

| 现象 | 判定代码 | 处理 |
|---|---|---|
| 启动步骤未及时完成 | `START_OVERDUE` 或 `START_PENDING` | 记录 `started_at` 或提前安排启动步骤 |
| 完成时限超限 | `COMPLETION_OVERDUE` | 补充 `completed_at`；若有监管批准则补充延期字段 |
| 总结报告逾期 | `SUMMARY_REPORT_OVERDUE` | 提交总结报告并记录 `summary_reported_at` |
| 进度报告缺失或逾期 | `PROGRESS_REPORT_MISSING`、`PROGRESS_REPORT_OVERDUE` | 按时记录 `last_progress_report_at` |
| 一级召回声称豁免进度报告 | `PROGRESS_EXEMPTION_NOT_ALLOWED` | 一级召回不可豁免进度报告 |
| 未提交通知 | `NOTIFICATION_FAILED` | 检查 `notification_failed_at` 并改进通知通道 |
| 仍需公开通知 | `PUBLIC_NOTICE_REQUIRED` | 除“未销售给消费者且通知充分且无失败通知”外均应公开通知 |
| 延期被拒绝 | `EXTENSION_NOT_APPROVED` | 同时维护 `extension_regulator_ref` 与有效 `extension_until` |

**小节来源**

- [recall_clocks.rs:1-297](file://crates/qms-kernel/src/recall_clocks.rs#L1-L297)

## 结论

这组跨切面模块共同构成了 qms-kernel 的确定性骨架：

1. `canonical` 为幂等指纹和审计哈希提供可复现、可跨进程复用的确定性输入。
2. `schema` 与 `traits` 把 JSON Schema 的限制收敛到一组可编译检查的关键词，并在 Trait 注册表层面做负载校验。
3. `gate` 和 `signature` 让权限和人类意图成为跨模块的一等公民。
4. `fsm` 与 `closure` 分别解决 QualityEvent 转换合法性与关闭就绪判定。
5. `workflow` 把它们与对象契约、所有权、业务守卫整合起来，形成可单元测试的创建工作流。
6. `command` 确保控制命令不落入越权或过期的危险分支，也不触碰源系统主数据。
7. `outbox` 与 `outbox_worker` 在数据库、工作器和连接器之间明确区分“出队”“处理”和“已生效”。
8. `audit` 用 SM3 哈希链检测已记录内容的不同步变更。
9. `recall_clocks` 用纯函数把所有法定倒计时集中在可重复测试的时钟评估中。

在设计演进时，应保持 `canonical`、`schema`、`traits`、`gate`、`signature` 作为稳定的基础层，其他模块通过明确的适配器或协作服务组合它们，以避免循环依赖和跨层隐式副作用。