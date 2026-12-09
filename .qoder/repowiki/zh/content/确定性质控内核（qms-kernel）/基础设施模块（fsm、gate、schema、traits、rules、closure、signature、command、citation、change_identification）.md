# 基础设施模块（fsm、gate、schema、traits、rules、closure、signature、command、citation、change_identification）

<cite>
**本文引用的文件**
- [lib.rs](file://crates/qms-kernel/src/lib.rs)
- [Cargo.toml](file://crates/qms-kernel/Cargo.toml)
- [fsm.rs](file://crates/qms-kernel/src/fsm.rs)
- [gate.rs](file://crates/qms-kernel/src/gate.rs)
- [schema.rs](file://crates/qms-kernel/src/schema.rs)
- [traits.rs](file://crates/qms-kernel/src/traits.rs)
- [rules.rs](file://crates/qms-kernel/src/rules.rs)
- [closure.rs](file://crates/qms-kernel/src/closure.rs)
- [signature.rs](file://crates/qms-kernel/src/signature.rs)
- [command.rs](file://crates/qms-kernel/src/command.rs)
- [citation.rs](file://crates/qms-kernel/src/citation.rs)
- [change_identification.rs](file://crates/qms-kernel/src/change_identification.rs)
- [fsm_and_gates.rs](file://crates/qms-kernel/tests/fsm_and_gates.rs)
- [citations_and_traits.rs](file://crates/qms-kernel/tests/citations_and_traits.rs)
- [change_identification.rs](file://crates/qms-kernel/tests/change_identification.rs)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心公共契约](#核心公共契约)
4. [架构总览](#架构总览)
5. [模块详细分析](#模块详细分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能与边界特性](#性能与边界特性)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 引言

qms-kernel 是 OMNI-QMS 的确定性内核：它不直接访问数据库或网络，而是把“允许谁、做什么、数据是否合规、事件能否转移、证据是否有效”等业务判断实现为可单元测试的纯函数。能力域模块通过 crate 公开的类型和函数复用这些契约，而不是各自重新定义权限表、状态机、模式校验器或版本标识算法。

本次专题文档覆盖十个基础设施模块：

| 模块 | 公共契约职责 | 主要调用方类型 |
|---|---|---|
| fsm | QualityEvent 状态、转移规则、守卫检查与错误表达 | acceptance、containment、workflow 等 |
| gate | Actor、Gate、Action、预授权与拒绝理由 | command、fsm、acceptance、responsible 链路 |
| schema | 编译期白名单 JSON Schema 子集校验 | traits、objects、event 数据契约 |
| traits | 领域 Trait 名称、语义、索引预算与载荷模式 | evidence、audit、AI evidence 入口 |
| rules | 确定性规则注册、条件来源系统与评估函数 | qualification、retention、duty 链路 |
| closure | 关闭阻断原因与关闭判定输入模型 | fsm 的 Closed 前置约束 |
| signature | 人类签名结构、签名含义与人类唯一性约束 | acceptance、audit、recall |
| command | 控制命令统一结构、颁发校验与交付时效 | outbox、source API、acceptance |
| citation | 引用类型、引用解析索引与适用窗口 | acceptance-gates、draft 提交层 |
| change_identification | 无版本来源系统的变更标识计算 | source、sync、idempotency |

其中 `ClosureBlocker`、`CitationError`、`CommandError`、`TraitError`、`FsmError`、`Denial`、`SchemaError`、`ValidationIssue`、`ChangeError` 等错误类型共同构成了内核向外部返回的结构化诊断面。

## 项目结构

qms-kernel 以 Rust crate 形式提供库目标 `qms_kernel`。其根只暴露模块声明与少量标准化导出；具体的状态机、门控、模式、命令、签名等逻辑分布在同名源文件中；测试位于同级 `tests` 目录中，使用裸 Rust 集成测试而非 doctest。

```mermaid
graph TB
    Kernel["qms_kernel crate<br/>纯确定性内核"]
    Fsm["fsm.rs<br/>状态与转移"]
    Gate["gate.rs<br/>身份、门与动作"]
    Schema["schema.rs<br/>JSON Schema 校验"]
    Traits["traits.rs<br/>领域 Trait 模式"]
    Rules["rules.rs<br/>确定性规则"]
    Closure["closure.rs<br/>关闭阻断"]
    Signature["signature.rs<br/>电子签名"]
    Command["command.rs<br/>控制命令"]
    Citation["citation.rs<br/>引用与适用窗口"]
    ChangeId["change_identification.rs<br/>变更标识"]

    Kernel --> Fsm
    Kernel --> Gate
    Kernel --> Schema
    Kernel --> Traits
    Kernel --> Rules
    Kernel --> Closure
    Kernel --> Signature
    Kernel --> Command
    Kernel --> Citation
    Kernel --> ChangeId

    Fsm --> Gate
    Fsm --> Closure
    Traits --> Schema
    Rules --> Rules
    Citation --> Citation
    Command --> Command
    ChangeId --> ChangeId
```

**图表来源**
- [lib.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)
- [Cargo.toml:1-22](file://crates/qms-kernel/Cargo.toml#L1-L22)

**本节来源**
- [lib.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)
- [Cargo.toml:1-22](file://crates/qms-kernel/Cargo.toml#L1-L22)

## 核心公共契约

内核对外暴露的是“输入值＋返回值／错误结果”的稳定契约。每个模块都优先使用显式枚举表达失败原因，而不返回隐式错误传播；这使得 API 层可以把拒绝原因映射到稳定 HTTP 代码、审计日志和前端提示。

### 通用错误约定

大多数基础设施模块采用以下模式：

1. 失败由具名枚举分支表示。
2. 错误提供机器可读 `code`。
3. 错误提供面向人或系统日志的 `message`。
4. 需要跨层传递的上下文被作为结构体字段携带，而不是静默丢弃。

例如：

| 模块 | 错误类型 | 典型场景 |
|---|---|---|
| fsm | `FsmError` | 非法转移、守卫失败、门拒绝 |
| gate | `Denial` | 未认证、门禁不足、代理高危行为、委托不匹配 |
| schema | `SchemaError`、`ValidationIssue` | 不支持的模式关键字、字段不符合模式 |
| traits | `TraitError` | 未知 Trait、载荷模式验证失败 |
| rules | 规则本身返回布尔值 | 规则由调用方聚合 |
| closure | `ClosureBlocker` | 缺失测试、证据过期、CAPA 无效 |
| command | `CommandError` | 缺少命令 ID、重复命令、已过期、目标版本不匹配 |
| citation | `CitationError` | 无引用、找不到引用、版本不适用、超出范围 |
| change_identification | `ChangeError` | 缺失版本且未声明摘要方案、缺失摘要键 |

### 公共数据结构约定

| 概念 | 模块中的代表类型 | 设计意图 |
|---|---|---|
| 不可变身份 | `Actor` | 由服务构造，不在请求头派生 |
| 有限动作 | `Action` | 通过静态数组或白名单收敛扩展点 |
| 有限状态 | `EventState`、`RefType`、`SigningMeaning` | 带 `as_str` 与 `parse` 的持久化友好枚举 |
| 确定性输入 | `TransitionContext`、`ClosureInput`、`BoundedRequest`、`ControlCommand` | 显式记录判定所需所有时间戳、数量与作用域 |
| 结构化输出 | `ClosureBlocker`、`CitationCheck`、`ChangeIdentity` | 把多原因收集成有序结果 |

**本节来源**
- [fsm.rs:89-105](file://crates/qms-kernel/src/fsm.rs#L89-L105)
- [gate.rs:147-182](file://crates/qms-kernel/src/gate.rs#L147-L182)
- [schema.rs:28-55](file://crates/qms-kernel/src/schema.rs#L28-L55)
- [traits.rs:33-57](file://crates/qms-kernel/src/traits.rs#L33-L57)
- [command.rs:57-76](file://crates/qms-kernel/src/command.rs#L57-L76)
- [citation.rs:145-171](file://crates/qms-kernel/src/citation.rs#L145-L171)
- [change_identification.rs:49-68](file://crates/qms-kernel/src/change_identification.rs#L49-L68)

## 架构总览

下图展示十个模块在内核中的主要依赖方向。注意依赖具有单向特征：fsm 依赖 gate 与 closure；traits 依赖 schema；其余模块多数独立或以输入/输出方式被更高阶用例组合。

```mermaid
graph LR
    Gate["gate<br/>Actor／Gate／Action／Denial"]
    Fsm["fsm<br/>EventState／Guard／Rule"]
    Closure["closure<br/>ClosureInput／ClosureBlocker"]
    Schema["schema<br/>Schema／ValidationIssue"]
    Traits["traits<br/>TraitDefinition／validate_trait_payload"]
    Rules["rules<br/>RULES／evaluate"]
    Signature["signature<br/>Signature／SigningMeaning"]
    Command["command<br/>ControlCommand／validate_command"]
    Citation["citation<br/>Citation／ResolvableRef"]
    ChangeId["change_identification<br/>identify_change"]

    Fsm --> Gate
    Fsm --> Closure
    Traits --> Schema
    Citation --> Citation
    Command --> Command
    Closure --> Closure
    Signature --> Signature
    Rules --> Rules
    ChangeId --> ChangeId

    Fsm -. "由能力域调用" .-> Gate
    Command -. "由 source/outbox 调用" .-> Gate
    Citation -. "由 AI draft 入口调用" .-> Citation
```

**图表来源**
- [fsm.rs:1-8](file://crates/qms-kernel/src/fsm.rs#L1-L8)
- [closure.rs:1-12](file://crates/qms-kernel/src/closure.rs#L1-L12)
- [traits.rs:6-12](file://crates/qms-kernel/src/traits.rs#L6-L12)
- [schema.rs:1-13](file://crates/qms-kernel/src/schema.rs#L1-L13)
- [gate.rs:1-14](file://crates/qms-kernel/src/gate.rs#L1-L14)

## 模块详细分析

### fsm —— 有限状态机

#### 主要类型与职责

`fsm` 模块维护 QualityEvent 的生命周期状态机。它的职责包括：

- 定义八种事件状态。
- 定义转移前的守卫条件。
- 维护只读、静态的规则表。
- 将 Actor、目标状态与运行上下文交给 `check_transition`。
- 返回统一的结构化错误。

`EventState` 使用大写下划线常量命名，并同步提供字符串序列化表示与解析函数。这种对称设计避免在持久化层出现手工转换散件。

`Guard` 是转移预条件的显式枚举：

| 守卫 | 语义 |
|---|---|
| `None` | 不需要额外业务守卫 |
| `NoPendingContainment` | 不允许存在未完成或待确认的隔离行动 |
| `CapaEffectivenessRecorded` | CAPA 有效性已被记录 |
| `ClosureReady` | 关闭所需条件已通过闭包检查 |
| `DraftAcceptance` | AI 草稿进入 Open 前需要接受 |

`TransitionContext` 是一个纯数据输入集合，包含隔离行动的计数、CAPA 情况、闭包阻断列表以及是否存在签名。它把“为什么不能转移”的上下文从 FSM 实现细节解耦出来。

#### 关键参数、返回值与流程

- `check_transition(actor, from, to, context)`
  - 先执行 gate 授权检查。
  - 再从静态规则表中查找允许的状态对。
  - 若无匹配则返回非法转移。
  - 若找到规则，再根据 `Guard` 检查上下文。
  - 返回 `Ok(())` 或 `FsmError`。

常见误用方式包括：

1. 在 `context` 中伪造零值来绕过 `NoPendingContainment`。
2. 认为成功通过状态机就证明业务已经保存成功；FSM 只表达“可以发生”，不代表幂等写入一定成功。
3. 把新状态对加入业务逻辑却没有更新规则表。
4. 忽略签名存在性；`ClosureReady` 依赖的上层会要求证据可签名。

```mermaid
flowchart TD
    Start["check_transition"] --> Authorize["按 Action 执行门控检查"]
    Authorize --> GateFail{"门控拒绝？"}
    GateFail -->|是| ReturnDenial["返回 FsmError::Gate"]
    GateFail -->|否| FindRule["按 from 与 to 查找静态 Rule"]
    FindRule --> RuleFound{"找到转移规则？"}
    RuleFound -->|否| ReturnIllegal["返回非法转移"]
    RuleFound -->|是| EvaluateGuard["按 Guard 评估 TransitionContext"]
    EvaluateGuard --> GuardOk{"守卫通过？"}
    GuardOk -->|是| Allowed["返回 Ok"]
    GuardOk -->|否| ReturnGuardFail["返回 GuardFailed"]
```

**图表来源**
- [fsm.rs:89-105](file://crates/qms-kernel/src/fsm.rs#L89-L105)
- [fsm.rs:106-200](file://crates/qms-kernel/src/fsm.rs#L106-L200)

#### 边界情况

- 未知状态无法解析，`EventState::parse` 返回 `None`。
- 规则使用静态数组，新增转移必须同时添加 `from → to` 条目。
- 守卫失败不会自动推断其他转移是否可能合法，只能逐项查询。
- Gate 授权失败发生在守卫评估之前，因此“高价值动作”即使满足业务守卫也会被门控拒绝。

**本节来源**
- [fsm.rs:8-51](file://crates/qms-kernel/src/fsm.rs#L8-L51)
- [fsm.rs:52-105](file://crates/qms-kernel/src/fsm.rs#L52-L105)
- [fsm.rs:106-200](file://crates/qms-kernel/src/fsm.rs#L106-L200)

### gate —— 门控与闭包组合

#### 主要类型与职责

`gate` 模块定义了平台识别的身份、四层授权门、受控动作以及拒绝原因。

- `IdentityKind`：Human、Agent、System。
- `Gate`：G0 到 G3，带排序、序列化和解析。
- `Action`：READ、WRITE_RECORD、SIGN、CLOSE_RECORD 等具体动作。
- `Actor`：服务器端构造的完整身份视图，包含最大门禁、角色与允许的来源系统。
- `Preauthorization`：对象类型、动作、数量上限、有效期与站点范围。
- `BoundedRequest`：实际请求。
- `Delegation`：人类委托人到代理的引用式授权。

`Gate` 遵循“高门槛必须人”的原则：

| 门禁 | 能力要点 |
|---|---|
| G0 | 只允许读取 |
| G1 | Agent 只能创建 AI_DRAFTED |
| G2 | 预授权、有界的确定性动作；Agent 不得停止设备或声称隔离已生效 |
| G3 | 高风险签名、批准、关闭、放行等必须由人类完成 |

#### 关键参数与返回值

| 函数 | 输入 | 输出 | 失败时表现 |
|---|---|---|---|
| `authorize` | Actor、Action | 允许的门级别 | `Denial` |
| `authorize_bounded` | Actor、Preauthorization、BoundedRequest | 允许结果 | `Denial`，含数量、站点、过期原因 |
| `remaining_independent_holds` | holds、released_action_id | 剩余独立锁定 | 无副作用 |
| `identify_change` | source_version、payload_hash、declared | `ChangeIdentity` 或 `ChangeError` | 见 `ChangeError` |

常见误用方式包括：

1. 用客户端 header 构造 `Actor`。API 层必须从会话或服务端身份来源构造。
2. 把 G2 预授权用于 G3 高风险动作。
3. 只校验数量却忽略 `site_scope` 或 `expires_at`。
4. 把 `max_gate` 当作当前请求级别使用；它应表示该 Actor 能到达的最高风险等级。
5. 认为 agent 收到预授权就能执行高成本动作；`authorize_bounded` 对 agent 仍会被拒绝。

```mermaid
classDiagram
    class Actor {
        +uuid id
        +uuid tenant_id
        +IdentityKind kind
        +string display_name
        +string[] roles
        +Gate max_gate
        +string[] allowed_source_systems
    }

    class Preauthorization {
        +string object_type
        +Action action
        +i64 max_quantity
        +datetime expires_at
        +string[] site_scope
    }

    class BoundedRequest {
        +string object_type
        +Action action
        +i64 quantity
        +string site_id
        +datetime requested_at
    }

    class Denial {
        +Unauthenticated
        +InsufficientGate
        +AgentNotPermitted
        +AgentHighRiskRejected
        +SystemNotPermitted
        +HumanNotPermitted
        +SourceSystemNotAllowed
        +PreauthorizationMismatch
        +QuantityOutOfBounds
        +SiteOutOfScope
        +PreauthorizationExpired
        +DelegationDelegateMismatch
        +DelegationTenantMismatch
        +DelegationExpired
        +DelegationRevoked
        +DelegationPrincipalNotHuman
        +DelegationScopeMismatch
        +DelegationObjectOutOfScope
    }

    class Gate {
        +G0
        +G1
        +G2
        +G3
    }

    class Action {
        +Read
        +CreateAiDraft
        +WriteRecord
        +Sign
        +CloseRecord
        +Release
        +StartRecall
    }

    Actor --> Gate : "拥有最高门禁"
    BoundedRequest --> Action : "请求执行"
    Preauthorization --> Action : "预先允许"
    Denial --> Gate : "说明期望与实际门禁差距"
```

**图表来源**
- [gate.rs:20-75](file://crates/qms-kernel/src/gate.rs#L20-L75)
- [gate.rs:78-146](file://crates/qms-kernel/src/gate.rs#L78-L146)
- [gate.rs:147-182](file://crates/qms-kernel/src/gate.rs#L147-L182)
- [gate.rs:183-233](file://crates/qms-kernel/src/gate.rs#L183-L233)

#### 闭包组合方式

虽然 `gate` 没有名为 `ClosureBlocker` 的组合函数，但它与 `closure`、`fsm` 形成稳定的组合顺序：

1. actor 身份与门禁决定动作是否被允许。
2. 若有预授权，再进行作用对象、数量、站点与有效期校验。
3. 对质量事件，fsm 再次依据目标状态、守卫与上下文校验。
4. 对于 Close 等终态转移，上层还需要通过 closure 的 `ClosureBlocker` 列表。

```mermaid
sequenceDiagram
    participant Caller as "能力域入口"
    participant Gate as "gate"
    participant Preauth as "预授权存储"
    participant Fsm as "fsm"
    participant Closure as "closure"

    Caller->>Gate: authorize(actor, action)
    Gate-->>Caller: Gate 或 Denial

    alt 需要预授权
        Caller->>Gate: authorize_bounded(actor, preauth, request)
        Gate->>Preauth: 加载授权
        Preauth-->>Gate: 授权元数据
        Gate-->>Caller: 成功或拒绝
    end

    Caller->>Fsm: check_transition(actor, from, to, context)
    Fsm->>Gate: 二次确认动作授权
    Fsm->>Closure: 读取 closure_blockers
    Closure-->>Fsm: 阻断列表
    Fsm-->>Caller: 通过或 FsmError
```

**图表来源**
- [fsm.rs:201-279](file://crates/qms-kernel/src/fsm.rs#L201-L279)
- [gate.rs:147-233](file://crates/qms-kernel/src/gate.rs#L147-L233)
- [closure.rs:71-126](file://crates/qms-kernel/src/closure.rs#L71-L126)

**本节来源**
- [gate.rs:1-182](file://crates/qms-kernel/src/gate.rs#L1-L182)
- [gate.rs:183-233](file://crates/qms-kernel/src/gate.rs#L183-L233)
- [fsm_and_gates.rs:20-65](file://crates/qms-kernel/tests/fsm_and_gates.rs#L20-L65)
- [fsm_and_gates.rs:66-200](file://crates/qms-kernel/tests/fsm_and_gates.rs#L66-L200)

### schema —— 对象模式描述与校验入口

#### 主要类型与职责

`schema` 是一个有意很小的 JSON Schema Draft 2020-12 子集校验器。它支持：

- `type`、`required`、`properties`、`additionalProperties`
- `items`、`minItems`、`maxItems`
- `enum`、`const`
- `minimum`、`maximum`、`exclusiveMinimum`、`exclusiveMaximum`
- `minLength`、`maxLength`
- `format`，仅支持 `uuid`、`date-time`、`date`
- `$defs`、本地 `$ref`
- `oneOf`、`anyOf`、`allOf`

设计上最重要的决策是“编译期严格白名单”。未被支持的关键词、未被支持的类型或格式会在编译阶段返回 `SchemaError`，而不是在实例校验时静默忽略。

#### 关键参数与返回值

| 方法 | 参数 | 返回值 | 典型失败 |
|---|---|---|---|
| `Schema::compile` | `&Value` | `Result<Schema, SchemaError>` | 不支持的关键字、`type` 非法、`$ref` 结构错误 |
| `Schema::root` | 无 | `&Value` | 无失败路径 |
| `Schema::validate` | `&Value` | `Result<(), Vec<ValidationIssue>>` | 一个或多个验证失败 |

常见误用方式包括：

1. 在 schema 中使用 `pattern`、`not`、`if/then/else`、`multipleOf` 并假设它们会被忽略。
2. 用运行时任意 JSON 直接构造 schema 并调用 `validate`。必须先 `compile`。
3. 把 schema 错误当成业务错误处理；`SchemaError` 属于模式描述错误，而 `ValidationIssue` 才是实例不符合模式。
4. 认为 additionalProperties 默认允许；当前 trait schema 明确禁止附加属性。

```mermaid
flowchart TD
    Input["JSON Schema Value"] --> Compile["Schema::compile"]
    Compile --> Supported{"关键字、类型、格式受支持？"}
    Supported -->|否| CompileError["返回 SchemaError"]
    Supported -->|是| Validated["返回 Schema"]
    Validated --> Validate["Schema::validate(value)"]
    Validate --> Issue{"发现违规节点？"}
    Issue -->|是| Issues["返回 ValidationIssue 列表"]
    Issue -->|否| Ok["返回空结果"]
```

**图表来源**
- [schema.rs:38-115](file://crates/qms-kernel/src/schema.rs#L38-L115)
- [schema.rs:116-200](file://crates/qms-kernel/src/schema.rs#L116-L200)

#### 支持范围与扩展策略

新增支持的关键字不应通过修改运行时判断分支悄悄引入，而应先确认它符合“可编译、可验证、不可静默忽略”的设计原则。对 trait、object、event 的新字段建议优先扩展 schema，而不是扩展手写校验函数。

**本节来源**
- [schema.rs:1-115](file://crates/qms-kernel/src/schema.rs#L1-L115)
- [schema.rs:116-200](file://crates/qms-kernel/src/schema.rs#L116-L200)
- [citations_and_traits.rs:170-200](file://crates/qms-kernel/tests/citations_and_traits.rs#L170-L200)

### traits —— 领域 Trait 契约

#### 主要类型与职责

`traits` 模块管理领域 Trait 的注册信息与负载模式。每个 Trait 声明：

- 名称
- 版本
- 语义
- 审计义务
- 索引预算
- 适用范围
- 模式构造函数

当前实现包含两个食品相关 Trait：

| 名称 | 版本 | 语义概要 |
|---|---|---|
| `food.temperature_excursion` | `1.0.0` | 冷链超限测量值、越界范围、持续时间和仪器引用 |
| `food.inspection_result` | `1.0.0` | 样本、检测码、方法版本、规范版本与检验状态 |

#### 关键参数与返回值

| 函数 | 输入 | 返回值 | 失败路径 |
|---|---|---|---|
| `trait_definition` | name | 可选的定义 | 未注册时返回 `None` |
| `validate_trait_payload` | name、payload | `Result<(), TraitError>` | 未知 Trait 或模式不一致 |

常见误用方式包括：

1. 通过自由文本名称注册 Trait。名称来自 `TRAIT_NAMES` 和 `DEFINITIONS`，而不是 API 请求字段。
2. 认为 Trait 通过了 schema 就能证明结论正确；schema 只保证结构，不保证事实。
3. 直接修改 trait schema 而没有记录版本或语义变更。
4. 把 trait 的错误消息直接传给非技术用户；应经外层翻译后再展示。

```mermaid
classDiagram
    class TraitDefinition {
        +name string
        +version string
        +semantics string
        +audit string
        +index_budget string
        +scope string
        +schema function()
    }

    class Schema {
        +compile(value) Result
        +validate(value) Result
    }

    class TraitError {
        +Invalid(trait_name, issues)
        +UnknownTrait(trait_name)
        +code() string
        +message() string
    }

    TraitDefinition --> Schema : "生成并校验负载"
    TraitError --> Schema : "封装编译失败"
```

**图表来源**
- [traits.rs:12-32](file://crates/qms-kernel/src/traits.rs#L12-L32)
- [traits.rs:33-62](file://crates/qms-kernel/src/traits.rs#L33-L62)
- [traits.rs:112-165](file://crates/qms-kernel/src/traits.rs#L112-L165)

#### 实现约束

Trait schema 内部也使用 `schema` 模块支持的功能，因此 trait schema 同样受到不支持关键字的限制。这使 trait 模式的构建误差能沿同一校验管线上报。

**本节来源**
- [traits.rs:1-32](file://crates/qms-kernel/src/traits.rs#L1-L32)
- [traits.rs:63-165](file://crates/qms-kernel/src/traits.rs#L63-L165)
- [citations_and_traits.rs:118-169](file://crates/qms-kernel/tests/citations_and_traits.rs#L118-L169)

### rules —— 校验规则的组合与执行顺序

#### 主要类型与职责

`rules` 模块维护确定性规则注册表。每条规则包含：

- 固定 `id`
- 人类可读描述
- 人类可读的条件表达式
- 允许触发该规则的 `source_systems`
- 返回 `bool` 的评估函数

模块内还包含一组小工具函数，例如状态判断、时间解析、数值比较、空白文本提取与时序先后判断。

#### 关键参数与返回值

规则注册表的典型访问方式是按固定 `id` 查找，再传入 JSON payload 进行求值。评估函数的统一签名为 `fn(&Value) -> bool`，因此所有规则都不修改状态，也不访问外部 I/O。

常见误用方式包括：

1. 使用未知 `id` 选择规则。契约要求已知标识优先于自由文本。
2. 在规则中读取不存在字段并把它当成真值。各辅助函数对缺失数字或日期普遍返回假。
3. 假设缺失时间戳意味着过去或未来。`precedes` 对缺失时间一律不成立。
4. 把 LLM 视为规则的一部分；规则评估必须是确定性的。
5. 认为单个规则命中即完成整条业务决策；规则通常需与 gate、schema、closure 联合判断。

```mermaid
flowchart TD
    Registry["注册 RULES"] --> Lookup["按 id 查找 Rule"]
    Lookup --> Found{"找到规则？"}
    Found -->|否| Refuse["拒绝未登记规则"]
    Found -->|是| SourceCheck["检查 source_systems"]
    SourceCheck --> Eval["调用 evaluate(payload)"]
    Eval --> True{"结果为真？"}
    True -->|是| Matched["规则匹配"]
    True -->|否| NoMatch["规则不匹配"]
```

**图表来源**
- [rules.rs:1-30](file://crates/qms-kernel/src/rules.rs#L1-L30)
- [rules.rs:31-145](file://crates/qms-kernel/src/rules.rs#L31-L145)
- [rules.rs:146-200](file://crates/qms-kernel/src/rules.rs#L146-L200)

**本节来源**
- [rules.rs:1-145](file://crates/qms-kernel/src/rules.rs#L1-L145)
- [rules.rs:146-200](file://crates/qms-kernel/src/rules.rs#L146-L200)

### closure —— 关闭阻断判定

#### 主要类型与职责

`closure` 模块把“什么情况下不能关闭一个事件”建模为封闭枚举。`ClosureBlocker` 覆盖了测试、证据、隔离、CAPA、效果评价与来源同步等多个维度。

关键输入是 `ClosureInput`，包含：

- 必测项及当前状态
- 证据捕获时间与最长存活秒数
- 隔离行动摘要
- CAPA 摘要
- 是否已做效果评价
- 各来源同步健康信息
- 判定时间

#### 关键参数与返回值

| 函数 | 输入 | 输出 |
|---|---|---|
| `remaining_independent_holds` | holds、released_action_id | 除被释放外的其余锁定 |
| assess_closure 相关 API | ClosureInput | 成功或 `Vec<ClosureBlocker>` |

常见误用方式包括：

1. 删除某条隔离记录就认为所有 hold 都解除；函数明确要求传入要释放的具体 action_id。
2. 把 `TestRequirement` 的空 status 当 Normal 处理。
3. 用不同时钟比较证据年龄与 `as_of`。
4. 让一次 close 尝试同时消费多个阻断原因；应该先向调用方返回全部阻断清单。
5. 认为通过 closure 就能关闭一个尚未进入 EffectivenessReview 的事件。

```mermaid
flowchart TD
    Input["ClosureInput"] --> Tests{"必需测试齐全？"}
    Tests -->|否| MissingTest["MissingTest"]
    Tests --> Abnormal{"测试正常？"}
    Abnormal -->|否| AbnormalTest["AbnormalTest"]
    Abnormal --> Reviewed{"已审阅？"}
    Reviewed -->|否| Unreviewed["UnreviewedTest"]
    Reviewed --> Expired{"测试过期？"}
    Expired -->|否| EvidenceCheck["证据是否过期"]
    EvidenceCheck --> ContainmentCheck["隔离是否仍然阻塞"]
    ContainmentCheck --> CapaCheck["CAPA 是否必要且有效"]
    CapaCheck --> ReviewCheck["效果评审是否存在"]
    ReviewCheck --> SyncCheck["来源同步是否健康"]
    SyncCheck --> Ready{"无阻断？"}
    Ready -->|否| Blocker["返回一个 ClosureBlocker"]
    Ready -->|是| Allow["允许继续关闭决策"]
```

**图表来源**
- [closure.rs:12-70](file://crates/qms-kernel/src/closure.rs#L12-L70)
- [closure.rs:71-176](file://crates/qms-kernel/src/closure.rs#L71-L176)
- [closure.rs:177-200](file://crates/qms-kernel/src/closure.rs#L177-L200)

**本节来源**
- [closure.rs:1-126](file://crates/qms-kernel/src/closure.rs#L1-L126)
- [closure.rs:127-200](file://crates/qms-kernel/src/closure.rs#L127-L200)

### signature —— 电子签名数据

#### 主要类型与职责

`signature` 模块定义“人类电子签名”的数据结构及其含义。它包含：

- `SigningMeaning`：REVIEW、APPROVAL、CLOSE、RELEASE、EFFECTIVENESS
- `Signature`：签名人、签名人类型、含义、对象版本、记录摘要

最关键的设计是 `SIGNER_KIND_HUMAN` 常量与构造函数共同保证：任何人不可能通过普通构造函数创建非人类签名。

#### 关键参数与返回值

| 函数 | 输入 | 返回值 |
|---|---|---|
| `Signature::human` | signer_actor_id、signing_meaning、object_version、record_digest | `Signature` |

常见误用方式包括：

1. 在协议层直接把服务端签名人类型改为 AGENT 或 SYSTEM。
2. 只用 `signer_actor_id` 代表“人已审批”，而忽略 `signing_meaning`。
3. 把 record_digest 当成整个消息原样的原始 bytes，应与其序列化契约保持一致。
4. 忽略 `object_version`，导致旧签名在记录升级后被误认。

```mermaid
classDiagram
    class SigningMeaning {
        +Review
        +Approval
        +Close
        +Release
        +Effectiveness
    }

    class Signature {
        +signer_actor_id Uuid
        +signer_kind string
        +signing_meaning SigningMeaning
        +object_version i64
        +record_digest String
    }

    Signature --> SigningMeaning : "表达审批意图"
    Signature ..> SIGNER_KIND_HUMAN : "人类签名人常量"
```

**图表来源**
- [signature.rs:1-35](file://crates/qms-kernel/src/signature.rs#L1-L35)
- [signature.rs:36-68](file://crates/qms-kernel/src/signature.rs#L36-L68)

**本节来源**
- [signature.rs:1-68](file://crates/qms-kernel/src/signature.rs#L1-L68)

### command —— 控制命令

#### 主要类型与职责

`command` 模块表达平台向来源系统发出的控制命令。一条命令必须携带：

- 唯一命令 ID
- 目标来源系统
- 目标业务 ID
- 目标版本
- 授权依据
- 截止时间

它明确拒绝直达来源数据库的通道；平台不拥有来源主数据。

#### 关键参数与返回值

| 函数 | 输入 | 返回值 |
|---|---|---|
| `validate_command` | control_command、issued_command_ids、now | `Result<(), CommandError>` |
| `assert_deliverable` | control_command、now | `Result<(), CommandError>` |
| `deadline_allows_delivery` | deadline_at、now | `Result<(), CommandError>` |
| `check_target_version` | control_command、actual_version | `Result<(), CommandError>` |

`AUTHORIZATION_KINDS` 限制可用的授权依据类型为 G3_SIGNATURE、POLICY、DELEGATION 与 HUMAN_DECISION。

常见误用方式包括：

1. 留空命令 ID 或使用空格填充。
2. 重复下发相同命令 ID。
3. 把目标版本传为空串。
4. 使用未在白名单中的授权依据。
5. 在当前时间之后才校验 `deadline_at`。
6. 在 deliver 阶段省略版本一致性检查。

```mermaid
flowchart TD
    Enter["validate_command(command, ids, now)"] --> IdBlank{"命令 ID 是否为空？"}
    IdBlank -->|是| EmptyId["EmptyCommandId"]
    IdBlank -->|否| Duplicate{"ID 是否已存在？"}
    Duplicate -->|是| Dup["DuplicateCommandId"]
    Duplicate -->|否| Target{"target_source_system 与 target_ref 是否存在？"}
    Target -->|否| MissingTarget["MissingTarget"]
    Target -->|是| Version{"target_version 是否为空？"}
    Version -->|是| MissingVersion["MissingTargetVersion"]
    Version -->|否| Auth{"授权依据有效？"}
    Auth -->|否| MissingAuth["MissingAuthorizationBasis 或 UnknownAuthorizationKind"]
    Auth -->|是| Deadline{"deadline 已过？"}
    Deadline -->|是| Past["DeadlineInPast"]
    Deadline -->|否| Pass["校验通过"]
```

**图表来源**
- [command.rs:1-42](file://crates/qms-kernel/src/command.rs#L1-L42)
- [command.rs:43-110](file://crates/qms-kernel/src/command.rs#L43-L110)
- [command.rs:111-200](file://crates/qms-kernel/src/command.rs#L111-L200)

**本节来源**
- [command.rs:1-110](file://crates/qms-kernel/src/command.rs#L1-L110)
- [command.rs:111-200](file://crates/qms-kernel/src/command.rs#L111-L200)

### citation —— 引用与引证

#### 主要类型与职责

`citation` 模块处理 AI 起草引用是否可解析并且处于适用窗口。它包括：

- 15 种可解析的 `RefType`
- 引用者提交的 `Citation`
- 服务端实际可解析的 `ResolvableRef`
- 租户级索引 `CitationIndex`
- 引用检查结果 `CitationCheck`
- 明确标注“可解析不等于证据成立”的注释常量

重要语义是：引用存在只是必要条件，不是结论成立的充分证据。

#### 关键参数与返回值

| 组件 | 作用 |
|---|---|
| `CitationIndex` | 按租户、引用类型、ID 与版本查找 |
| `ResolvableRef.applicable` | 指明该引用是否适用于当前业务目的 |
| `applicable_from / applicable_until` | 限定适用的时间窗口 |
| `validate_citations` | 检查至少一个引用、是否可解析、是否在适用窗口 |
| `CitationCheck` | 返回引用总数、可解析数量与“非证据”注释 |

常见误用方式包括：

1. 把 cross-tenant 的引用当作已解析。索引要求 `tenant_id` 完全一致。
2. 只检查 `ref_id`，忽略 `ref_type` 与 `version`。
3. 认为 `applicable == true` 就表示内容正确；文档明确指出这不是 proof。
4. 忽略 `applicable_until`，使已到期的控制文档仍然被视为当前版本。
5. 传入空引用集合并通过验证；契约要求至少有一条可解析且适用的引用。

```mermaid
sequenceDiagram
    participant Draft as "AI_DRAFTED 构造方"
    participant Index as "CitationIndex"
    participant Validator as "validate_citations"

    Draft->>Index: find(tenant, ref_type, ref_id, version)
    Index-->>Draft: ResolvableRef 或 None

    Draft->>Validator: 校验引用集合
    Validator->>Index: 逐项解析
    Validator->>Validator: 检查 applicable 与适用时间窗口
    Validator-->>Draft: CitationCheck 或 CitationError

    Note over Validator: 可解析且不退出时间窗仅是必要条件
```

**图表来源**
- [citation.rs:1-76](file://crates/qms-kernel/src/citation.rs#L1-L76)
- [citation.rs:77-144](file://crates/qms-kernel/src/citation.rs#L77-L144)
- [citation.rs:145-200](file://crates/qms-kernel/src/citation.rs#L145-L200)

**本节来源**
- [citation.rs:1-200](file://crates/qms-kernel/src/citation.rs#L1-L200)
- [citations_and_traits.rs:14-117](file://crates/qms-kernel/tests/citations_and_traits.rs#L14-L117)

### change_identification —— 版本无关的来源变更标识

#### 主要类型与职责

`change_identification` 处理来源系统不报告版本号时的变更标识问题。它有两种方案：

- `SOURCE_VERSION`：来源系统提供自身版本。
- `PAYLOAD_DIGEST`：来源系统不提供版本，用负载摘要作为变更键。

平台绝不为无版本来源系统发明版本或收集时间。

#### 关键参数与返回值

| 函数 | 输入 | 返回值 |
|---|---|---|
| `identify_change` | source_version、payload_hash、declared | `ChangeIdentity` 或 `ChangeError` |

行为优先级非常关键：**实际报告的版本始终优先于数据合约中声明的方案**。如果版本不存在，则需要数据合约声明使用摘要方案，并且摘要键非空。

常见误用方式包括：

1. 用空字符串、空白字符串表示无版本。它会被视为“无版本”，但不会被安全地转换为 `1` 之类伪版本。
2. 在数据来源合约未声明 `PAYLOAD_DIGEST` 时直接取摘要。
3. 把未提供摘要键的系统放入去重索引。
4. 认为 `ChangeScheme` 能解析出任何第三方格式；它只支持平台定义的两个名称。

```mermaid
flowchart TD
    Version["source_version"] --> Trim["去除首尾空白"]
    Trim --> HasVersion{"是否有非空版本？"}
    HasVersion -->|是| UseVersion["使用 SOURCE_VERSION"]
    HasVersion -->|否| Declared["检查数据合约声明"]
    Declared --> DigestDeclared{"是否声明 PAYLOAD_DIGEST？"}
    DigestDeclared -->|否| VersionRequired["VersionRequired"]
    DigestDeclared -->|是| DigestTrim["裁剪摘要键"]
    DigestTrim --> EmptyDigest{"摘要是否为空？"}
    EmptyDigest -->|是| DigestRequired["DigestRequired"]
    EmptyDigest -->|否| UseDigest["使用 PayloadDigest"]
```

**图表来源**
- [change_identification.rs:1-48](file://crates/qms-kernel/src/change_identification.rs#L1-L48)
- [change_identification.rs:49-104](file://crates/qms-kernel/src/change_identification.rs#L49-L104)

**本节来源**
- [change_identification.rs:1-104](file://crates/qms-kernel/src/change_identification.rs#L1-L104)
- [change_identification.rs:1-101](file://crates/qms-kernel/tests/change_identification.rs#L1-L101)

## 依赖关系分析

qms-kernel 的外部依赖尽量保持轻量。核心 crate 只依赖 serde、serde_json、uuid、chrono 与 sm3，不包含 HTTP 或数据库库。测试依赖额外启用 serde_json，但不改变库的二进制契约。

```mermaid
graph TB
    Cargo["Cargo.toml"]
    Deps["crate 依赖"]
    Serde["serde"]
    Json["serde_json"]
    Uuid["uuid"]
    Time["chrono"]
    Hash["sm3"]

    Cargo --> Deps
    Deps --> Serde
    Deps --> Json
    Deps --> Uuid
    Deps --> Time
    Deps --> Hash

    Sub["功能模块"]
    Deps --> Sub
```

**图表来源**
- [Cargo.toml:1-22](file://crates/qms-kernel/Cargo.toml#L1-L22)

### 模块间依赖

| 上游模块 | 下游模块 | 用途 |
|---|---|---|
| fsm | gate | 将 Actor 与 Action 交给门禁评估 |
| fsm | closure | 读取 `closure_blockers` 与 `signature_present` |
| traits | schema | 用 schema 编译与 validate 验证 Trait 负载 |
| gate | 外部 | 被 command、fsm、acceptance 等组合 |
| closure | cap、containment、sync | 聚合测试、CAPA、隔离与来源同步健康 |
| schema | chrono、uuid | 校验 date-time、date 与 uuid 格式 |

**本节来源**
- [fsm.rs:1-8](file://crates/qms-kernel/src/fsm.rs#L1-L8)
- [traits.rs:6-12](file://crates/qms-kernel/src/traits.rs#L6-L12)
- [schema.rs:1-13](file://crates/qms-kernel/src/schema.rs#L1-L13)
- [cargo-toml](file://crates/qms-kernel/Cargo.toml)

## 性能与边界特性

这些模块均为纯函数或内存计算，典型复杂度如下：

| 模块 | 时间复杂度 | 空间特性 |
|---|---|---|
| fsm rule 查找 | O(n) | 静态规则数组 |
| gate authorize | 常数十步判定 | 不持有请求数据所有权 |
| schema compile | 与 schema 树大小成正比 | 克隆根 Value |
| schema validate | 与实例树大小乘以路径深度成正比 | 累积所有 `ValidationIssue` |
| traits | 线性遍历定义数组 | 每个 trait 对应一份静态 schema |
| rules | 每个规则 O(1) payload 读取 | 无状态 |
| closure | 与 tests、evidence、holds、source_sync 成正比 | 返回阻断清单 |
| citation index | 与引用数量成正比 | 单 tenant 过滤 |
| change_identification | 常数时间 | 仅拷贝 key |

优化建议：

- 对 large validation 场景，先在 schema 层拒绝明显非法类型，避免深层对象校验。
- 对大量 test/evidence 的关闭评估，应在调用层对空集合提前短路。
- 引用解析应当由上层缓存 `CitationIndex`，不要在每次调用中重建大型解析表。
- 规则评估应避免对 payload 做多次昂贵的重复解析；当前 helper 已集中在单一函数中。

[本节未直接分析具体源码行，故不附“本节来源”]

## 故障排查指南

### 事件无法转移

症状：`check_transition` 失败。

排查步骤：

1. 先看错误类型。
   - `Gate`：先用 `gate::authorize` 单独打印 Actor 与 Action。
   - `IllegalTransition`：检查 `from` 和 `to` 是否存在静态规则。
   - `GuardFailed`：检查 `TransitionContext` 中隔离计数、CAPA 与闭包阻断。
2. 如果是 `Guard::ClosureReady`，查看 closure 返回的 `ClosureBlocker` 列表。
3. 如果涉及 Agent，确认它不是被 g3 动作拒绝。

相关测试覆盖了 G0～G3、agent 受限动作、预授权数量与站点范围。

**本节来源**
- [fsm.rs:52-105](file://crates/qms-kernel/src/fsm.rs#L52-L105)
- [fsm_and_gates.rs:66-200](file://crates/qms-kernel/tests/fsm_and_gates.rs#L66-L200)

### 命令无法下发或无法交付

症状：`validate_command`、`assert_deliverable` 或 `check_target_version` 失败。

排查步骤：

1. `COMMAND_ID_REQUIRED` 或 `COMMAND_ID_NOT_UNIQUE`：检查命令 ID 是否空白或重复。
2. `COMMAND_TARGET_REQUIRED`：检查 `target_source_system` 与 `target_ref`。
3. `COMMAND_AUTHORIZATION_KIND_UNKNOWN`：检查是否落在 `AUTHORIZATION_KINDS` 内。
4. `COMMAND_DEADLINE_IN_PAST`：签发时间晚于现在。
5. `COMMAND_EXPIRED`：交付时间晚于截止时间。
6. `COMMAND_SOURCE_DATABASE_WRITE_REFUSED`：通道不是来源系统业务 API。

**本节来源**
- [command.rs:57-110](file://crates/qms-kernel/src/command.rs#L57-L110)
- [command.rs:111-200](file://crates/qms-kernel/src/command.rs#L111-L200)

### 来源记录无法去重或无法识别变更

症状：`identify_change` 返回 `ChangeError`。

排查步骤：

1. `SOURCE_VERSION_REQUIRED`：来源版本为空或未传，且数据合约未声明 `PAYLOAD_DIGEST`。
2. `SOURCE_CHANGE_KEY_REQUIRED`：已声明摘要方案，但哈希为空。
3. 确认空版本不被视为真实版本；空版本应走摘要方案。
4. 若有来源版本，它会优先于 `ChangeScheme::PayloadDigest`。

**本节来源**
- [change_identification.rs:49-104](file://crates/qms-kernel/src/change_identification.rs#L49-L104)
- [change_identification.rs:1-101](file://crates/qms-kernel/tests/change_identification.rs#L1-L101)

### 引用校验失败

症状：`validate_citations` 失败。

排查步骤：

1. `CITATION_REQUIRED`：引用集合为空。
2. `CITATION_NOT_FOUND`：引用类型、ID、版本或租户不匹配。
3. `CITATION_VERSION_NOT_APPLICABLE`：`applicable` 为假或已过期。
4. `CITATION_OUT_OF_SCOPE`：引用超出范围。

**本节来源**
- [citation.rs:145-200](file://crates/qms-kernel/src/citation.rs#L145-L200)
- [citations_and_traits.rs:14-117](file://crates/qms-kernel/tests/citations_and_traits.rs#L14-L117)

### Trait 负载被拒

症状：`validate_trait_payload` 返回 `TraitError`。

排查步骤：

1. `TRAIT_NOT_FOUND`：名称不在 `TRAIT_NAMES` 和 `DEFINITIONS` 中。
2. `TRAIT_PAYLOAD_INVALID`：schema 编译失败或实例违反 required、type、enum、格式等约束。
3. 对 `inspection_result.status`，只接受 NORMAL、ABNORMAL、MISSING、UNREVIEWED、EXPIRED。

**本节来源**
- [traits.rs:33-62](file://crates/qms-kernel/src/traits.rs#L33-L62)
- [citations_and_traits.rs:118-169](file://crates/qms-kernel/tests/citations_and_traits.rs#L118-L169)

### Schema 编译失败

症状：`Schema::compile` 失败。

排查步骤：

1. 检查 keyword 是否在支持列表中。
2. 检查 `type` 是否在支持类型列表中。
3. 检查 `format` 是否只使用 uuid、date-time、date。
4. 检查 oneOf/anyOf/allOf 是否为非空数组。
5. 检查 `$defs`、`properties`、`items` 的结构是否为对象或数组。

**本节来源**
- [schema.rs:38-115](file://crates/qms-kernel/src/schema.rs#L38-L115)
- [schema.rs:116-200](file://crates/qms-kernel/src/schema.rs#L116-L200)

## 结论

qms-kernel 通过十个相互协作的基础设施模块，把 OMNI-QMS 的质量流程拆解为一系列可验证、可审计、可回放的纯判断。它的设计重点有三项：

1. **失败必须显式。** 每个模块都用具名错误表达语义，而不是抛出或静默忽略。
2. **权限必须分层。** gate 先定人机与高价值动作，fsm 再用状态与守卫限制业务时序，closure 再用多源证据确保最终关闭安全。
3. **契约必须白名单化。** schema、规则 id、授权种类、来源变更方案都采用静态或白名单机制，使扩展可评审、不可随意注入。

能力域模块应把这些模块视为公共契约层：引用 `Actor` 与服务端身份，而不是浏览器身份；引用 `Action` 和 `Gate`，而不是字符串；引用 `ValidateTraitPayload` 和 `Schema`，而不是手写字段判断；引用 `ControlCommand` 和 `ChangeIdentity`，而不是直接拼接来源系统查询。这样，API、outbox worker、自动化 OQ 与 Web 界面才能共享同一条确定性质量链。