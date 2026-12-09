# 验收门禁模块（acceptance）与资质审核（qualification）

<cite>
**本文引用的文件 **
- [crates/qms-kernel/src/acceptance.rs](file://crates/qms-kernel/src/acceptance.rs)
- [crates/qms-kernel/src/qualification.rs](file://crates/qms-kernel/src/qualification.rs)
- [crates/qms-kernel/src/gate.rs](file://crates/qms-kernel/src/gate.rs)
- [crates/qms-api/src/routes/acceptance.rs](file://crates/qms-api/src/routes/acceptance.rs)
- [migrations/20261205000011_acceptance_gates.sql](file://migrations/20261205000011_acceptance_gates.sql)
- [crates/qms-kernel/tests/acceptance.rs](file://crates/qms-kernel/tests/acceptance.rs)
- [crates/qms-api/tests/qualification_block.rs](file://crates/qms-api/tests/qualification_block.rs)
</cite>

## 目录

1. [总体目标：为什么两个模块要一起控制质量事件关闭](#总体目标为什么两个模块要一起控制质量事件关闭)
2. [项目结构定位](#项目结构定位)
3. [验收门禁核心数据模型](#验收门禁核心数据模型)
4. [GateId、SignOffItem 与缺陷豁免](#gateidsignoffitem-与缺陷豁免)
5. [GateRecord 到 GateVerdict 的判定流水线](#gatercord-to-gateverdict-的判定流水线)
6. [API 路由中的 GateBlocker 与 verdict_json](#api-路由中的-gateblocker-与-verdict_json)
7. [验收 Round / Gates 在质量事件前置条件中的调用点](#验收-round--gates-在质量事件前置条件中的调用点)
8. [禁止反向依赖与避免环的设计约束](#禁止反向依赖与避免环的设计约束)
9. [资质审核的阻塞规则](#资质审核的阻塞规则)
10. [Finding、Qualification 与 may_resolve 为何禁止本人解锁](#findingqualification-与-may_resolve-为何禁止本人解锁)
11. [evaluate(findings) 的过滤逻辑](#evaluatefindings-的过滤逻辑)
12. [性能与可审计性特征](#性能与可审计性特征)
13. [故障排查与错误码对照](#故障排查与错误码对照)
14. [结论](#结论)

## 总体目标：为什么两个模块要一起控制质量事件关闭

质量控制需要在“系统能否记录真实结果”和“谁有资格做高风险决策”之间同时设置门槛。`qms-kernel/src/acceptance.rs` 回答第一个问题：一次验证必须留下版本、环境、样品、责任人、预期结果、实际结果、缺陷以及 go-live 签批，且任何失败都不能被外部数据悄悄标记为通过。`qms-kernel/src/qualification.rs` 回答第二个问题：当某人的许可证过期、授权被撤销或岗位不匹配时，这个人不是被拉黑整个平台，而是被阻止参与签名、关闭、放行、发起召回和批准有效性。

两者共同构成质量事件的最终准入控制：只有所有五个验收门通过，并且执行关闭或放行的人员当前处于“已清除”状态，质量事件才可能真正关闭并进入生产发布。这一职责被刻意放在内核层，而不是只由 API 路由决定，从而防止 HTTP 处理器随业务变化偏离质量策略。

```mermaid
flowchart TB
    A["质量事件准备关闭"] --> B["计算五个验收门的最新判断"]
    B --> C{"GateState 中每个门均关闭？"}
    C -- "否" --> D["返回 blockers 与拒绝生产发布"]
    C -- "是" --> E["检查签字人当前资质评估"]
    E --> F{"Blocking Finding 存在？"}
    F -- "是" --> G["返回 ACTOR_QUALIFICATION_BLOCKED<br/>并写入 SECURITY_QUALIFICATION_BLOCKED 审计"]
    F -- "否" --> H["允许签名、关闭或放行"]
```

[该图为概念流程图，用于解释业务闭环，不对应单一源代码文件]

## 项目结构定位

`acceptance` 定义五个门、七个 go-live 签批项、缺陷严重等级、证据、缺陷、验证轮次、商业豁免和判定器；`qualification` 定义三类阻塞规则、人物发现与评估函数；`gate.rs` 提供 G0–G3 授权门、Action、Actor 与 Denial。API 路由 `routes/acceptance.rs` 把数据库行、内核数据结构与 JSON 输出连接起来；迁移脚本 `20261205000011_acceptance_gates.sql` 建立 rounds、defects、sign_offs、closures 和 baselines 五张表，并对每张表启用租户隔离。

| 层次 | 主要责任 |
|---|---|
| 迁移脚本 | 用数据库 CHECK 约束维护 gate、severity、sign-off item 取值 |
| 内核 acceptance | 定义数据模型、缺陷豁免、验证轮判定、改进比率声明 |
| 内核 qualification | 定义 BLOCKING_RULES、is_blocking_rule、blocks_approval、may_resolve、evaluate |
| 内核 gate | 定义身份类型、G0–G3、Action、Actor、Denial |
| API acceptance 路由 | 校验请求、持久化 Round 与缺陷、重写判定结果、暴露 blockers 与 verdict |
| e2e 与集成测试 | 确认失败不能变绿、高风险不可商业豁免、去重、重试轮次、审批阻断 |

**本节来源**
- [migrations/20261205000011_acceptance_gates.sql:1-127](file://migrations/20261205000011_acceptance_gates.sql#L1-L127)
- [crates/qms-kernel/src/acceptance.rs:1-425](file://crates/qms-kernel/src/acceptance.rs#L1-L425)
- [crates/qms-kernel/src/qualification.rs:1-82](file://crates/qms-kernel/src/qualification.rs#L1-L82)
- [crates/qms-kernel/src/gate.rs:1-200](file://crates/qms-kernel/src/gate.rs#L1-L200)

## 验收门禁核心数据模型

### 数据模型类图

```mermaid
classDiagram
    class GateId {
        +all() [GateId; 5]
        +as_str(self) &str
        +parse(value) Option~GateId~
        +number(self) u8
        +required_sign_off(self) &[SignOffItem]
    }

    class SignOffItem {
        +all() &[SignOffItem]
        +as_str(self) &str
        +parse(value) Option~SignOffItem~
    }

    class DefectSeverity {
        +as_str(self) &str
        +parse(value) Option~DefectSeverity~
    }

    class Evidence {
        +String item
        +String expected
        +String actual
        +Option~String~ explanation
        +Option~String~ owner
    }

    class Defect {
        +String id
        +DefectSeverity severity
        +String description
        +String owner
        +bool resolved
        +bool waived
    }

    class GateRecord {
        +GateId gate
        +String version
        +String environment
        +String sample
        +String owner
        +i64 round
        +Vec~Evidence~ evidence
        +Vec~Defect~ defects
        +Vec~SignOffItem~ sign_off
    }

    class GateVerdict {
        +GateId gate
        +i64 round
        +bool passed
        +Vec~GateBlocker~ blockers
    }

    class GateBlocker {
        +code(self) &str
    }

    class WaiverError {
    }

    class BaselineMetric {
        +String name
        +Option~f64~ numerator
        +Option~f64~ denominator
        +Option~i64~ observation_days
        +Option~f64~ baseline_rate
    }

    GateRecord --> GateId : "包含"
    GateRecord --> Evidence : "包含"
    GateRecord --> Defect : "包含"
    GateRecord --> SignOffItem : "包含"
    GateVerdict --> GateId : "属于"
    GateVerdict --> GateBlocker : "包含"
    Defect --> DefectSeverity : "使用"
    Defect *.. WaiverError : "可能被拒绝修改"
    BaselineMetric --> DefectSeverity : "无关但共存于同一模块"
```

**图表来源**
- [crates/qms-kernel/src/acceptance.rs:12-190](file://crates/qms-kernel/src/acceptance.rs#L12-L190)
- [crates/qms-kernel/src/acceptance.rs:201-330](file://crates/qms-kernel/src/acceptance.rs#L201-L330)

### 字段与序列化约定

| 结构 | 关键字段 | 序列化约定 |
|---|---|---|
| `GateId` | `DataIngestion`、`QualityExecution`、`BusinessClosure`、`SecurityContinuity`、`GoLiveSignOff` | `SCREAMING_SNAKE_CASE`，即 `DATA_INGESTION`、`QUALITY_EXECUTION`、`BUSINESS_CLOSURE`、`SECURITY_CONTINUITY`、`GO_LIVE_SIGNOFF` |
| `SignOffItem` | `IntendedUse`、`ApplicableRegulations`、`ValidationScope`、`OperatingSop`、`FailureEscalation`、`RetentionPolicy`、`AcceptanceReport` | `SCREAMING_SNAKE_CASE` |
| `DefectSeverity` | `Low`、`Medium`、`High` | `SCREAMING_SNAKE_CASE` |
| `Evidence` | item、expected、actual、explanation、owner | explanation、owner 带 `default`，不存在时序列化为空数组或未提供 |
| `Defect` | id、severity、description、owner、resolved、waived | resolved、waived 带 `default`，未设置时为 `false` |
| `GateRecord` | gate、version、environment、sample、owner、round、evidence、defects、sign_off | evidence、defects、sign_off 带 `default` |
| `GateVerdict` | gate、round、passed、blockers | 全部按名称序列化 |
| `GateBlocker` | 多种变体原因 | `SCREAMING_SNAKE_CASE` |
| `WaiverError` | `HighRiskNotWaivable`、`ReasonRequired`、`ApproverRequired` | `SCREAMING_SNAKE_CASE` |

数据库层的取值与内核枚举保持一致。`acceptance_rounds.gate`、`acceptance_defects.gate` 和 `acceptance_sign_offs.gate` 都限制为五个门名；`acceptance_defects.severity` 限制为 `LOW`、`MEDIUM`、`HIGH`；`acceptance_sign_offs.item` 限制为七个 go-live 项目；每张表都有租户唯一索引和行级安全策略。

**本节来源**
- [crates/qms-kernel/src/acceptance.rs:12-190](file://crates/qms-kernel/src/acceptance.rs#L12-L190)
- [migrations/20261205000011_acceptance_gates.sql:9-98](file://migrations/20261205000011_acceptance_gates.sql#L9-L98)

## GateId、SignOffItem 与缺陷豁免

### GateId 的五个门及其含义

| 门编号 | 枚举成员 | 字符串 | 业务含义 |
|---|---|---|---|
| 1 | `DataIngestion` | `DATA_INGESTION` | 真实数据已经完整、稳定地进入待验收对象 |
| 2 | `QualityExecution` | `QUALITY_EXECUTION` | 按照既定方法执行了质量测量或验证活动 |
| 3 | `BusinessClosure` | `BUSINESS_CLOSURE` | 业务层面确认可以关闭处理阶段 |
| 4 | `SecurityContinuity` | `SECURITY_CONTINUITY` | 安全连续性风险已经评估并受控 |
| 5 | `GoLiveSignOff` | `GO_LIVE_SIGNOFF` | 商业授权代表对用途、法规、验证范围、操作 SOP、故障升级、保留政策和验收报告进行个人签批 |

`GateId::all()` 给出固定顺序的五元组；`number()` 返回客户可读的 1–5；`as_str()` 提供序列化字符串；`parse()` 从字符串恢复枚举，无法识别的值返回 `None`；`required_sign_off()` 只在 `GoLiveSignOff` 上返回全部七个项目，其他门返回空切片。

### SignOffItem 的七个 go-live 签批项

| 枚举成员 | 字符串 | 含义 |
|---|---|---|
| `IntendedUse` | `INTENDED_USE` | 预期用途 |
| `ApplicableRegulations` | `APPLICABLE_REGULATIONS` | 适用法规 |
| `ValidationScope` | `VALIDATION_SCOPE` | 验证范围 |
| `OperatingSop` | `OPERATING_SOP` | 操作标准作业程序 |
| `FailureEscalation` | `FAILURE_ESCALATION` | 故障升级路径 |
| `RetentionPolicy` | `RETENTION_POLICY` | 保留政策 |
| `AcceptanceReport` | `ACCEPTANCE_REPORT` | 验收报告 |

技术证据本身不能替代这些业务与合规承诺，因此即使证据完全达标，只要 go-live 签批缺失，`GoLiveSignOff` 仍会被 `GateBlocker::SignOffMissing` 阻塞。

### Waive defect 的语义与“高风险缺陷不可被商业豁免”

`waive_defect(defect, reason, approver)` 是商业豁免的唯一入口：

1. 若缺陷严重程度为 `High`，立即返回 `HighRiskNotWaivable`。
2. 若清理空白后的原因为空，返回 `ReasonRequired`。
3. 若清理空白后的批准者名字为空，返回 `ApproverRequired`。
4. 否则返回一个副本，仅把 `waived` 置为 `true`。

这个函数只改变“商业接受”状态，不会让高质量风险缺陷自动消失。外层判定器还会根据 `severity == High` 单独加入 `HighRiskDefectOpen`，所以即使有人试图在记录里把高危险缺陷写为已豁免，也仍然会被阻止。

```mermaid
flowchart TD
    A["传入 Defect、reason、approver"] --> B{"severity == High？"}
    B -- "是" --> C["返回 HighRiskNotWaivable"]
    B -- "否" --> D{"reason.trim().is_empty()}"}
    D -- "是" --> E["返回 ReasonRequired"]
    D -- "否" --> F{"approver.trim().is_empty()}"}
    F -- "是" --> G["返回 ApproverRequired"]
    F -- "否" --> H["返回 waived=true 的副本"]
```

**图表来源**
- [crates/qms-kernel/src/acceptance.rs:262-289](file://crates/qms-kernel/src/acceptance.rs#L262-L289)

**本节来源**
- [crates/qms-kernel/src/acceptance.rs:12-75](file://crates/qms-kernel/src/acceptance.rs#L12-L75)
- [crates/qms-kernel/src/acceptance.rs:192-289](file://crates/qms-kernel/src/acceptance.rs#L192-L289)
- [crates/qms-kernel/tests/acceptance.rs:150-200](file://crates/qms-kernel/tests/acceptance.rs#L150-L200)

## GateRecord 到 GateVerdict 的判定流水线

### evaluate_gate 输入输出

`evaluate_gate(record: &GateRecord, last_failed_round: Option<i64>) -> GateVerdict` 是确定性判定核心。它读取已有记录中的所有字段，不信任某个外部布尔值，并把结果直接写成 `GateVerdict::passed`。

| 输入 | 含义 |
|---|---|
| `record.version` | 被测对象版本，空或纯空白会触发 `VersionMissing` |
| `record.environment` | 运行环境，空或纯空白会触发 `EnvironmentMissing` |
| `record.sample` | 样品引用，空或纯空白会触发 `SampleMissing` |
| `record.owner` | 负责人，空或纯空白会触发 `OwnerMissing` |
| `record.evidence` | 每条 measured item 的预期与实际结果 |
| `record.defects` | 本轮及历史上未解决的缺陷集合 |
| `record.sign_off` | 已完成签批项，只对 go-live 门生效 |
| `last_failed_round` | 上一轮失败的最晚轮次号 |

| 返回值 | 含义 |
|---|---|
| `GateVerdict::gate` | 属于哪个门 |
| `GateVerdict::round` | 对应轮次 |
| `GateVerdict::passed` | blockers 是否为空 |
| `GateVerdict::blockers` | 按顺序收集的全部失败原因 |

### 失败分支优先级

```mermaid
flowchart TD
    A["开始评估 GateRecord"] --> B["检查 version"]
    B --> C["检查 environment"]
    C --> D["检查 sample"]
    D --> E["检查 owner"]
    E --> F{"evidence 是否为空？"}
    F -- "是" --> G["添加 NoEvidence"]
    F -- "否" --> H["逐条检查 expected、actual 和差异说明"]
    H --> I["收集 ExpectedMissing、ActualMissing、DifferenceUnexplained"]
    I --> J["扫描 defects"]
    J --> K{"已解决？"}
    K -- "是" --> L["跳过"]
    K -- "否" --> M{"severity == High？"}
    M -- "是" --> N["添加 HighRiskDefectOpen"]
    M -- "否" --> O{"waived == true？"}
    O -- "是" --> P["跳过"]
    O -- "否" --> Q["添加 DefectOpen"]
    N --> R["附加 SignOffMissing"]
    Q --> R
    R --> S{"last_failed_round 存在？"}
    S -- "是" --> T{"当前 round <= failed_round？"}
    T -- "是" --> U["添加 ReVerificationRequired"]
    T -- "否" --> V["进入下一轮"]
    S -- "否" --> V
    V --> W{"blockers 是否为空？"}
    W -- "是" --> X["passed = true"]
    W -- "否" --> Y["passed = false"]
```

**图表来源**
- [crates/qms-kernel/src/acceptance.rs:291-340](file://crates/qms-kernel/src/acceptance.rs#L291-L340)

### can_pass 与 mark_passed 的职责边界

当前验收内核对外暴露的公开判定入口是 `evaluate_gate`。API 路由把失败轮次交给 `last_failed_round`，再由 `evaluate_gate` 决定 `ReVerificationRequired`。对于“某扇门是否可以通过”，上层应由 `verdict.passed` 与 blockers 列表共同表达；对于“把本轮标记为已通过”，由于 `GateVerdict::passed` 由判定器生成，不应被外部绕过，只能由后续更高轮次的判定结果覆盖，这正是 `ReVerificationRequired` 存在的意义。

**本节来源**
- [crates/qms-kernel/src/acceptance.rs:291-340](file://crates/qms-kernel/src/acceptance.rs#L291-L340)
- [crates/qms-kernel/tests/acceptance.rs:110-200](file://crates/qms-kernel/tests/acceptance.rs#L110-L200)

## API 路由中的 GateBlocker 与 verdict_json

`crates/qms-api/src/routes/acceptance.rs` 是内核数据和 API 客户端之间的适配层。路由端负责：

1. 用 `GateId::parse(raw.trim())` 解析客户端传来的门标识，失败时返回 `ACCEPTANCE_GATE_UNKNOWN`。
2. 通过 `load_defects`、`load_sign_offs`、`latest_round` 和 `last_failed_round` 组装 `GateState`。
3. 把数据库缺陷转为内核 `Defect`，注意 `kernel_defect` 只把 `resolved_at` 或 `waived_at` 是否存在映射为 `resolved`、`waived` 标志。
4. 构造 `GateRecord` 并调用 `evaluate_gate`。
5. 把 `GateBlocker` 编码为 `code()`，并为不同变体追加 `item`、`defect_ref`、`failed_round` 等字段。

`verdict_json` 暴露以下字段：`gate`、`gate_number`、`round`、`passed` 和 `blockers`。`list_gates` 在每个门后面还返回 `closed`、`closed_round`、`latest_round`、`open_defects`、`sign_off`、`required_sign_off`，并在全部门关闭时把 `production_release_permitted` 设为 `true`。

`record_round` 的关键设计是：无论客户端传入什么，上报缺陷的 `resolved` 和 `waived` 都会被强制设为 `false`。真正的通过与否必须由服务端重新计算。

**本节来源**
- [crates/qms-api/src/routes/acceptance.rs:45-110](file://crates/qms-api/src/routes/acceptance.rs#L45-L110)
- [crates/qms-api/src/routes/acceptance.rs:201-220](file://crates/qms-api/src/routes/acceptance.rs#L201-L220)
- [crates/qms-api/src/routes/acceptance.rs:410-560](file://crates/qms-api/src/routes/acceptance.rs#L410-L560)
- [crates/qms-api/src/routes/acceptance.rs:570-660](file://crates/qms-api/src/routes/acceptance.rs#L570-L660)

## 验收 Round / Gates 在质量事件前置条件中的调用点

`GET /api/v1/acceptance/gates` 和 `GET /api/v1/acceptance/gates/{gate}` 是“ gates in quality event preconditions ”的查询面。它们不保存新状态，而是加载最新轮次、缺陷、已完成签批、上一次失败轮次，再把完整 `GateRecord` 交给内核 `evaluate_gate`。这样，质量事件前端看到的“gate number、passed、blockers、required_sign_off”永远由最新记录动态生成，而不是静态缓存。

`record_round` 则写入一条新的 `acceptance_rounds`，并把判定结果和 blockers 一并落库。如果提交的是 dry run，事务回滚，只返回预览。这样，测试或前端可以先观察一次调用会如何改变判定，而不会污染历史。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Route as "acceptance 路由"
    participant Tx as "数据库事务"
    participant Kernel as "evaluate_gate"
    participant DB as "acceptance_rounds"

    Client->>Route: POST /api/v1/acceptance/rounds
    Route->>Route: 解析 gate、round、version、environment、sample、owner、evidence、defects
    Route->>Tx: BEGIN tenant 事务
    Route->>Tx: 检查轮次是否重复
    Route->>Tx: ON CONFLICT 回填缺陷，并重置 resolved/waived
    Route->>Tx: 加载缺陷、签批、上次失败轮次
    Route->>Kernel: evaluate_gate(GateRecord, last_failed_round)
    Kernel-->>Route: GateVerdict
    Route->>DB: 插入 rounds 并记录 verdict
    Route->>Tx: COMMIT
    Route-->>Client: CREATED + round_json
```

**图表来源**
- [crates/qms-api/src/routes/acceptance.rs:410-560](file://crates/qms-api/src/routes/acceptance.rs#L410-L560)
- [crates/qms-api/src/routes/acceptance.rs:570-660](file://crates/qms-api/src/routes/acceptance.rs#L570-L660)

**本节来源**
- [crates/qms-api/src/routes/acceptance.rs:570-660](file://crates/qms-api/src/routes/acceptance.rs#L570-L660)

## 禁止反向依赖与避免环的设计约束

`acceptance` 是一个纯数据与算法模块：它只依赖序列化、uuid、chrono 等基础工具，不依赖任何 API 路由类型。相反，`crates/qms-api/src/routes/acceptance.rs` 通过 `use qms_kernel::acceptance::{...}` 导入内核类型。这是一个单向依赖：API → 内核。

API 路由不得反向 `use routes::...` 引用同 crate 的其他路由实现，否则会引入循环 import 风险。判定结果以如下方式向上暴露：

| 方向 | 内容 |
|---|---|
| 内核对外 | `GateId`、`SignOffItem`、`DefectSeverity`、`Evidence`、`Defect`、`GateRecord`、`GateBlocker`、`GateVerdict`、`WaiverError`、`evaluate_gate`、`waive_defect` |
| API 对外 | JSON 中的 code 字符串、item、defect_ref、failed_round |
| 错误传播 | `ApiResult<T>` 包装 `ApiError`，如 `ACCEPTANCE_HIGH_RISK_NOT_WAIVABLE`、`ACCEPTANCE_ROUND_EXISTS`、`ACCEPTANCE_GATE_UNKNOWN` |

这种设计的收益是：内核可以被单元测试、集成测试和未来的其他消费者独立验证；API 只是负责 HTTP 协议、权限检查、事务与审计日志。

**本节来源**
- [crates/qms-kernel/src/acceptance.rs:6-11](file://crates/qms-kernel/src/acceptance.rs#L6-L11)
- [crates/qms-api/src/routes/acceptance.rs:24-38](file://crates/qms-api/src/routes/acceptance.rs#L24-L38)

## 资质审核的阻塞规则

`qualification.rs` 的常量集合只包含三种能阻止某人审批的规则：

| 常量 | 含义 |
|---|---|
| `RULE_LICENSE_EXPIRED` | 该人物的许可证已过期 |
| `RULE_AUTHORITY_REVOKED` | 该人物的授权已被撤销 |
| `RULE_POSITION_MISMATCH` | 所需角色与实际持有角色不一致 |

`is_blocking_rule(rule_id)` 是一个确定性的集合查找，O(1)。它保证只有这三个 rule 会形成人员审批封锁；其他质量规则可能产生告警，但不直接影响签名、关闭、放行、发起召回和批准有效性。

`blocks_approval(Action) -> bool` 先调用 `required_gate(action)`，再与 `Gate::G3` 比较。G0、G1、G2 的动作不会被此函数阻断；只有高危险的人类签名与审批需要 G3，因而才会受到发现阻碍。读、起草和受限记录写入仍然可用，这样人员仍然能够编辑发现本身，而不是被一刀切地排除在外。

```mermaid
flowchart LR
    A["Action"] --> B["required_gate(action)"]
    B --> C{"是否等于 Gate::G3？"}
    C -- "否" --> D["blocks_approval = false"]
    C -- "是" --> E["blocks_approval = true"]
    E --> F["检查 Qualification.evaluate"]
    F --> G{"是否存在未解决的 blocking Finding？"}
    G -- "是" --> H["拒绝审批并写出 SECURITY_QUALIFICATION_BLOCKED"]
    G -- "否" --> I["允许人类审批"]
```

**图表来源**
- [crates/qms-kernel/src/qualification.rs:16-28](file://crates/qms-kernel/src/qualification.rs#L16-L28)
- [crates/qms-api/tests/qualification_block.rs:1-70](file://crates/qms-api/tests/qualification_block.rs#L1-L70)

**本节来源**
- [crates/qms-kernel/src/qualification.rs:1-28](file://crates/qms-kernel/src/qualification.rs#L1-L28)
- [crates/qms-api/tests/qualification_block.rs:140-200](file://crates/qms-api/tests/qualification_block.rs#L140-L200)

## Finding、Qualification 与 may_resolve 为何禁止本人解锁

`Finding` 只有三个字段：`rule_id`、`event_id`、`status`。它表示“这条规则针对某事件记录了一个发现”。`Qualification` 有两个状态：

| 成员 | 含义 |
|---|---|
| `Clear` | 没有阻塞发现 |
| `Blocked(Vec<Finding>)` | 携带尚未解决且属于阻塞规则的发现 |

`resolved(status)` 只认为 `CLOSED` 和 `CANCELLED` 是非活跃状态。这意味着状态名拼写错误不会意外地把发现当作已解决，这是刻意的防御设计。

`may_resolve(subject_actor_id, actor_id)` 返回 `subject_actor_id != Some(actor_id)`。也就是说，如果发现的 subject 就是当前操作者，则不允许解锁。理由很明确：封锁的目的是防止该人员在发现问题期间做高风险决策；如果允许本人关闭自己的封锁，保护就形同虚设。其他人可以解决问题，从而把解锁行为变成一种监督机制。

`evaluation` 返回 `&'static [Finding]` 的空切片或引用，避免了不必要的内存分配，这在频繁检查权限的代码路径上更友好。

**本节来源**
- [crates/qms-kernel/src/qualification.rs:30-82](file://crates/qms-kernel/src/qualification.rs#L30-L82)
- [crates/qms-api/tests/qualification_block.rs:170-200](file://crates/qms-api/tests/qualification_block.rs#L170-L200)

## evaluate(findings) 的过滤逻辑

`evaluate(findings: &[Finding]) -> Qualification` 只做两件事：

1. 遍历发现，保留满足条件的项：
   - `is_blocking_rule(&finding.rule_id)` 为真；
   - `resolved(&finding.status)` 为假。
2. 若过滤结果为空，返回 `Qualification::Clear`；否则返回 `Qualification::Blocked`。

这个函数的关键语义是“窄过滤”：不是所有的发现都会影响审批，也不是所有状态名都能解除锁定。一个非阻塞规则的发现、或者已经被关闭的发现，都不会把某人置于黑名单下。另一个重要细节是，`evaluate` 基于 `event_id` 以外的规则标识和状态判断阻塞集合；API 侧测试表明，另一用户不会被其他人的发现阻断，从而实现按人物的精细化封锁。

```mermaid
flowchart TD
    A["findings 列表"] --> B["取出 rule_id"]
    B --> C{"BLOCKING_RULES.contains(rule_id)？"}
    C -- "否" --> D["丢弃该发现"]
    C -- "是" --> E{"status 是 CLOSED 或 CANCELLED？"}
    E -- "是" --> D
    E -- "否" --> F["加入 blocking 列表"]
    F --> G{"blocking 是否为空？"}
    G -- "是" --> H["返回 Clear"]
    G -- "否" --> I["返回 Blocked(findings)"]
```

**图表来源**
- [crates/qms-kernel/src/qualification.rs:63-82](file://crates/qms-kernel/src/qualification.rs#L63-L82)

**本节来源**
- [crates/qms-kernel/src/qualification.rs:30-82](file://crates/qms-kernel/src/qualification.rs#L30-L82)
- [crates/qms-api/tests/qualification_block.rs:120-200](file://crates/qms-api/tests/qualification_block.rs#L120-L200)

## 性能与可审计性特征

| 关注点 | 实现特征 |
|---|---|
| 时间复杂度 | `evaluate_gate` 对 evidence 和 defects 各做一次线性扫描；`is_blocking_rule` 是定长常量切片查找；`evaluate` 是一次线性过滤 |
| 空间复杂度 | 判定器只创建临时 blocker 向量；`findings()` 返回切片而不克隆数据 |
| 幂等性 | `acceptance_rounds` 在 `(tenant_id, gate, round_no)` 上有唯一索引；重复提交返回冲突 |
| 一致性 | 轮次插入前会重新查询数据库中的缺陷与签批，再用内核重新计算，而不是信任客户端传递的 `passed` |
| 可审计性 | `record_round`、`resolve_defect`、`waive_defect_endpoint`、`sign_off` 都通过 `append_audit` 写入审计事件 |
| 租户隔离 | 五张表均有行级安全策略与 `qms_current_tenant()` 条件 |
| 错误可见性 | `GateBlocker::code()` 暴露稳定的英文代码，便于日志与前端国际化统一映射 |

**本节来源**
- [crates/qms-api/src/routes/acceptance.rs:570-660](file://crates/qms-api/src/routes/acceptance.rs#L570-L660)
- [migrations/20261205000011_acceptance_gates.sql:9-127](file://migrations/20261205000011_acceptance_gates.sql#L9-L127)

## 故障排查与错误码对照

### GateBlocker 与 API 错误码

| GateBlocker 原因 | `code()` | API 错误或直接拒绝 |
|---|---|---|
| `VersionMissing` | `ACCEPTANCE_VERSION_MISSING` | 轮次判定失败 |
| `EnvironmentMissing` | `ACCEPTANCE_ENVIRONMENT_MISSING` | 轮次判定失败 |
| `SampleMissing` | `ACCEPTANCE_SAMPLE_MISSING` | 轮次判定失败 |
| `OwnerMissing` | `ACCEPTANCE_OWNER_MISSING` | 轮次判定失败 |
| `NoEvidence` | `ACCEPTANCE_NO_EVIDENCE` | 轮次判定失败 |
| `ExpectedMissing { item }` | `ACCEPTANCE_EXPECTED_MISSING` | 提示 item |
| `ActualMissing { item }` | `ACCEPTANCE_ACTUAL_MISSING` | 提示 item |
| `DifferenceUnexplained { item }` | `ACCEPTANCE_DIFFERENCE_UNEXPLAINED` | 要求补充 explanation 和 owner |
| `DefectOpen { id }` | `ACCEPTANCE_DEFECT_OPEN` | 缺陷未解决 |
| `HighRiskDefectOpen { id }` | `ACCEPTANCE_HIGH_RISK_DEFECT_OPEN` | 高风险缺陷无法被商业豁免绕过 |
| `SignOffMissing { item }` | `ACCEPTANCE_SIGNOFF_MISSING` | 缺 go-live 签批 |
| `ReVerificationRequired { failed_round }` | `ACCEPTANCE_REVERIFICATION_REQUIRED` | 必须用大于上次失败轮次的新一轮验证 |

| 场景 | API 错误码 |
|---|---|
| 门标识无效 | `ACCEPTANCE_GATE_UNKNOWN` |
| round < 1 | `ACCEPTANCE_ROUND_INVALID` |
| 轮次已存在 | `ACCEPTANCE_ROUND_EXISTS` |
| 缺陷编号为空或重复 | `ACCEPTANCE_DEFECT_REF_INVALID`、`ACCEPTANCE_DEFECT_DUPLICATE` |
| 缺陷不存在 | `ACCEPTANCE_DEFECT_NOT_FOUND` |
| 缺陷已解决后再次 resolve 或 waive | `ACCEPTANCE_DEFECT_ALREADY_RESOLVED` |
| 高风险缺陷被尝试豁免 | `ACCEPTANCE_HIGH_RISK_NOT_WAIVABLE` |
| 豁免原因缺失 | `ACCEPTANCE_WAIVER_REASON_REQUIRED` |
| 豁免批准者缺失 | `ACCEPTANCE_WAIVER_APPROVER_REQUIRED` |
| go-live 之外的门收到 sign-off | `ACCEPTANCE_SIGNOFF_NOT_APPLICABLE` |
| 未知签批项 | `ACCEPTANCE_SIGNOFF_ITEM_UNKNOWN` |
| 签批陈述为空 | `ACCEPTANCE_SIGNOFF_STATEMENT_REQUIRED` |
| 重复签批 | `ACCEPTANCE_SIGNOFF_EXISTS` |
| 发现阻塞了 G3 动作 | `ACTOR_QUALIFICATION_BLOCKED` |

### 常见问题排查流程

1. `list_gates` 中 `production_release_permitted` 为 `false`：逐个检查 `blockers`，优先看是否是 `ReVerificationRequired`，这说明还没有用更高轮次覆盖上次失败。
2. `accepted_round` 报冲突：客户端传入了已存在的 `(tenant_id, gate, round_no)`，不能直接用相同轮次重试；应递增 `round`。
3. `DefectOpen` 仍然存在：检查数据库中 `resolved_at` 是否为空；如果是中等或低风险缺陷，还需确认 `waived_at` 是否已写入且原因、批准者合法。
4. `HighRiskDefectOpen` 仍然存在：这不是数据错误，而是质量策略。高风险缺陷不能通过 `waive_defect` 消除，只能通过解决缺陷本身。
5. Go-live 无法关闭：检查 `required_sign_off` 与 `sign_off` 的差集，注意七项都必须由独立的签批接口录入，不能由技术证据填补。
6. 某人仍然不能签名：检查 `/api/v1/qualification/blocks` 对应的 `rule_id` 是否属于三个阻塞规则之一，以及 `status` 是否已是 `CLOSED` 或 `CANCELLED`；同时确认当前操作人不是发现指向的对象本身。

**本节来源**
- [crates/qms-kernel/src/acceptance.rs:201-259](file://crates/qms-kernel/src/acceptance.rs#L201-L259)
- [crates/qms-api/src/routes/acceptance.rs:45-110](file://crates/qms-api/src/routes/acceptance.rs#L45-L110)
- [crates/qms-api/src/routes/acceptance.rs:670-860](file://crates/qms-api/src/routes/acceptance.rs#L670-L860)
- [crates/qms-api/tests/qualification_block.rs:70-120](file://crates/qms-api/tests/qualification_block.rs#L70-L120)

## 结论

验收门禁模块把“质量验证必须真实、可追溯、可再验证”写进内核，不再只是一个 API 层面的表单校验。`GateId`、`GateRecord`、`Evidence`、`Defect`、`GateBlocker` 和 `GateVerdict` 共同构成五个门的输入与输出契约；`evaluate_gate` 的十二类失败分支确保失败不能被静默掩盖，也确保“一次失败必须用更高轮次重新验证”的业务语义落地。

资质审核模块把“谁可以做高风险决策”作为单独的安全门。`BLOCKING_RULES`、`is_blocking_rule`、`blocks_approval`、`Finding`、`Qualification`、`may_resolve` 和 `evaluate` 保证只有许可证过期、授权撤销、岗位不匹配的三组发现会在 G3 动作上制造封锁，同时禁止本人解锁、忽略非阻塞发现和已关闭发现。

API 路由通过 `Result<GateBlocker>` 的错误码和 `GateVerdict` 的数据结构向调用方暴露结果，而不是让内核直接返回 HTTP 状态。这个单向依赖关系使内核可以独立测试，也使 API 成为协议适配层而非质量策略的主要载体。

**本节来源**
- [crates/qms-kernel/src/acceptance.rs:6-11](file://crates/qms-kernel/src/acceptance.rs#L6-L11)
- [crates/qms-kernel/src/qualification.rs:6-13](file://crates/qms-kernel/src/qualification.rs#L6-L13)
- [crates/qms-api/src/routes/acceptance.rs:6-11](file://crates/qms-api/src/routes/acceptance.rs#L6-L11)