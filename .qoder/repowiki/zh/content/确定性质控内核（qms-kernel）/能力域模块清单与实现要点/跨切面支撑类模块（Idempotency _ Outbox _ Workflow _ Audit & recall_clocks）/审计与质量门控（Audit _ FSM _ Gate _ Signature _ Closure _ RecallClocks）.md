# 审计与质量门控（Audit / FSM / Gate / Signature / Closure / RecallClocks）

<cite>
**本文档引用的文件**
- [audit.rs](file://crates/qms-kernel/src/audit.rs)
- [fsm.rs](file://crates/qms-kernel/src/fsm.rs)
- [gate.rs](file://crates/qms-kernel/src/gate.rs)
- [signature.rs](file://crates/qms-kernel/src/signature.rs)
- [closure.rs](file://crates/qms-kernel/src/closure.rs)
- [recall_clocks.rs](file://crates/qms-kernel/src/recall_clocks.rs)
- [platform_core.sql](file://migrations/20261205000001_platform_core.sql)
- [recall_statutory.sql](file://migrations/20261205000006_recall_statutory.sql)
- [acceptance_gates.sql](file://migrations/20261205000011_acceptance_gates.sql)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构定位](#项目结构定位)
3. [核心模块总览](#核心模块总览)
4. [审计链：SM3 租户独立审计链](#审计链sm3-租户独立审计链)
5. [质量事件状态机](#质量事件状态机)
6. [授权门控模型](#授权门控模型)
7. [电子签名判定](#电子签名判定)
8. [关闭条件评估](#关闭条件评估)
9. [法定召回时钟](#法定召回时钟)
10. [公共函数契约一览](#公共函数契约一览)
11. [调用路径与迁移结构关系](#调用路径与迁移结构关系)
12. [性能与可扩展性](#性能与可扩展性)
13. [故障排查](#故障排查)
14. [结论](#结论)

## 引言

本专题文档聚焦 `qms-kernel` 中构成质量体系可信执行边界的一组核心模块：审计链、质量事件有限状态机、授权门控、电子签名、关闭条件和法定召回时钟。这些模块共同实现以下目标：

- 通过每个租户独立的 SM3 哈希链记录审计事实；
- 用显式规则表驱动质量事件的状态转移；
- 由 G0 到 G3 的门控和拒绝语义阻止非授权或高风险操作；
- 将人类签名与关闭、放行、批准等含义绑定；
- 在关闭前收集测试、证据、隔离措施、CAPA 及源系统健康结果；
- 以纯函数方式评估法定召回阶段，而不代替监管决策。

本文同时给出公共类型与函数的 Rust 语义、输入输出、失败分支，并说明它们如何串联成一条从事件路由到召回评估的完整执行链。

## 项目结构定位

这六个模块都位于 `crates/qms-kernel/src` 目录下，属于平台内核能力层，不直接面向 HTTP 请求，但被 API 层、工作流引擎、审计写入器和召回评估流程引用。数据层面则由一系列迁移文件提供持久化支撑：

| 迁移文件 | 主要作用 |
|---|---|
| [platform_core.sql](file://migrations/20261205000001_platform_core.sql) | 创建租户、 actor、质量事件、事件修订、隔离措施、纠正预防措施、审计记录等基础表 |
| [recall_statutory.sql](file://migrations/20261205000006_recall_statutory.sql) | 向 `recalls` 表增加召回法定里程碑列 |
| [acceptance_gates.sql](file://migrations/20261205000011_acceptance_gates.sql) | 创建验收门禁所需的轮次、缺陷、签署确认、关门记录和基准表 |

```mermaid
graph TB
    subgraph "内核模块"
        Audit["audit.rs<br/>SM3 审计链"]
        Fsm["fsm.rs<br/>质量事件状态机"]
        Gate["gate.rs<br/>G0 到 G3 授权门控"]
        Signature["signature.rs<br/>电子签名"]
        Closure["closure.rs<br/>关闭条件"]
        RecallClocks["recall_clocks.rs<br/>法定召回时钟"]
    end

    subgraph "持久化迁移"
        PlatformCore["20261205000001_platform_core.sql<br/>审计链与事件表"]
        RecCallStatutory["20261205000006_recall_statutory.sql<br/>召回法定里程碑列"]
        AcceptanceGates["20261205000011_acceptance_gates.sql<br/>验收门禁表"]
    end

    Fsm --> Gate
    Fsm --> Closure
    Fsm --> Signature
    Fsm --> Audit
    Closure --> Audit
    RecallClocks --> Audit
    PlatformCore --> Audit
    PlatformCore --> Fsm
    PlatformCore --> Gate
    PlatformCore --> Signature
    PlatformCore --> Closure
    RecCallStatutory --> RecallClocks
    AcceptanceGates --> Fsm
```

**图示来源**
- [audit.rs:1-182](file://crates/qms-kernel/src/audit.rs#L1-L182)
- [fsm.rs:1-279](file://crates/qms-kernel/src/fsm.rs#L1-L279)
- [gate.rs:1-516](file://crates/qms-kernel/src/gate.rs#L1-L516)
- [signature.rs:1-68](file://crates/qms-kernel/src/signature.rs#L1-L68)
- [closure.rs:1-362](file://crates/qms-kernel/src/closure.rs#L1-L362)
- [recall_clocks.rs:1-297](file://crates/qms-kernel/src/recall_clocks.rs#L1-L297)
- [platform_core.sql](file://migrations/20261205000001_platform_core.sql)
- [recall_statutory.sql:1-12](file://migrations/20261205000006_recall_statutory.sql#L1-L12)
- [acceptance_gates.sql:1-127](file://migrations/20261205000011_acceptance_gates.sql#L1-L127)

**小节来源**
- [audit.rs:1-20](file://crates/qms-kernel/src/audit.rs#L1-L20)
- [fsm.rs:1-40](file://crates/qms-kernel/src/fsm.rs#L1-L40)
- [gate.rs:1-40](file://crates/qms-kernel/src/gate.rs#L1-L40)

## 核心模块总览

| 模块 | 职责 | 关键失败语义 | 下游消费者 |
|---|---|---|---|
| 审计 | 生成租户独立审计起点，序列化记录字段，计算链式哈希，验证序列、前后哈希与记录哈希 | 序列错乱、prev_hash 断裂、规范序列化失败、record_hash 不一致 | 所有写入口、审计验证面板、外部归档锚点 |
| 状态机 | 定义八种质量事件状态和合法转移 | 非法转移、守卫失败、授权失败、有效性评审回退误判 | 事件工作区、转换按钮、API 路由 |
| 门控 | 定义身份、动作、G0 至 G3 和拒绝原因 | 未认证、身份不符合、权限不足、代理过期、范围不匹配、数量越界、站点越界 | 工作流过渡、预授权校验、委托校验 |
| 签名 | 声明人类签名的含义并强制 signer_kind 为 HUMAN | 无法通过对象版本、记录摘要、签名含义校验 | 关闭、放行、效果评价、审批 |
| 关闭 | 汇总测试、证据、隔离、CAPA 与源系统健康判断是否可关闭 | 缺失测试、异常测试、证据过期、隔离未完成、CAPA 无效、源数据不可信 | 关闭守卫、关闭面板、审计归档 |
| 召回时钟 | 根据召回级别和里程碑计算法定截止发现项 | 起始超期、完成超期、延期未经批准、进度报告超时、公开通知必须 | 召回面板、合规报表、审计记录 |

## 审计链：SM3 租户独立审计链

### 设计意图

审计注释明确声明，每条规范化审计记录都与其先前摘要链接。SM3 能够检测已记录审计条目的不同步变更，但它不能证明数据来源真实性，也不能抵御特权攻击者在不引入外部锚定情况下重写整条链。因此该链更适合做“平台已记录的事实链”，而不是数据来源绝对真实性的唯一证明。

### 起点哈希

`genesis_hash(tenant_id)` 使用固定字符串模板，把租户标识拼接到版本号前缀后，再返回 SM3 十六进制摘要。其作用是让不同租户获得互相独立的链起点。

### 审计记录字段

`AuditRecord` 包含下列关键字段：

| 字段 | 语义 |
|---|---|
| `id` | 随机生成的审计记录主键 |
| `tenant_id` | 租户标识 |
| `seq` | 单调递增的序列号 |
| `occurred_at` | 发生时间 |
| `actor_kind` | 操作者种类 |
| `actor_id` | 操作者主键 |
| `action` | 动作 |
| `category` | 分类 |
| `object_type` | 可选对象类型 |
| `object_id` | 可选对象标识 |
| `request_id` | 可选请求标识 |
| `correlation_id` | 可选关联标识 |
| `payload` | JSON 载荷 |
| `prev_hash` | 上一条记录的 record_hash |
| `record_hash` | 当前记录对 prev_hash 和自身规范形式计算的哈希 |

### 规范化与哈希计算

`AuditRecord::new` 先构造记录实例，把发生时间用 `truncate_to_micros` 截断，然后依次调用 `recompute_hash()` 得到 `record_hash`。

`canonical_form()` 把一组固定字段按固定顺序组成 JSON 值，再通过规范化工具产生确定性字符串。参与字段包括 tenant_id、seq、occurred_at、actor_kind、actor_id、action、category、object_type、object_id、request_id、coronation_id、payload、prev_hash。

`recompute_hash()` 把 `prev_hash` 与 canonical form 拼接，再传入 SM3 散列函数。这条公式是链式校验的基础。

### 微秒截断的意义

`timestamptz` 在数据库往返时可能出现纳秒舍入差异。`truncate_to_micros` 以微秒为单位重新构造时间戳，避免存储后再读回改变 `canonical_form()` 的输出，从而保证哈希稳定。

### 链验证

`verify_chain(tenant_id, records)` 要求记录按 seq 升序提交：

1. 使用 `genesis_hash(tenant_id)` 作为预期前一哈希；
2. 逐条比较实际 seq 是否为期望序列号；
3. 比较 `prev_hash` 与上一记录的 record_hash；
4. 用当前记录字段与 `prev_hash` 重新计算哈希，并与 `record_hash` 比较；
5. 成功后把 `record_hash` 放入 `expected_prev`，继续下一条。

返回的 `ChainVerification` 含四部分：

| 字段 | 含义 |
|---|---|
| `valid` | 整链是否完全通过 |
| `checked` | 成功检查的记录数量 |
| `broken_at_seq` | 首个失败记录的 seq，若无则为空 |
| `reason` | 失败原因的字符串 |

三种失败语义分别是：

- **序列断裂**：实际 seq 不等于期望值；
- **prev_hash 断裂**：当前记录的 prev_hash 与上一条记录的 record_hash 不一致；
- **记录哈希断裂**：record_hash 与 `SM3(prev_hash || canonical_form())` 不一致，或记录规范序列化失败。

### 限制说明常量

`AUDIT_LIMITATION_NOTE` 保存一段机器可读与人类可读兼用的说明，强调审计链检测的是记录后的不一致，而非源头正确性，也不足以防止拥有特权的攻击者在没有外部锚定时重写整条链。

```mermaid
flowchart TD
    Start(["verify_chain 入口"]) --> Genesis["生成租户起点哈希"]
    Genesis --> Loop{"还有下一条记录?"}
    Loop -->|是| CompareSeq["比较实际 seq 与期望 seq"]
    CompareSeq --> SeqOk{"序列连续?"}
    SeqOk -->|否| BrokenSeq["返回 broken_at_seq = 实际 seq"]
    SeqOk -->|是| ComparePrev["比较 prev_hash 与上一记录哈希"]
    ComparePrev --> PrevOk{"前一哈希衔接?"}
    PrevOk -->|否| BrokenPrev["返回 prev_hash 不匹配"]
    PrevOk -->|是| Recompute["计算 SM3(prev_hash + 规范形式)"]
    Recompute --> HashOk{"record_hash 一致?"}
    HashOk -->|否| BrokenHash["返回记录哈希不匹配"]
    HashOk -->|是| Advance["更新前一哈希并递增检查计数"]
    Advance --> Loop
    Loop -->|否| Valid(["返回 valid=true 与 checked 数"])
    BrokenSeq --> End(["退出"])
    BrokenPrev --> End
    BrokenHash --> End
```

**图示来源**
- [audit.rs:56-91](file://crates/qms-kernel/src/audit.rs#L56-L91)
- [audit.rs:96-140](file://crates/qms-kernel/src/audit.rs#L96-L140)
- [audit.rs:142-181](file://crates/qms-kernel/src/audit.rs#L142-L181)

**小节来源**
- [audit.rs:1-20](file://crates/qms-kernel/src/audit.rs#L1-L20)
- [audit.rs:22-54](file://crates/qms-kernel/src/audit.rs#L22-L54)
- [audit.rs:56-91](file://crates/qms-kernel/src/audit.rs#L56-L91)
- [audit.rs:96-140](file://crates/qms-kernel/src/audit.rs#L96-L140)
- [audit.rs:142-181](file://crates/qms-kernel/src/audit.rs#L142-L181)

## 质量事件状态机

### 状态枚举

`EventState` 是质量事件的生命周期状态，共八个取值：

| 状态 | 字符串值 |
|---|---|
| AiDrafted | AI_DRAFTED |
| Open | OPEN |
| ContainmentInProgress | CONTAINMENT_IN_PROGRESS |
| Investigation | INVESTIGATION |
| CapaInProgress | CAPA_IN_PROGRESS |
| EffectivenessReview | EFFECTIVENESS_REVIEW |
| Closed | CLOSED |
| Cancelled | CANCELLED |

`as_str` 用于序列化与显示，`parse` 支持反序列化。两者保持一对一映射，`parse` 对未知字符串返回空。

### 守卫

`Guard` 表达转移前置条件：

| 守卫 | 含义 |
|---|---|
| None | 不需要额外业务守卫 |
| NoPendingContainment | 不允许存在待处理的隔离措施 |
| CapaEffectivenessRecorded | 必须存在 CAPA 且 CAPA 有效性已被记录 |
| ClosureReady | 满足关闭所需全部前置条件 |
| DraftAcceptance | AI 草稿需经接受方可开放 |

### 上下文

`TransitionContext` 为守卫提供计数与布尔标记：

| 字段 | 含义 |
|---|---|
| `pending_containment` | 待处理隔离数量 |
| `acknowledged_containment` | 已确认隔离数量 |
| `verified_containment` | 已验证隔离数量 |
| `failed_containment` | 失败隔离数量 |
| `has_capa` | 是否关联 CAPA |
| `capa_effective` | CAPA 有效性结果，可为空表示尚未记录 |
| `effectiveness_reviewed` | 有效性评审是否已记录 |
| `closure_blockers` | 关闭阻断清单 |
| `signature_present` | 是否存在人类签名 |

### 失败类型

`FsmError` 有三种分支：

1. `IllegalTransition { from, to }`：状态转移不在规则表中；
2. `GuardFailed { guard, reason }`：状态规则存在，但特定守卫不满足；
3. `Gate(Denial)`：底层授权门控拒绝。

`message()` 会优先输出人类可读信息。对于 `Gate` 分支，消息来自拒绝原因。

### 规则表

`RULES` 是静态数组，每一条规则包含 from、to、guard 和 action。重要转移包括：

| 起始状态 | 目标状态 | 守卫 | 动作 |
|---|---|---|---|
| AI_DRAFTED | OPEN | DraftAcceptance | WriteRecord |
| AI_DRAFTED | CANCELLED | None | WriteRecord |
| OPEN | CONTAINMENT_IN_PROGRESS | None | WriteRecord |
| OPEN | INVESTIGATION | None | WriteRecord |
| OPEN | CANCELLED | None | WriteRecord |
| CONTAINMENT_IN_PROGRESS | INVESTIGATION | NoPendingContainment | WriteRecord |
| CONTAINMENT_IN_PROGRESS | CANCELLED | None | WriteRecord |
| INVESTIGATION | CAPA_IN_PROGRESS | None | WriteRecord |
| INVESTIGATION | CANCELLED | None | WriteRecord |
| CAPA_IN_PROGRESS | EFFECTIVENESS_REVIEW | CapaEffectivenessRecorded | WriteRecord |
| CAPA_IN_PROGRESS | INVESTIGATION | None | WriteRecord |
| EFFECTIVENESS_REVIEW | CLOSED | ClosureReady | CloseRecord |
| EFFECTIVENESS_REVIEW | INVESTIGATION | None | WriteRecord |
| EFFECTIVENESS_REVIEW | CANCELLED | None | WriteRecord |

### 检查顺序

`check_transition(actor, from, to, context)` 的执行顺序如下：

1. 查找规则；找不到时返回 `IllegalTransition`；
2. 通过 `authorize(actor, rule.action)` 做授权检查；失败时包装为 `Gate(Denial)`；
3. 如果从 EFFECTIVENESS_REVIEW 回到 INVESTIGATION，要求 `capa_effective == Some(false)`，否则再次返回 `IllegalTransition`；
4. 逐个判定守卫：
   - `NoPendingContainment` 在 pending_containment 大于零时拒绝；
   - `CapaEffectivenessRecorded` 要求 has_capa 且 capa_effective 不是空值；
   - `ClosureReady` 要求 closure_blockers 为空、signature_present 为真、has_capa 为真、capa_effective 为 true、effectiveness_reviewed 为真。

这一顺序的关键意义是：即使所有守卫都会通过，agent 也可能因 gate.authorization 失败而被拒绝，从而避免 agent 抵达高风险状态转移。

```mermaid
sequenceDiagram
    participant Caller as "调用方"
    participant Fsm as "fsm.check_transition"
    participant Rule as "规则查找"
    participant Gate as "gate.authorize"
    participant Guard as "守卫判定"

    Caller->>Fsm: "actor, from, to, context"
    Fsm->>Rule: "find_rule(from, to)"
    Rule-->>Fsm: "Rule 或 None"
    alt 规则不存在
        Fsm-->>Caller: "IllegalTransition"
    else 找到规则
        Fsm->>Gate: "authorize(actor, action)"
        Gate-->>Fsm: "授权通过或 Denial"
        opt 关闭后重新调查
            Fsm->>Fsm: "检查 cap_effective 是否等于 false"
        end
        Fsm->>Guard: "按守卫判定"
        Guard-->>Fsm: "通过或 GuardFailed"
        Fsm-->>Caller: "Ok 或 FsmError"
    end
```

**图示来源**
- [fsm.rs:42-77](file://crates/qms-kernel/src/fsm.rs#L42-L77)
- [fsm.rs:130-211](file://crates/qms-kernel/src/fsm.rs#L130-L211)
- [fsm.rs:213-278](file://crates/qms-kernel/src/fsm.rs#L213-L278)

**小节来源**
- [fsm.rs:1-40](file://crates/qms-kernel/src/fsm.rs#L1-L40)
- [fsm.rs:42-77](file://crates/qms-kernel/src/fsm.rs#L42-L77)
- [fsm.rs:79-129](file://crates/qms-kernel/src/fsm.rs#L79-L129)
- [fsm.rs:213-278](file://crates/qms-kernel/src/fsm.rs#L213-L278)

## 授权门控模型

### 身份与门

| 类型 | 说明 |
|---|---|
| `IdentityKind` | HUMAN、AGENT、SYSTEM |
| `Gate` | G0、G1、G2、G3 |
| `Action` | Read、WriteRecord、Sign、CloseRecord、Release、StartRecall、ConfigureRetention、SubmitRegulatoryReport 等十四个动作 |
| `Actor` | 服务端服务器侧演员，包含 id、tenant_id、kind、display_name、roles、max_gate、allowed_source_systems |

### 预授权与受限请求

`Preauthorization` 描述一个有界的确定性授权，包含对象类型、动作、最大数量、过期时间和站点范围。`BoundedRequest` 是一次具体受限请求。`authorize_bounded` 会先调用常规 `authorize` 做身份规则校验，再逐项比对对象类型、动作、数量、站点、过期时间。

### 委托

`Delegation` 代表人类主体授予 agent 的授权引用，不是身份断言。`authorize_delegated` 只在 action 可委托时才考虑委托；它校验 delegate 标识、租户、人类主体、revoked、expires_at、动作范围、对象类型范围和授权人门级。

### 拒绝语义

`Denial` 是拒绝的核心表达，其代码通过 `code()` 暴露给 HTTP 层，`message()` 提供可读提示，`requires_security_audit()` 标记需要安全审计的拒绝场景。

| 拒绝分支 | 触发条件 |
|---|---|
| Unauthenticated | 需要认证但未通过 |
| ActorInactive | 演员未激活 |
| InsufficientGate | 演员 max_gate 小于动作所需门 |
| AgentNotPermitted | Agent 尝试写入记录或发出隔离命令等 |
| AgentHighRiskRejected | Agent 试图 Sign、CloseRecord、Release、StartRecall 等 G3 动作 |
| SystemNotPermitted | 源系统身份尝试不应允许的动作 |
| HumanNotPermitted | 人类身份尝试应由 agent 或系统承担的动作 |
| SourceSystemNotAllowed | 源系统不在 allowed_source_systems 内 |
| PreauthorizationMismatch | 预授权对象类型或动作不匹配 |
| QuantityOutOfBounds | 请求数量超出最大数量 |
| SiteOutOfScope | 站点不在预授权范围内 |
| PreauthorizationExpired | 预授权已过期 |
| DelegationDelegateMismatch | 委托不是授予当前 actor |
| DelegationTenantMismatch | 委托属于另一个租户 |
| DelegationExpired | 委托已过期 |
| DelegationRevoked | 委托已被撤销 |
| DelegationPrincipalNotHuman | 委托主体不是人类 |
| DelegationScopeMismatch | 委托未覆盖动作 |
| DelegationObjectOutOfScope | 委托未覆盖对象类型或未指定对象类型 |

### authorize 校验流程

`authorize(actor, action)` 的主要分支为：

- Read 只需 G0；
- CreateAiDraft 仅允许 Agent 且需要 G1，拒绝 System 和 Human；
- WriteRecord、RecordSourceFact、AcknowledgeCommand 拒绝 Agent，Human 和 System 需要 G2；
- IssueContainmentCommand 拒绝 Agent 和 System，Human 需要 G2；
- ApproveEffectiveness、Sign、CloseRecord、Release、StartRecall、ConfigureRetention、ApproveDisposal、SubmitRegulatoryReport、ManagePartyBinding 拒绝 Agent 和 System，Human 需要 G3。

```mermaid
flowchart TD
    Input["authorize(actor, action)"] --> ReadCheck{"动作是 Read?"}
    ReadCheck -->|是| ReturnG0["返回 G0"]
    ReadCheck -->|否| ActionBranch["按动作分组判定身份"]
    ActionBranch --> Draft["CreateAiDraft: Agent 需要 G1，其他拒绝"]
    ActionBranch --> Record["WriteRecord 等: 拒绝 Agent，Human/System 需要 G2"]
    ActionBranch --> Containment["IssueContainmentCommand: 拒绝 Agent/System，Human 需要 G2"]
    ActionBranch --> HighRisk["G3 高风险动作: 拒绝 Agent/System，Human 需要 G3"]
    Draft --> RequireGate["require(max_gate >= required_gate)"]
    Record --> RequireGate
    Containment --> RequireGate
    HighRisk --> RequireGate
    RequireGate --> OkGate["返回所需门"]
    RequireGate --> Deny["返回对应 Denial"]
```

**图示来源**
- [gate.rs:1-40](file://crates/qms-kernel/src/gate.rs#L1-L40)
- [gate.rs:40-150](file://crates/qms-kernel/src/gate.rs#L40-L150)
- [gate.rs:152-366](file://crates/qms-kernel/src/gate.rs#L152-L366)

**小节来源**
- [gate.rs:1-40](file://crates/qms-kernel/src/gate.rs#L1-L40)
- [gate.rs:40-150](file://crates/qms-kernel/src/gate.rs#L40-L150)
- [gate.rs:152-366](file://crates/qms-kernel/src/gate.rs#L152-L366)
- [gate.rs:368-516](file://crates/qms-kernel/src/gate.rs#L368-L516)

## 电子签名判定

### 签名含义

`SigningMeaning` 定义人类签名所承载的含义：

| 含义 | 用途 |
|---|---|
| Review | 审查 |
| Approval | 批准 |
| Close | 关闭 |
| Release | 放行 |
| Effectiveness | 有效性 |

### 签名模型

`Signature` 由四个部分组成：

| 字段 | 说明 |
|---|---|
| `signer_actor_id` | 签名人的演员标识 |
| `signer_kind` | 签名人性质 |
| `signing_meaning` | 签名含义 |
| `object_version` | 被签名对象的版本 |
| `record_digest` | 被签名记录摘要 |

常量 `SIGNER_KIND_HUMAN` 用于断言签名必须由人类产生。`Signature::human` 是唯一构造入口，它会硬编码 `signer_kind` 为人类。这样任何调用方都无法伪造 agent 或系统的人类签名。

### 判定条件

签名判定依赖三点：

1. 签名人必须是人类；
2. 签名含义必须与业务动作一致；
3. object_version 与 record_digest 能唯一绑定一份具体记录快照。

状态机中的 CloseRecord 转移要求 signature_present 为 true，因此关闭路径需要有效的人类签名参与判定。

```mermaid
classDiagram
    class SigningMeaning {
        +as_str() string
        +parse(value) Option
    }

    class Signature {
        +uuid signer_actor_id
        +string signer_kind
        +SigningMeaning signing_meaning
        +i64 object_version
        +string record_digest
        +human(actor_id, meaning, version, digest) Signature
    }

    Signature --> SigningMeaning : "携带"
```

**图示来源**
- [signature.rs:1-68](file://crates/qms-kernel/src/signature.rs#L1-L68)

**小节来源**
- [signature.rs:1-68](file://crates/qms-kernel/src/signature.rs#L1-L68)

## 关闭条件评估

### 输入与输出

`ClosureInput` 是关闭评估的输入：

| 字段 | 含义 |
|---|---|
| `tests` | 必填测试及其状态 |
| `evidence` | 证据及其采集时间和最大年龄 |
| `containment` | 隔离措施摘要 |
| `capa` | 可选的 CAPA 摘要 |
| `effectiveness_reviewed` | 有效性评审是否记录 |
| `source_sync` | 所依赖源系统的同步健康 |
| `as_of` | 评估基准时间 |

`assess_closure` 返回 `ClosureAssessment`，其中 blockers 为空表示可以关闭。

### 阻断类型

`ClosureBlocker` 列举了全部阻断原因：

| 阻断码 | 含义 |
|---|---|
| MISSING_TEST | 必填测试缺失 |
| ABNORMAL_TEST | 必填测试异常 |
| UNREVIEWED_TEST | 必填测试未审核 |
| EXPIRED_TEST | 必填测试过期 |
| STALE_EVIDENCE | 必需证据超过最大年龄 |
| CONTAINMENT_PENDING | 隔离仍处于待定 |
| CONTAINMENT_ACKNOWLEDGED_UNVERIFIED | 隔离已确认但实际状态未验证 |
| CONTAINMENT_FAILED | 隔离失败 |
| CAPA_MISSING | 未关联 CAPA |
| CAPA_NOT_EFFECTIVE | CAPA 无效 |
| EFFECTIVENESS_REVIEW_MISSING | 未记录有效性评审 |
| SOURCE_SYNC_UNRECONCILED | 某源系统同步运行未对账 |
| SOURCE_NEVER_SYNCED | 某源系统从未交付记录 |
| SOURCE_EVIDENCE_STALE | 最新源证据超过最大年龄 |
| SOURCE_CONTRACT_NOT_READY | 高風險数据集未达到约定数据合同 |

### 阻断聚合规则

评估按顺序扫描：

1. 测试列表中的 Missing、Abnormal、Unreviewed、Expired 各自加入对应阻断；
2. required 证据若 age 超过 max_age_seconds 则加入 StaleEvidence；
3. 隔离措施按状态分别加入 Pending、AcknowledgedUnverified 或 Failed；
4. 缺少 CAPA 加入 CapaMissing，CAPA 不是 Effective 加入 CapaNotEffective；
5. effectiveness_reviewed 为假时加入 EffectivenessReviewMissing；
6. 源系统同步健康中：
   - unreconciled_runs 每行加入 SourceSyncUnreconciled；
   - FreshnessStatus::Never 加入 SourceNeverSynced；
   - FreshnessStatus::Stale 加入 SourceEvidenceStale；
   - contract_gaps 非空且风险为高时加入 SourceContractNotReady。

一个重要的行为是 `remaining_independent_holds(holds, released_action_id)`：释放某个隔离措施不会自动解除其他相互独立的持有。关闭阻断是按剩余状态聚合的，因此只有每个相关隔离措施真正验证完成后，相关阻断才会消失。

```mermaid
flowchart TD
    Input["ClosureInput"] --> Tests["遍历必填测试"]
    Tests --> Evidence["遍历必需证据"]
    Evidence --> Containment["遍历隔离措施"]
    Containment --> Capa["检查 CAPA"]
    Capa --> Effectiveness["检查有效性评审"]
    Effectiveness --> Source["遍历源系统同步健康"]
    Source --> Output["生成 ClosureAssessment"]
    Tests --> TestBlocker["生成缺失、异常、未审、过期测试阻断"]
    Evidence --> EvidenceBlocker["生成过期证据阻断"]
    Containment --> ContainmentBlocker["生成隔离阻断"]
    Capa --> CapaBlocker["生成 CAPA 阻断"]
    Effectiveness --> ReviewBlocker["生成评审缺失阻断"]
    Source --> SyncBlocker["生成同步阻断、陈旧证据阻断、合同未就绪阻断"]
```

**图示来源**
- [closure.rs:1-160](file://crates/qms-kernel/src/closure.rs#L1-L160)
- [closure.rs:162-362](file://crates/qms-kernel/src/closure.rs#L162-L362)

**小节来源**
- [closure.rs:1-160](file://crates/qms-kernel/src/closure.rs#L1-L160)
- [closure.rs:162-362](file://crates/qms-kernel/src/closure.rs#L162-L362)

## 法定召回时钟

### 召回级别

`RecallLevel` 有三个层级：

| 级别 | 起始小时 | 完成天数 | 进度报告间隔天 | 可能免除进度报告 |
|---|---|---|---|---|
| Level1 | 24 | 10 | 1 | 否 |
| Level2 | 36 | 20 | 5 | 是 |
| Level3 | 48 | 30 | 10 | 是 |

常量 `SummaryReportDays` 表示完成召回后提交总结报告的天数为 5。`may_exempt_progress_reports` 对 Level1 返回假，表示强制性召回不得免除进度报告。

### 里程碑集合

`StatutoryMilestones` 记录已收集的法定事实：

| 字段 | 含义 |
|---|---|
| `risk_known_at` | 风险已知时间 |
| `started_at` | 开始执行启动步骤的时间 |
| `plan_reported_at` | 报告召回计划的时间 |
| `completed_at` | 完成召回的时间 |
| `summary_reported_at` | 提交总结报告的时间 |
| `last_progress_report_at` | 最近一次进度报告时间 |
| `progress_report_exempt` | 是否豁免进度报告 |
| `extension_regulator_ref` | 延期监管参考编号 |
| `extension_until` | 延期截止时间 |
| `sold_to_consumers` | 是否销售给消费者 |
| `notification_sufficient` | 通知是否足够 |
| `notification_failed_at` | 通知失败时间 |

### 判定输出

`assess(level, milestones, now)` 产出 `ClockAssessment`，其中包含：

- `findings`：每条 `ClockFinding` 有 code、message、deadline 和 overdue；
- `public_notice_required`：是否仍需要公开通知。

### 发现项规则

1. **起始窗口**
   - 若 started_at 晚于 risk_known_at 加上起始小时，则生成 START_OVERDUE；
   - 若尚未开始且 now 已超过 deadline，也生成 START_OVERDUE；
   - 若尚未开始且仍在 deadline 内，生成 START_PENDING。

2. **完成窗口**
   - 以 plan_reported_at 加上 completion_days 计算 base deadline；
   - 若 extension_until 存在但没有有效的 extension_regulator_ref，则生成 EXTENSION_NOT_APPROVED；
   - 有效延期指 extension_regulator_ref 非空白且 extension_until 晚于 base deadline；
   - 若 completed_at 晚于 effective deadline，生成 COMPLETION_OVERDUE；
   - 若尚未完成且 now 超过 effective deadline，生成 COMPLETION_OVERDUE；
   - 若仍在有效期内，生成 COMPLETION_PENDING。

3. **总结报告**
   - 以 completed_at 加上 SUMMARY_REPORT_DAYS 计算 deadline；
   - summary_reported_at 晚于 deadline 或仍未提交但已超期时，生成 SUMMARY_REPORT_OVERDUE；
   - 仍在有效期内则生成 SUMMARY_REPORT_PENDING。

4. **进度报告**
   - 若已完成且可豁免进度报告，则不强制生成进度报告相关发现；
   - 若 Level1 却声称豁免，则生成 PROGRESS_EXEMPTION_NOT_ALLOWED；
   - 未豁免时：
     - 无上次进度报告则生成 PROGRESS_REPORT_MISSING；
     - last_progress_report_at 加上 progress_report_days 已到则生成 PROGRESS_REPORT_OVERDUE。

5. **通知失败与公开通知**
   - notification_failed_at 非空时生成 NOTIFICATION_FAILED；
   - public_notice_required 默认为真，仅当 sold_to_consumers 为假、notification_sufficient 为真、notification_failed_at 为空时才可通过 may_claim_no_public_notice；
   - 需要公开通知时生成 PUBLIC_NOTICE_REQUIRED。

```mermaid
flowchart TD
    Start(["assess(level, milestones, now)"]) --> RiskKnown{"有 risk_known_at?"}
    RiskKnown -->|是| StartWindow["比较 started_at 与起始 deadline"]
    StartWindow --> StartResult["生成 START_OVERDUE 或 START_PENDING"]
    StartResult --> PlanReported{"有 plan_reported_at?"}
    PlanReported -->|是| CompletionWindow["计算 completion deadline"]
    CompletionWindow --> ExtensionCheck{"extension_until 存在且监管已批准?"}
    ExtensionCheck -->|否| ExtensionRejected["生成 EXTENSION_NOT_APPROVED"]
    ExtensionCheck -->|是| CompletedCheck["比较 completed_at 与 effective deadline"]
    CompletedCheck --> CompleResult["生成 COMPLETION_OVERDUE 或 COMPLETION_PENDING"]
    CompleResult --> SummaryReport{"有 completed_at?"}
    SummaryReport -->|是| SummaryWindow["计算总结报告 deadline"]
    SummaryWindow --> SummaryResult["生成 SUMMARY_REPORT_OVERDUE 或 PENDING"]
    SummaryReport -->|否| ProgressExempt{"progress_report_exempt?"}
    ProgressExempt -->|是| LevelAllowed{"Level2 或 Level3?"}
    LevelAllowed -->|否| ExemptionNotAllowed["生成 PROGRESS_EXEMPTION_NOT_ALLOWED"]
    LevelAllowed -->|是| NotificationFailed
    ProgressExempt -->|否| ProgressWindow["检查 last_progress_report_at"]
    ProgressWindow --> ProgressResult["生成 PROGRESS_REPORT_MISSING 或 OVERDUE"]
    ProgressResult --> NotificationFailed{"notification_failed_at?"}
    NotificationFailed -->|是| NotificationFail["生成 NOTIFICATION_FAILED"]
    NotificationFailed -->|否| PublicNotice["计算 public_notice_required"]
    PublicNotice --> NoticeRequired["如需公开通知则生成 PUBLIC_NOTICE_REQUIRED"]
    NoticeRequired --> Result(["返回 ClockAssessment"])
```

**图示来源**
- [recall_clocks.rs:1-120](file://crates/qms-kernel/src/recall_clocks.rs#L1-L120)
- [recall_clocks.rs:120-297](file://crates/qms-kernel/src/recall_clocks.rs#L120-L297)

**小节来源**
- [recall_clocks.rs:1-120](file://crates/qms-kernel/src/recall_clocks.rs#L1-L120)
- [recall_clocks.rs:120-297](file://crates/qms-kernel/src/recall_clocks.rs#L120-L297)

## 公共函数契约一览

### 审计链

| 名称 | 输入 | 输出 | 失败分支 |
|---|---|---|---|
| `genesis_hash(tenant_id)` | 租户标识 | 十六进制起点哈希 | 无 |
| `truncate_to_micros(value)` | 带时区时间 | 微秒精度时间 | unwrap_or 返回原值 |
| `AuditRecord::new(...)` | 全字段加 prev_hash | Result<AuditRecord, CanonicalError> | 规范序列化失败或哈希计算失败 |
| `AuditRecord::canonical_form()` | 记录实例 | Result<String, CanonicalError> | JSON 规范序列化失败 |
| `AuditRecord::recompute_hash()` | 记录实例 | Result<String, CanonicalError> | 依赖 canonical_form |
| `verify_chain(tenant_id, records)` | 租户标识和排序后的记录切片 | ChainVerification | broken_at_seq 指向首个失败记录 |

### 状态机

| 名称 | 输入 | 输出 | 失败分支 |
|---|---|---|---|
| `EventState::as_str()` | 状态 | 大写静态字符串 | 无 |
| `EventState::parse(value)` | 字符串 | Option<EventState> | 解析失败返回空 |
| `Guard` | 无 | 守卫枚举 | 无 |
| `check_transition(actor, from, to, context)` | 演员、起止状态、上下文 | Result<(), FsmError> | IllegalTransition、GuardFailed、Gate |
| `FsmError::message()` | 错误 | 字符串 | 无 |

### 授权门控

| 名称 | 输入 | 输出 | 失败分支 |
|---|---|---|---|
| `IdentityKind::as_str()` | 身份 | 静态字符串 | 无 |
| `Gate::as_str()` / `Gate::parse()` | 门枚举或字符串 | 字符串或 Option | parse 失败返回空 |
| `Action::as_str()` | 动作 | 静态字符串 | 无 |
| `required_gate(action)` | 动作 | Gate | 无 |
| `authorize(actor, action)` | 演员与动作 | Result<Gate, Denial> | 各种 Denial |
| `delegable(action)` | 动作 | bool | 无 |
| `authorize_delegated(...)` | 演员、动作、对象类型、委托、时间 | Result<Gate, Denial> | 委托各项校验失败 |
| `authorize_bounded(...)` | 演员、预授权、受限请求 | Result<Gate, Denial> | 不匹配、数量越界、站点越界、已过期 |
| `assert_source_system_allowed(actor, source_system)` | 演员和源系统 | Result<(), Denial> | SourceSystemNotAllowed |

### 电子签名

| 名称 | 输入 | 输出 | 失败分支 |
|---|---|---|---|
| `SigningMeaning::as_str()` / `parse()` | 签名含义 | 字符串或 Option | 解析失败返回空 |
| `Signature::human(...)` | 签名人、含义、版本、记录摘要 | Signature | 无 |

### 关闭条件

| 名称 | 输入 | 输出 | 失败分支 |
|---|---|---|---|
| `InspectionStatus::as_str()` / `parse()` | 检验状态 | 字符串或 Option | 解析失败返回空 |
| `remaining_independent_holds(holds, released_action_id)` | 隔离措施和已释放标识 | 隔离措施切片 | 无 |
| `ClosureBlocker::code()` | 阻断器 | 静态码 | 无 |
| `ClosureBlocker::message()` | 阻断器 | 字符串 | 无 |
| `assess_closure(input)` | 关闭输入 | ClosureAssessment | 无返回值，blockers 为空才允许关闭 |

### 法定召回时钟

| 名称 | 输入 | 输出 | 失败分支 |
|---|---|---|---|
| `RecallLevel::as_str()` / `parse()` | 召回级别或字符串 | 字符串或 Option | parse 失败返回空 |
| `RecallLevel::start_hours()` | 级别 | i64 小时 | 无 |
| `RecallLevel::completion_days()` | 级别 | i64 天数 | 无 |
| `RecallLevel::progress_report_days()` | 级别 | i64 天数 | 无 |
| `RecallLevel::may_exempt_progress_reports()` | 级别 | bool | 无 |
| `may_claim_no_public_notice(milestones)` | 里程碑 | bool | 无 |
| `assess(level, milestones, now)` | 级别、里程碑、当前时间 | ClockAssessment | 无，只产出发现项 |
| `ClockAssessment::codes()` | 评估结果 | 字符串引用列表 | 无 |
| `ClockAssessment::has(code)` | 评估结果和码 | bool | 无 |
| `ClockAssessment::is_overdue()` | 评估结果 | bool | 无 |

## 调用路径与迁移结构关系

### 端到端调用链

一次质量事件状态变更的典型调用路径是：

1. **事件路由**接收用户或系统请求；
2. **fsm.check_transition** 查找 Rule，确定目标状态所需的 Action 和 Guard；
3. **gate.authorize** 校验 Actor 的身份、门级、Agent 与 System 的限制；
4. 通过授权后进入 **workflow.transition_action**；
5. 涉及签名动作时，由 **signature.signing_meaning** 声明人类签名的业务含义；
6. 关闭动作调用 **closure.check** 或关闭评估，读取 ClosureBlocker 清单；
7. 写成功后执行 **audit.append**，以 tenant_id、prev_hash、canonical_form 和 recompute_hash 形成审计链；
8. 若存在召回，再由 **recall_clocks.assess** 以 StatutoryMilestones 与当前时间产出法定发现项。

```mermaid
sequenceDiagram
    participant Route as "events 路由"
    participant Fsm as "fsm.check_transition"
    participant Gate as "gate.authorize"
    participant Workflow as "workflow.transition_action"
    participant Signature as "signature.signing_meaning"
    participant Closure as "closure.check"
    participant Audit as "audit.append"
    participant Recall as "recall_clocks.assess"

    Route->>Fsm: "actor, from, to, context"
    Fsm->>Gate: "校验动作与演员"
    Gate-->>Fsm: "授权通过或拒绝"
    Fsm->>Workflow: "执行业务过渡"
    alt 需要人类签名
        Workflow->>Signature: "解析 Closing 等含义"
    end
    Workflow->>Closure: "关闭条件评估"
    Closure-->>Workflow: "阻断清单或允许关闭"
    Workflow->>Audit: "追加审计记录"
    Audit-->>Workflow: "chain 起点与 record_hash"
    Workflow->>Recall: "召回里程碑已更新则评估"
    Recall-->>Route: "法定发现项"
```

**图示来源**
- [fsm.rs:213-278](file://crates/qms-kernel/src/fsm.rs#L213-L278)
- [gate.rs:300-366](file://crates/qms-kernel/src/gate.rs#L300-L366)
- [signature.rs:40-68](file://crates/qms-kernel/src/signature.rs#L40-L68)
- [closure.rs:1-160](file://crates/qms-kernel/src/closure.rs#L1-L160)
- [audit.rs:56-91](file://crates/qms-kernel/src/audit.rs#L56-L91)
- [recall_clocks.rs:120-297](file://crates/qms-kernel/src/recall_clocks.rs#L120-L297)

### 迁移结构关系

| 实体 | 迁移 | 对应内核类型 |
|---|---|---|
| audit_records | platform_core.sql | AuditRecord |
| quality_events | platform_core.sql | EventState |
| event_revisions | platform_core.sql | fsm 状态变更的审计旁路 |
| actors | platform_core.sql | Actor、IdentityKind、Gate |
| containment_actions | platform_core.sql | ClosureBlocker::Containment* |
| capas | platform_core.sql | ClosureBlocker::Capa* |
| recalls | platform_core.sql | StatutoryMilestones、RecallLevel、ClockAssessment |
| recalls 新增列 | recall_statutory.sql | StatutoryMilestones 字段集 |
| acceptance_rounds / defects / sign-offs / closures / baselines | acceptance_gates.sql | 质量保证验收门禁 |

`platform_core.sql` 中的 audit_records 表提供 tenant_id、seq、occurred_at、actor_kind、actor_id、action、category、object_type、object_id、request_id、correlation_id、payload 等列，与 `AuditRecord` 的持久化结构一一对应。

`recall_statutory.sql` 向 recalls 表追加 risk_known_at、plan_reported_at、completed_at、summary_reported_at、last_progress_report_at、progress_report_exempt、extension_regulator_ref、extension_until、sold_to_consumers、notification_sufficient、notification_failed_at 等 timestamptz 与 boolean 列，这正是 `StatutoryMilestones` 的数据底座。

`acceptance_gates.sql` 创建的五个验收门禁表和 Row Level Security 策略用于平台上线前的数据入库、质量执行、业务关闭、安全持续性和上线签署确认，与 fsm 的 business closure 门禁相呼应。

```mermaid
erDiagram
    AUDIT_RECORDS {
        uuid id PK
        uuid tenant_id
        bigint seq
        timestamptz occurred_at
        text actor_kind
        uuid actor_id
        text action
        text category
        text object_type
        uuid object_id
        uuid request_id
        uuid correlation_id
        jsonb payload
    }

    QUALITY_EVENTS {
        uuid id PK
        uuid tenant_id
        text event_no
        text status
        int version
        uuid created_by_actor_id
    }

    RECALLS {
        uuid id PK
        uuid tenant_id
        text recall_level
        text scope
        timestamptz risk_known_at
        timestamptz started_at
        timestamptz plan_reported_at
        timestamptz completed_at
        timestamptz summary_reported_at
        timestamptz last_progress_report_at
        boolean progress_report_exempt
        text extension_regulator_ref
        timestamptz extension_until
        boolean sold_to_consumers
        boolean notification_sufficient
        timestamptz notification_failed_at
    }

    ACCEPTANCE_ROUNDS {
        uuid id PK
        uuid tenant_id
        text gate
        bigint round_no
        text version_text
        text environment
        jsonb verdict
    }

    QUALITY_EVENTS ||--o{ AUDIT_RECORDS : "审计记录"
    RECALLS ||--o{ AUDIT_RECORDS : "审计记录"
    ACCEPTANCE_ROUNDS ||..|| QUALITY_EVENTS : "验收门禁"
```

**图示来源**
- [platform_core.sql:300-566](file://migrations/20261205000001_platform_core.sql#L300-L566)
- [recall_statutory.sql:1-12](file://migrations/20261205000006_recall_statutory.sql#L1-L12)
- [acceptance_gates.sql:1-127](file://migrations/20261205000011_acceptance_gates.sql#L1-L127)

**小节来源**
- [platform_core.sql:300-566](file://migrations/20261205000001_platform_core.sql#L300-L566)
- [recall_statutory.sql:1-12](file://migrations/20261205000006_recall_statutory.sql#L1-L12)
- [acceptance_gates.sql:1-127](file://migrations/20261205000011_acceptance_gates.sql#L1-L127)

## 性能与可扩展性

- 审计链每次写入都要做一次 JSON 规范和一次 SM3 计算。record_hash 由应用侧缓存到记录对象中，避免重复计算；`verify_chain` 是线性扫描，适合离线验证或增量比对。
- `canonical_form` 的字段顺序是编译期确定的，只要新审计字段不参与哈希，即可避免破坏现有链。
- 状态机转移是数组扫描加少量判断，成本很低；复杂转移可考虑从规则表加载。
- 授权检查集中在一处，便于统一扩展新的动作、门级、agent 策略与拒绝码。
- 关闭评估会迭代测试、证据、隔离措施和源系统健康，应避免传入超大集合；批量评估可分片处理。
- 召回时钟是无副作用的纯函数，适合后台任务周期性调用并以 ClockAssessment 的结果刷新 UI 和告警。
- 所有审计表、修订表、回收数量快照都遵循 append-only 语义，有利于链式审计与回溯。

[本节不提供源代码分析]

## 故障排查

| 现象 | 可能原因 | 排查方向 |
|---|---|---|
| 链验证失败且 broken_at_seq 非空 | 缺少记录、插入顺序不正确、删除中间记录 | 检查 seq 是否从 1 开始连续 |
| 链验证报 prev_hash 不匹配 | 已有记录被修改、跨租户误混、起点哈希不一致 | 核对 genesis_hash(tenant_id) 和 record.prev_hash |
| 链验证报 record_hash 不匹配 | payload 或 occurrence timestamp 发生变化 | 确认 occur_time 使用 truncate_to_micros，payload 序列化稳定 |
| 状态变更失败并显示 Gate 错误 | Actor 权限不足、Agent 尝试高风险动作、System 未被允许 | 查看 Denial.code 和 message，核对 max_gate 和 kind |
| 状态变更为 IllegalTransition | from 或 to 不在 RULES | 检查业务逻辑是否需要新增 Rule |
| GuardFailed 提示 closure is blocked by | 关闭仍存在阻断器 | 检查 closure_blockers 中代码 |
| GuardFailed 提示 closure requires a human signature | 关闭时缺少人类签名 | 确认有效性评审已完成且已存在 Signature |
| 召回报告反复出现 START_OVERDUE | risk_known_at 设置后未在 start_hours 内完成 start | 检查 started_at 和 time.now |
| 召回报告反复出现 COMPLETION_OVERDUE | completion_days 已过或延期未获批 | 检查 extension_regulator_ref、extension_until、completed_at |
| 召回报告出现 PROGRESS_EXEMPTION_NOT_ALLOWED | Level1 声称豁免进度报告 | 取消豁免或升级到允许豁免的自愿级别 |
| 召回始终显示 PUBLIC_NOTICE_REQUIRED | 未记录 sold_to_consumers=false 与 notification_sufficient=true | 检查 may_claim_no_public_notice 的三个条件 |

**小节来源**
- [audit.rs:142-181](file://crates/qms-kernel/src/audit.rs#L142-L181)
- [fsm.rs:213-278](file://crates/qms-kernel/src/fsm.rs#L213-L278)
- [gate.rs:300-366](file://crates/qms-kernel/src/gate.rs#L300-L366)
- [closure.rs:162-362](file://crates/qms-kernel/src/closure.rs#L162-L362)
- [recall_clocks.rs:120-297](file://crates/qms-kernel/src/recall_clocks.rs#L120-L297)

## 结论

审计链、状态机、门控、签名、关闭和召回时钟构成了一条清晰的可信执行链：

- 审计链用 SM3 固定字段与固定顺序保证“平台记录事实”的一致性，但不宣称数据来源真实性和抗特权重写；
- 状态机用显式 RULES 表把业务流转变成可审计、可测试的规则；
- 门控确保 Agent 无法进入 G3 高风险路径，System 与 Human 的动作边界清晰；
- 签名将人类责任与 Close、Release、Approval 等业务含义绑定；
- 关闭评估把测试、证据、隔离、CAPA、有效性评审和源系统健康综合为一份阻断清单；
- 召回时钟只做事实到法定发现的纯函数计算，不替监管决定是否可以跳过任何法定步骤。

维护这套机制的原则是：不要随意改变审计记录参与 hash 的字段顺序，不要在 gateway 之外绕过 authorize，不要跳过 closing 的 blocklist，不要在没有外部锚定时把审计链当作唯一真相源。