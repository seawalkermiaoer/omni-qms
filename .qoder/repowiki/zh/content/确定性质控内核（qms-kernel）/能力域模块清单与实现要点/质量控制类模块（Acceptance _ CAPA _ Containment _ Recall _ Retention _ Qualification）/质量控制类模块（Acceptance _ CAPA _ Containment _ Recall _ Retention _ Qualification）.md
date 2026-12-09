# 质量控制类模块（Acceptance / CAPA / Containment / Recall / Retention / Qualification）

<cite>
**本文档引用的文件**   
- [acceptance.rs](file://crates/qms-kernel/src/acceptance.rs)
- [capa.rs](file://crates/qms-kernel/src/capa.rs)
- [containment.rs](file://crates/qms-kernel/src/containment.rs)
- [recall.rs](file://crates/qms-kernel/src/recall.rs)
- [recall_clocks.rs](file://crates/qms-kernel/src/recall_clocks.rs)
- [retention.rs](file://crates/qms-kernel/src/retention.rs)
- [qualification.rs](file://crates/qms-kernel/src/qualification.rs)
- [lib.rs](file://crates/qms-kernel/src/lib.rs)
- [outbox.rs](file://crates/qms-kernel/src/outbox.rs)
- [closure.rs](file://crates/qms-kernel/src/closure.rs)
- [gate.rs](file://crates/qms-kernel/src/gate.rs)
- [evidence.rs](file://crates/qms-kernel/src/evidence.rs)
- [acceptance.rs](file://crates/qms-api/src/routes/acceptance.rs)
- [outbox.rs](file://crates/qms-api/src/routes/outbox.rs)
- [quality.rs](file://crates/qms-api/src/routes/quality.rs)
- [acceptance.rs](file://crates/qms-kernel/tests/acceptance.rs)
- [contair_escalation.rs](file://crates/qms-kernel/tests/containment_rules.rs)
- [capa_and_recall.rs](file://crates/qms-kernel/tests/capa_and_recall.rs)
- [recall_clocks.rs](file://crates/qms-kernel/tests/recall_clocks.rs)
- [retention.rs](file://crates/qms-kernel/tests/retention.rs)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心数据结构总览](#核心数据结构总览)
4. [架构概览与跨模块依赖图](#架构概览与跨模块依赖图)
5. [验收门禁模块](#验收门禁模块)
6. [CAPA 有效性评估模块](#capa-有效性评估模块)
7. [容缺围堵措施模块](#容缺围堵措施模块)
8. [召回数量与召回时钟模块](#召回数量与召回时钟模块)
9. [记录保留与销毁规则模块](#记录保留与销毁规则模块)
10. [资质阻断判定模块](#资质阻断判定模块)
11. [API 路由对应关系](#api-路由对应关系)
12. [性能与幂等性考虑](#性能与幂等性考虑)
13. [故障排查指南](#故障排查指南)
14. [结论](#结论)

## 引言

本专题文档聚焦 qms-kernel 中质量控制能力域的七个子模块：验收、纠正预防行动、容缺围堵、召回、召回时钟、记录保留和资质。这些模块共同回答一个监管问题：质量决策不是“按钮一次成功”的操作，而是由可审计的数据、可重复的规则、互斥的数量分类、版本化的法规和可回退的人机协作流程组成的系统。

对于初学者，可以把这些模块理解为一个“质量工作流操作系统”：

- **容缺围堵**负责把可疑物料在系统中标记为不可放行。
- **召回**负责追踪批号在不同状态下的数量流向，确保数量守恒。
- **召回时钟**只计算法定期限是否超期，不代替监管机构做决策。
- **CAPA**把观察期内的证据与结果连接起来，决定纠正措施是否有效。
- **记录保留**决定一条记录何时真正可以删除。
- **验收**把所有技术证据汇总成生产放行前的最后把关。
- **资质**确保具备签名、关闭、发布或批准能力的人在当前岗位和授权下仍具备资格。

对于高级工程师，每个模块都提供纯函数式的状态转换输入输出，明确区分失败原因、错误码和用户消息，避免 HTTP 层直接暴露领域细节。多数核心校验不读写数据库；API 层负责事务、认证、审计日志和 Outbox 出站消息。

## 项目结构

qms-kernel 中的质量控制相关源码主要位于 `crates/qms-kernel/src` 下的独立 Rust 源文件，而 API 适配层位于 `crates/qms-api/src/routes`。测试分布在 kernel 层的 `tests` 目录下，分别验证每个领域的边界条件。

```mermaid
graph TB
    Acceptance["验收模块<br/>GateId、GateRecord、Defect"] --> KernelLib["内核对外公共入口"]
    Capa["CAPA 模块<br/>CapaPlan、EffectivenessInput"] --> KernelLib
    Containment["容缺围堵模块<br/>ContainmentCommand、SourceAck"] --> Closure["关闭门限"]
    Recall["召回数量模型<br/>LotAllocation、Explanation"] --> KernelLib
    RecallClocks["召回时钟模型<br/>RecallLevel、StatutoryMilestones"] --> Recall
    Retention["记录保留模型<br/>RetentionRule、RecordFacts"] --> KernelLib
    Qualification["资质模型<br/>Finding、Qualification"] --> Gate["准入门控 Action"]
    KernelLib --> QualityRoutes["质量路由"]
    QualityRoutes --> ApiOutbox["出站消息端点"]
```

[该图展示概念性分层，不对应单一代码行]

**Section sources**
- [lib.rs](file://crates/qms-kernel/src/lib.rs)

## 核心数据结构总览

| 模块 | 核心数据结构 | 主要职责 | 关键副作用 |
|---|---|---|---|
| 验收 | `GateId`、`SignOffItem`、`Evidence`、`Defect`、`GateRecord` | 描述五个验收门禁及其版本、环境、样本、证据、缺陷和放行签核项 | 无；判定由 `evaluate_gate` 等函数计算 |
| CAPA | `CapaState`、`CapaPlan`、`EffectivenessInput`、`EffectivenessResult` | 描述纠正预防措施的目标、观察窗口、评价人、效果证据及最终状态 | 无 |
| 容缺围堵 | `ContainmentState`、`ReportedStatus`、`ActualState`、`ContainmentCommand`、`SourceAck` | 描述围堵命令的发出、源系统回执和最终是否已实际持有 | 无 |
| 召回 | `QuantityCategory`、`LotAllocation`、`Explanation`、`QuantityBalance`、`LotTransition` | 描述批号在五个互斥类别中的数量和迁移 | 无 |
| 召回时钟 | `RecallLevel`、`StatutoryMilestones`、`ClockAssessment`、`ClockFinding` | 根据法定时间线判断开始、完成、进度报告和公告义务 | 无 |
| 记录保留 | `RetentionRule`、`RecordFacts`、`AppliedRule`、`RetentionDecision`、`RetentionBlocker` | 按版本化规则决定是否必须保留并可销毁 | 无 |
| 资质 | `BLOCKING_RULES`、`Finding`、`Qualification` | 描述导致人员审批被拒绝的发现集合 | 无 |

### 验收门禁数据

验收模块定义五种门禁，分别以大写蛇形字符串形式序列化。每种门禁都有序号，但只有放行签核门禁携带需要负责人逐项批准的七项内容：预期用途、适用法规、验证范围、操作 SOP、失败升级、保留策略和验收报告。

`GateRecord` 是门禁回合的记录载体，包含门禁类型、版本号、环境、样本、责任人、轮次、证据列表、缺陷列表和放行签核项。证据项记录期望结果与实际结果；当两者不一致时，需要解释和负责人。缺陷记录标识、严重度、描述、负责人以及是否已解决或豁免。

**Section sources**
- [acceptance.rs:1-200](file://crates/qms-kernel/src/acceptance.rs#L1-L200)
- [acceptance.rs:200-425](file://crates/qms-kernel/src/acceptance.rs#L200-L425)

### CAPA 数据

CAPA 状态包括打开、进行中、效果评审、有效、无效、重新打开和关闭。只有处于“进行中”或“效果评审”状态的 CAPA 才可进行效果评审。

`CapaPlan` 描述根本原因、根因证据、效果标准、度量指标、观察窗口起止、责任人、独立评审人和到期日。它本身不保存当前状态；状态由调用方维护，CAPA 层只负责约束。

`EffectivenessInput` 要求效果结论、至少一项效果证据、评审人、评审时间和度量结果。`EffectivenessResult` 返回新的 CAPA 状态，并指示是否需要重新打开和升级。

**Section sources**
- [capa.rs:1-200](file://crates/qms-kernel/src/capa.rs#L1-L200)
- [capa.rs:200-269](file://crates/qms-kernel/src/capa.rs#L200-L269)

### 容缺围堵数据

容缺围堵的关键约束是“发送 Outbox 命令不等于物理保留”。因此模块同时保存命令元数据和来源系统的实际回执。命令包含命令标识、目标源系统和截止时间；回执包含命令标识、源系统、命令状态、实际物理状态、证据和接收时间。

回执状态可以是接受、拒绝、失败或已验证；实际物理状态只能是已持有、未持有或未知。只有“命令一致 + 源系统一致 + 实际已持有 + 证据非空”的组合，才能从“已确认”进入“已验证”。

**Section sources**
- [containment.rs:1-200](file://crates/qms-kernel/src/containment.rs#L1-L200)

### 召回数据

召回数量必须满足五类互斥分类之和等于受影响数量：库存持有、待处置回收、已处置、受控在途、未收回。`LotAllocation` 表示一个批号在某一分类中的数量和单位；`Explanation` 表示余额差异的名称化解释。

`check_balance` 首先检查分配是否为空、受影响数量是否非负、所有单位是否与召回单位一致，然后汇总分类总量并比较差异。若存在差异，则需要名称化解释覆盖全部差额，且每项解释都必须填写理由和负责人。

`validate_lot_transition` 保证同一批号在同一数量迁移过程中不改变数量，并且类别迁移必须符合允许转移表。`Disposed` 作为终端类别，不能继续迁移。

**Section sources**
- [recall.rs:1-200](file://crates/qms-kernel/src/recall.rs#L1-L200)
- [recall.rs:200-347](file://crates/qms-kernel/src/recall.rs#L200-L347)

### 召回时钟数据

召回时钟模块不记录事件，只消费里程碑。`StatutoryMilestones` 记录风险已知时间、开始时间、计划报告时间、完成时间、总结报告时间、上次进度报告时间、进度报告豁免标志、监管扩展引用和扩展截止、是否已售给消费者、通知是否充分以及通知失败时间。

`RecallLevel` 定义三类召回的法定窗口：启动小时数、完成天数和进度报告周期。第三级默认有五天总结报告提交期限，由常量 `SUMMARY_REPORT_DAYS` 控制。

`assess` 是纯判定函数，返回 `ClockAssessment`，包含发现列表、是否公开通报以及是否有超期发现。

**Section sources**
- [recall_clocks.rs:1-200](file://crates/qms-kernel/src/recall_clocks.rs#L1-L200)
- [recall_clocks.rs:200-297](file://crates/qms-kernel/src/recall_clocks.rs#L200-L297)

### 记录保留数据

`RetentionRule` 按记录类别、产品、实体、法规引用和版本号声明保留要求，可以基于货架有效期后推若干月，也可以设置最少保存年数。

`RecordFacts` 是从记录自身加载的事实集：记录类别、产品、实体、创建时间、货架寿命结束时间、法律锁定和调查是否开启。调用方不得自行提供记录类别，否则可能绕过规则匹配。

`RetentionDecision` 返回保留截止日期、是否可销毁、阻止销毁的原因列表和应用到的规则列表。每条阻塞原因都有稳定错误码和可读消息。

**Section sources**
- [retention.rs:1-200](file://crates/qms-kernel/src/retention.rs#L1-L200)
- [retention.rs:200-270](file://crates/qms-kernel/src/retention.rs#L200-L270)

### 资质数据

资质模块把规则结果聚合成人的可审批性。`BLOCKING_RULES` 是固定的三条阻断规则：许可证过期、授权撤销、岗位不匹配。只有 G3 级行动才受资质检查。

`Finding` 绑定到具体事件，`Qualification::Blocked` 携带全部未解除的阻断发现。任何人不能解除自己关于自己的发现；其他人可以解除。

**Section sources**
- [qualification.rs:1-82](file://crates/qms-kernel/src/qualification.rs#L1-L82)

## 架构概览与跨模块依赖图

质量控制域遵循“API 负责接入和事务、kernel 负责确定性规则”的分层模式。大多数 kernel 函数没有 I/O，只接收输入值并返回确定性的状态或错误。

```mermaid
graph LR
    Acceptance["验收内核<br/>GateRecord 判定"] --> AcceptanceRoute["接受验收路由"]
    QualityRoute["质量路由"] --> Recall["召回内核<br/>数量与迁移"]
    QualityRoute --> RecallClocks["召回时钟内核<br/>评估"]
    RecallClocks --> Recall
    ContainmentRoute["容缺围堵路由"] --> Containment["容缺围堵内核"]
    Containment --> Closure["关闭门限<br/>剩余独立持有权"]
    Containment --> Outbox["出站命令状态"]
    Retention["保留内核<br/>evaluate"] --> QualityRoute
    Qualification["资质内核<br/>evaluate"] --> Gate["Gate::G3"]
    Gate --> QualityRoute
    Outbox["内核出站模型"] --> OutboxRoute["出站可见性与重放"]
```

[该图为领域组件关系示意，仅标注实际存在的模块边界]

### 关键依赖说明

- **召回时钟被召回复用**：`recall.rs` 的批号迁移与数量平衡负责数量语义；`recall_clocks.rs` 的 `assess` 负责法定时间语义。外部质量事件工作流通过各自入口读取召回时钟评估，而不是在召回内核中嵌入时间规则。
- **容缺围堵接入关闭门限**：围堵状态本身不含“释放所有独立保留”的逻辑；`closure` 模块计算剩余独立持有状态，确保释放单一物理位置不会意外解锁其他隔离区。
- **资质通过准入门控影响质量路由**：资质层只返回阻断事实，业务决策仍由 gate 层确定哪些 Action 属于 G3，再由 API 层执行拒绝。
- **记录保留产出阻断列表而非副作用**：`retention::evaluate` 返回 `blockers`；API 或业务流程据此触发 hold 或 release，并不直接在 kernel 层写入持有链路。
- **验收作为质量事件前置条件**：验收门禁失败会阻碍后续需 G3 权限的放行动作，而不是仅仅返回 UI 提示。

**Diagram sources**
- [recall.rs:1-200](file://crates/qms-kernel/src/recall.rs#L1-L200)
- [recall_clocks.rs:1-200](file://crates/qms-kernel/src/recall_clocks.rs#L1-L200)
- [containment.rs:1-200](file://crates/qms-kernel/src/containment.rs#L1-L200)
- [retention.rs:1-200](file://crates/qms-kernel/src/retention.rs#L1-L200)
- [qualification.rs:1-82](file://crates/qms-kernel/src/qualification.rs#L1-L82)
- [gate.rs](file://crates/qms-kernel/src/gate.rs)
- [closure.rs](file://crates/qms-kernel/src/closure.rs)

## 验收门禁模块

验收门禁关注第五部分之后的最终验收。它的规则比“通过/不通过”复杂得多：即使证据全部正确，只要有一个高风险缺陷未关闭，或者放行签核缺失，门禁也不能关闭。

### 核心判定路径

验收网关的核心思路是“从记录重新计算结果”，而不是信任历史 verdict。这意味着：

1. 版本、环境、样本和责任人必须完整。
2. 证据必须包含期望值和实际值。
3. 期望值与实际值差异必须有解释和负责人。
4. 未解决的缺陷阻断门禁。
5. 高风险缺陷不能通过商业豁免消失。
6. 曾经失败的门禁必须由更晚的验证轮次关闭。
7. 放行签核只能出现在最后一道闸门。

```mermaid
flowchart TD
    Start["记录验收回合"] --> ValidateHead["校验版本、环境、样本、负责人"]
    ValidateHead --> EvidenceValid{"证据完整?"}
    EvidenceValid -->|否| BlockNoEvidence["添加 ACCEPTANCE_NO_EVIDENCE"]
    EvidenceValid -->|是| CompareExpected["逐条对比期望与实际结果"]
    CompareExpected --> DifferenceMissing{"差异无解释?"}
    DifferenceMissing -->|是| BlockDifference["添加差异未解释"]
    DifferenceMissing -->|是| HasDefects{"存在未解决缺陷?"}
    HasDefects -->|是| BlockDefect["添加缺陷未关闭"]
    HasDefects -->|否| HighRiskCheck{"高风险缺陷已豁免?"}
    HighRiskCheck -->|否| BlockHighRisk["禁止商业豁免关闭"]
    HighRiskCheck -->|是| SignOffCheck{"放行签核完整?"}
    SignOffCheck -->|是| Pass["门禁通过"]
    SignOffCheck -->|否| BlockSignOff["缺少放行项"]
```

### 失败分支与错误语义

验收门禁的错误主要集中在阻断器编码上。例如：

| 错误含义 | 典型原因 | 处理建议 |
|---|---|---|
| 版本缺失 | 版本为空或仅含空白 | 补充产品交付版本号 |
| 环境缺失 | 环境文本为空 | 补充租户、站点或批次环境 |
| 样本缺失 | 批次、样本号缺失 | 回填样本标识 |
| 责任人不符 | owner 字段为空 | 指定验收负责人 |
| 缺乏证据 | evidence 为空数组 | 增加至少一条证据记录 |
| 期望值或缺失 | expected 或 actual 为空 | 补全测量值 |
| 差异未解释 | 实际值变化但无 explanation 或 owner | 由拥有者填写解释 |
| 缺陷未关闭 | 未解决 Defect | 先解决缺陷 |
| 高风险缺陷未关闭 | 高风险项被豁免但仍阻断 | 不能依靠商业豁免掩盖 |
| 放行签核缺失 | 放行项未批准 | 人工逐项审批 |
| 需要再验证 | 上一轮失败但未使用更新轮次 | 创建更高 round 的轮次 |

**Section sources**
- [acceptance.rs:1-200](file://crates/qms-kernel/src/acceptance.rs#L1-L200)
- [acceptance.rs:200-425](file://crates/qms-kernel/src/acceptance.rs#L200-L425)
- [acceptance.rs:1-200](file://crates/qms-kernel/tests/acceptance.rs#L1-L200)

## CAPA 有效性评估模块

CAPA 模块的职责是把纠正措施的要求转化为可判断的表单约束和状态转换。它不管理 CAPA 存储，也不直接写事件，只提供以下语义：

| 输入 | 语义 | 失败类型 |
|---|---|---|
| `CapaPlan` | 校验效果标准、度量、根本原因、根因证据、评审人和观察窗口 | `CAPA_PLAN_INVALID` |
| 效果评审输入 | 必须在可评审状态、有证据、评审时间在窗口结束后 | `CAPA_EFFECTIVENESS_INVALID` |
| 关闭请求 | 只有在有效状态下允许关闭 | `CAPA_INVALID_TRANSITION` |

### 有效性评估流程

```mermaid
flowchart TD
    Enter(["应用效果评审"]) --> Reviewable{"CAPA 是否可评审?"}
    Reviewable -->|否| NotReviewable["返回不在可评审状态"]
    Reviewable -->|是| HasEvidence{"是否有效果证据?"}
    HasEvidence -->|否| NoEvidence["返回缺少效果证据"]
    HasEvidence -->|是| WindowEnd{"评审时间是否在观察窗口结束后?"}
    WindowEnd -->|否| EarlyReview["返回提前评审"]
    WindowEnd -->|是| Outcome{"效果结论"}
    Outcome -->|有效| Effective["标记有效<br/>不重新打开<br/>不升级"]
    Outcome -->|无效| Ineffective["标记重新打开<br/>标记重新打开<br/>标记升级"]
```

### 与 CAPA closure 的关联方式

CAPA 的有效性结果应通过质量事件工作流持久化，而不是仅保存在内存里。典型路径是：

1. API 层调用 `validate_plan` 或 `apply_effectiveness`。
2. kernel 返回确定性状态和标志，如 `reopen`、`escalate`。
3. API 层写入 CAPA 事件、证据引用和评审时间。
4. 质量闭锁逻辑根据 CAPA 状态阻止关闭。
5. 有效性评估完成后，关闭门限重新检查 CAPA 是否仍处于有效闭环。

这个设计让“有效性评估”不只是表单校验，而是质量事件的因果节点。无效结果必须重新打开并升级；有效结果允许关闭，但关闭门限仍需综合其他独立事项。

**Section sources**
- [capa.rs:1-200](file://crates/qms-kernel/src/capa.rs#L1-L200)
- [capa.rs:200-269](file://crates/qms-kernel/src/capa.rs#L200-L269)
- [capa_and_recall.rs:1-200](file://crates/qms-kernel/tests/capa_and_recall.rs#L1-L200)

## 容缺围堵措施模块

容缺围堵是“先隔离、后验证”的质量环节。它最重要的工程约束有三条：

1. 调用 Outbox 不等于物理保留。
2. 源系统回执必须匹配命令和源系统。
3. 验证一次后不能降级。

### 状态与升级

容缺围堵的状态迁移是单向推进的：

- 初始状态总是 `Pending`。
- 源系统接受命令但尚未证明物理持有时，进入 `Acknowledged`。
- 源系统接受命令、实际物理状态为持有且有证据时，进入 `Verified`。
- 命令被拒绝、失败，或命令未能使物料实际持有时，进入 `Failed`。
- `Verified` 是终态；重复的有效回执是幂等的，但任何降级尝试都会失败。

超时升级不自动改写已有回执，而是根据截止时间计算应触发的升级结果。如果截止时间已过，升级目标不再是简单等待，而应引导人工介入。

```mermaid
stateDiagram-v2
    [*] --> Pending
    Pending --> Acknowledged : "源系统接受但未验证"
    Pending --> Failed : "拒绝或失败"
    Acknowledged --> Verified : "命令一致、源系统一致、已持有、有证据"
    Acknowledged --> Failed : "实际未持有或回执异常"
    Verified --> [*] : "终态不可降级"
```

### 手动回退与质量事件衔接

由于 `Verified` 不可被普通回执降级，手工回退必须经过显式的人工操作，并进入质量事件工作流。典型流程是：

1. 用户发起回退操作。
2. API 层确认命令、源系统、证据和审计原因。
3. 工作流将其转换为质量事件，而不是静默重置数据库状态。
4. 关闭门限重新计算独立持有状态。
5. 只有所有独立隔离都被释放后，相关对象才能继续流转。

**Section sources**
- [containment.rs:1-200](file://crates/qms-kernel/src/containment.rs#L1-L200)
- [contair_escalation.rs:1-200](file://crates/qms-kernel/tests/containment_rules.rs#L1-L200)

## 召回数量与召回时钟模块

召回涉及两类独立但经常一起查看的问题：

- **数量层面**：每个批号在哪一类，总数是否平衡。
- **法定时间层面**：启动、完成、进度报告和公告是否符合监管期限。

### 召回数量平衡与批号迁移

`check_balance` 的处理顺序非常重要：先拒绝空分配，再拒绝负数受影响量，再统一单位，再汇总分类，最后判断解释是否覆盖差额。这样能保证错误信息按“输入越靠前、越早失败”的顺序返回。

`allowed_transition` 不允许非法跳变，尤其是 `Disposed` 之后不能再迁移。这避免了批号被误报为已处置后又回到在库或销售回流。

```mermaid
flowchart TD
    Input(["提交召回分配"]) --> EmptyCheck{"分配列表为空?"}
    EmptyCheck -->|是| NoAllocations["返回缺少分配"]
    EmptyCheck -->|否| AffectedCheck{"受影响数量非负?"}
    AffectedCheck -->|否| NegativeAffected["返回负受影响数量"]
    AffectedCheck --> UnitCheck{"所有单位匹配?"}
    UnitCheck -->|否| UnitMismatch["返回单位不匹配"]
    UnitCheck --> Totals["汇总分类总量"]
    Totals --> DuplicateCheck{"批号出现多次?"}
    DuplicateCheck -->|是| DuplicateLot["返回重复批号"]
    DuplicateCheck -->|否| Sum["计算已分配总和"]
    Sum --> Difference{"是否存在差额?"}
    Difference -->|否| Success["返回平衡结果"]
    Difference -->|是| ExplanationCheck{"解释覆盖差额?"}
    ExplanationCheck -->|否| ExplanationMismatch["返回解释金额不匹配"]
    ExplanationCheck -->|是| ExplainOk["返回差额为零的平衡结果"]
```

**Diagram sources**
- [recall.rs:200-347](file://crates/qms-kernel/src/recall.rs#L200-L347)

### 召回时钟快照与过期判定

召回时钟的核心函数是 `assess(level, milestones, now)`。它只读三个参数：召回级别、已记录的里程碑和评估时间。它不修改任何数据，也不查询数据库。

评估顺序体现监管优先级：

1. 风险已知后是否在规定小时内开始。
2. 计划报告后是否在规定天数内完成。
3. 完成后的总结报告是否在规定时间内提交。
4. 是否违规声称无需公众通报。
5. 进度报告是否按级别周期更新。
6. 通知失败是否阻止视为充分通知。

`may_claim_no_public_notice` 只在“未售给消费者、通知充分且无失败通知记录”三种条件同时成立时才允许例外。默认必须公开通报，这是 fail-closed 策略。

扩展时间只有在监管引用非空时生效；仅填写 `extension_until` 不会获得宽限期，否则会直接产生 `EXTENSION_NOT_APPROVED` 和完成超期发现。

```mermaid
flowchart TD
    Level["召回级别"] --> StartWindow["风险已知起算开始窗口"]
    StartWindow --> StartCheck{"已开始且在窗口内?"}
    StartCheck -->|否| StartOverdue["标记开始超期"]
    StartCheck --> PlanReport["计划报告起算完成窗口"]
    PlanReport --> ExtensionCheck{"扩展是否经监管批准?"}
    ExtensionCheck -->|否| ExtensionNotApproved["标记扩展未批准"]
    ExtensionCheck --> CompletionCheck{"完成是否在有效期?"}
    CompletionCheck -->|否| CompletionOverdue["标记完成超期"]
    CompletionCheck --> Summary["完成之后五天内提交总结报告"]
    Summary --> SummaryCheck{"总结报告按时提交?"}
    SummaryCheck -->|否| SummaryOverdue["标记总结报告超期"]
    SummaryCheck --> Progress["进度报告周期"]
    Progress --> PublicNotice{"是否可免除公众通报?"}
    PublicNotice --> Required["否则要求公众通报"]
```

**Diagram sources**
- [recall_clocks.rs:1-200](file://crates/qms-kernel/src/recall_clocks.rs#L1-L200)
- [recall_clocks.rs:200-297](file://crates/qms-kernel/src/recall_clocks.rs#L200-L297)

**Section sources**
- [recall.rs:1-200](file://crates/qms-kernel/src/recall.rs#L1-L200)
- [recall.rs:200-347](file://crates/qms-kernel/src/recall.rs#L200-L347)
- [recall_clocks.rs:1-200](file://crates/qms-kernel/src/recall_clocks.rs#L1-L200)
- [recall_clocks.rs:200-297](file://crates/qms-kernel/src/recall_clocks.rs#L200-L297)
- [recall_clocks.rs:1-168](file://crates/qms-kernel/tests/recall_clocks.rs#L1-L168)

## 记录保留与销毁规则模块

记录保留不是“记录保存 N 天后自动删除”。它是版本化规则的最大值收敛过程，还要和法律锁定、未结调查、货架寿命未知和无适用规则一起失败关闭。

### 规则选择策略

保留规则的筛选按记录类别、产品和实体范围匹配。同一法规在同一范围内有多个版本时，只采用最新版本。随后对每个适用规则分别计算 deadline，并取其中最晚的 retain_until。这种“所有规则都必须满足”的策略意味着一个较严法规可以延长另一个较短法规的结果，但不能缩短。

### 保持链路与 Outbox 出站消息协作

记录保留决策应返回 `RetentionDecision`，其中：

- `retain_until` 给出最早可评估释放的时间边界。
- `blockers` 说明为何不能销毁。
- `applied_rules` 说明哪些规则参与计算。
- `disposable` 是当前时间点的结论。

典型协作流程如下：

1. 销毁或释放请求到达。
2. API 层读取记录事实，包括类别、产品、实体、创建时间、货架寿命结束、法律锁定和调查状态。
3. 调用 `retention::evaluate`。
4. 若 `blockers` 非空，则写入 hold 理由或拒绝释放，并记录审计日志。
5. 若全部 blocker 消除且 `retain_until` 已过去，则可释放保留。
6. 若释放会触发下游系统变更，则由 Outbox 发出释放命令。
7. 源系统回执确认后，再把释放证据挂到保留持有链路上。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Api as "API 层"
    participant Kernel as "保留内核"
    participant Chain as "保留持有链路"
    participant Outbox as "出站消息队列"

    Client->>Api: "请求销毁或释放"
    Api->>Kernel: "evaluate(rules, facts, now)"
    Kernel-->>Api: "RetentionDecision"
    Api->>Chain: "写入或检查 blocker"
    Chain-->>Api: "持有结果"
    Api->>Client: "暂不销毁并返回 blocker"
    Api->>Outbox: "在适当时机发出释放命令"
    Outbox-->>Api: "投递状态"
    Api->>Chain: "确认释放后清除对应持有"
```

**Diagram sources**
- [retention.rs:1-200](file://crates/qms-kernel/src/retention.rs#L1-L200)
- [retention.rs:200-270](file://crates/qms-kernel/src/retention.rs#L200-L270)

### 常见失败分支

| 阻止原因 | 含义 | 修复方向 |
|---|---|---|
| 无适用规则 | 找不到匹配的类别、产品或实体 | 完善记录类别或维护规则 |
| 记录类别未知 | 记录本身缺少类别 | 不能由调用方指定类别来绕过规则 |
| 规则无效 | 规则既无月份要求也无年份要求 | 重新编辑法规版本 |
| 货架寿命未知 | 按月计算的需要货架有效期 | 补全产品货架寿命 |
| 法律锁定 | 当前处于法律冻结 | 由法务或合规解除 |
| 调查未结 | 当前调查仍在进行 | 等待调查闭合 |
| 保留期未满 | 最早保留时间未到 | 等待 retain_until |

**Section sources**
- [retention.rs:1-200](file://crates/qms-kernel/src/retention.rs#L1-L200)
- [retention.rs:200-270](file://crates/qms-kernel/src/retention.rs#L200-L270)
- [retention.rs:1-185](file://crates/qms-kernel/tests/retention.rs#L1-L185)

## 资质阻断判定模块

资质模块的作用是防止人员在自己丧失资格后仍然完成重要质量动作。它的重点不是“报警”，而是“阻止 G3 审批”。

### 阻断规则与评估

| 规则编号 | 触发场景 | 影响范围 |
|---|---|---|
| RULE_LICENSE_EXPIRED | 许可证已过期 | 阻止相关人员的 G3 行动 |
| RULE_AUTHORITY_REVOKED | 权限被撤销 | 阻止相关人员的 G3 行动 |
| RULE_POSITION_MISMATCH | 当前岗位不符合 | 阻止相关人员的 G3 行动 |

`evaluate` 会过滤掉非阻断规则、与自己无关的发现以及已经关闭或取消的发现。因此，旧发现和已清理的发现问题不会误伤合法审批。

### 自助解除的安全约束

`may_resolve` 禁止本人解除针对自己的发现。这个约束很关键：如果允许自查自改，阻断机制就会被轻易绕过。API 层可以在发现面板显示该限制，但真正的安全边界必须留在 kernel 层。

### 与质量门禁的关系

`blocks_approval` 使用 `required_gate(action) == Gate::G3`，说明只有明确的 G3 审批动作会被拦截。读取、起草和受限记录写入仍可访问，否则发现本身的修复工作也会停摆。

**Section sources**
- [qualification.rs:1-82](file://crates/qms-kernel/src/qualification.rs#L1-L82)
- [gate.rs](file://crates/qms-kernel/src/gate.rs)

## API 路由对应关系

质量控制能力域的 API 路由把内核函数暴露为带事务、权限、审计和 JSON 序列化的接口。验收路由负责门户、轮次、缺陷、签核基线的查询、写入和阻断描述；出站消息路由负责失败、过期、死信和人工重放的可见性。

### 验收路由的主要语义

验收相关路由通常处理以下端点族：

| 端点 | 主要输入 | 主要输出 | 失败含义 |
|---|---|---|---|
| 门禁轮次列表/详情 | 对象、门禁、轮次 | 轮次证据、阻断器、审核人和时间 | 未知门禁、不存在轮次 |
| 缺陷列表/详情 | 对象、缺陷 | 严重度、是否解决、豁免信息和审批人 | 未知缺陷 |
| 放行签核 | 放行项 | 各项审批结果 | 放行项未知或重复 |
| 基线指标 | 指标名称、基准值 | 基线记录和验证结果 | 基线未知 |
| 门禁结果 | 门禁、轮次、证据、缺陷、签核 | 通过或不通过及阻断原因 | 任一必填项缺失 |

`acceptance.rs` 路由把内核的 `GateBlocker` 序列化为 JSON，并加入额外上下文，如未解释的证据项、开放缺陷引用和已失败的轮次。这一层还负责从数据库行反序列化为结构化值，并把原始字节转为可读结构；解析失败应作为内部错误报告，而不是伪装为用户输入错误。

**Section sources**
- [acceptance.rs:1-200](file://crates/qms-api/src/routes/acceptance.rs#L1-L200)

### 出站消息路由与质量控制的关系

容缺围堵和许多质量动作依赖 Outbox 命令的可靠投递。`outbox.rs` 提供的两个核心操作是：

- `POST /api/v1/outbox/{id}/replay`：人工对未送达命令重新获得投递预算。
- `POST /api/v1/outbox/{id}/delivery-attempt`：连接器报告一次投递结果。

重放前会检查四件事：消息是否存在、是否已发布、是否已过期、是否已死信。已发布的消息绝不重放；已过期命令不复活，应重新下发；死信消息重放时刷新投递预算；其他未送达命令仅增加尝试计数。

投递尝试也受最大尝试次数保护。达到上限后自动进入死信，不再隐藏失败。这样，容缺围堵失败不会被无限重试吞掉，质量团队可以看到真实状态并手动恢复。

**Section sources**
- [outbox.rs:1-200](file://crates/qms-api/src/routes/outbox.rs#L1-L200)
- [outbox.rs:200-330](file://crates/qms-api/src/routes/outbox.rs#L200-L330)

## 性能与幂等性考虑

质量控制域的性能瓶颈通常不在内核层，因为这些核心函数只做内存计算。真正的成本来自：

- 验收轮次、缺陷、签核、基线和证据的反序列化。
- 多条保留规则的类别匹配与版本收敛。
- 召回数量归并与差额解释核对。
- 召回时钟对多个里程碑和级别的遍历。
- 批量 Outbox 查询、分页重放或投递尝试聚合。

建议在 API 层采取以下策略：

1. **按需加载**：不要在一次请求中拉出整个对象树的所有历史证据。
2. **尽早失败**：像 recall 数量校验那样，把最便宜、最常见的输入校验放在前面。
3. **幂等写入**：对重放、回执和确认接口使用唯一键或事务隔离。
4. **分页与上限**：Outbox 列表、事件列表和轮次列表都要有上限。
5. **避免 N+1 查询**：一次性取出规则、事实和事件，再在内存中合并。
6. **只读判定与写操作分离**：召回时钟、保留评估和资质评估应保持幂等，每次调用都基于当前快照重新计算。

幂等性是质量控制域的关键安全属性。例如，同一份召回分配被提交两次不应变成双计；重复的围堵验收回执不应升级为二次事件；Outbox 重放不应反复投递已交付命令。

**Section sources**
- [recall.rs:200-347](file://crates/qms-kernel/src/recall.rs#L200-L347)
- [containment.rs:1-200](file://crates/qms-kernel/src/containment.rs#L1-L200)
- [recall_clocks.rs:200-297](file://crates/qms-kernel/src/recall_clocks.rs#L200-L297)
- [outbox.rs:1-200](file://crates/qms-api/src/routes/outbox.rs#L1-L200)

## 故障排查指南

### 验收门禁无法关闭

最常见原因是证据未记录期望值、实际值或负责人。如果预期值和实际值不一致却留空解释，门禁永远不会变绿。另一个常见原因是“高風險缺陷被试图用商业豁免掩盖”，验收层会拒绝这类豁免，因为高风险缺口不能通过商业化审批消失。

排查步骤：

1. 查看阻断器 code，优先处理 `ACCEPTANCE_VERSION_MISSING`、`ACCEPTANCE_ENVIRONMENT_MISSING`、`ACCEPTANCE_SAMPLE_MISSING`、`ACCEPTANCE_OWNER_MISSING`。
2. 处理 `ACCEPTANCE_NO_EVIDENCE`，确保证据数组非空。
3. 对有差异的证据补 full explanation 和 owner。
4. 处理 `ACCEPTANCE_DEFECT_OPEN`。
5. 确认高风险项没有被错误地当作可豁免缺陷。
6. 如果之前轮次失败，新轮次的 round 必须严格更大。

### CAPA 无法评价或关闭

- `CAPA_PLAN_INVALID`：检查 criteria、metric、root_cause、root_cause_evidence、reviewer_actor_id、窗口顺序和评审人是否等于负责人。
- `CAPA_EFFECTIVENESS_INVALID`：检查是否在 IN_PROGRESS 或 EFFECTIVENESS_REVIEW，证据是否非空，评审时间是否在窗口结束后。
- `CAPA_INVALID_TRANSITION`：只有 EFFECTIVE 的 CAPA 才能关闭。

### 容缺围堵回执失败

| 错误码 | 可能原因 | 处置 |
|---|---|---|
| CONTAINMENT_COMMAND_MISMATCH | 回执 command_id 与命令不一致 | 检查消息分发 key 或重绑 |
| CONTAINMENT_SOURCE_SYSTEM_MISMATCH | 回执 source_system 与命令 target 不同 | 确认连接器命名空间 |
| CONTAINMENT_VERIFIED_REQUIRES_HELD_STATE | 声称已验证但物理未持有 | 要求仓储实际执行上锁 |
| CONTAINMENT_VERIFIED_REQUIRES_EVIDENCE | 验证缺少证据引用 | 补充证据快照 |
| CONTAINMENT_ALREADY_VERIFIED | 已验证后收到降级回执 | 走人工回退流程 |
| CONTAINMENT_FALLBACK_REQUIRES_REASON | 现场回退缺少原因 | 补充人工原因 |
| CONTAINMENT_UNKNOWN_STATE_TRANSITION | 回执未描述已知转换 | 检查源系统上报枚举 |

### 召回数量不平衡

- `RECALL_NO_ALLOCATIONS`：提交空分配。
- `RECALL_DUPLICATE_LOT`：同一个 lot_ref 出现在多个分类。
- `RECALL_UNIT_MISMATCH`：分配单位与召回单位不一致。
- `RECALL_NEGATIVE_QUANTITY`：出现负数量。
- `RECALL_BALANCE_NOT_MET`：总和小于受影响数量且无解释。
- `RECALL_EXPLANATION_REASON_REQUIRED` 或 `RECALL_EXPLANATION_OWNER_REQUIRED`：解释不完整。
- `RECALL_EXPLANATION_MISMATCH`：解释差额不等于不平衡差额。
- `RECALL_ILLEGAL_CATEGORY_TRANSITION`：批号跳到不允许的分类。
- `RECALL_UNKNOWN_LOT`：批号不属于本次召回。

### 召回时钟始终要求公开通报

如果 `public_notice_required` 始终为 true，应检查三点：

1. `sold_to_consumers` 是否为 `false`。
2. `notification_sufficient` 是否为 `true`。
3. `notification_failed_at` 是否仍为空。

此外，扩展仅在 `extension_regulator_ref` 非空且非空白时生效；只填 `extension_until` 会被判定为扩展未批准。

### 记录保留永不释放

如果记录长期不可销毁，应先查 `RetentionBlocker` 中最靠前的原因：

1. `RETENTION_RECORD_CATEGORY_UNKNOWN` 时，检查记录是否缺少类别。
2. `RETENTION_NO_APPLICABLE_RULE` 时，检查规则是否匹配当前类别、产品和实体。
3. `RETENTION_RULE_INVALID` 时，检查该法规版本是否既没有 `months_after_shelf_life` 也没有 `minimum_years`。
4. `RETENTION_SHELF_LIFE_UNKNOWN` 时，检查产品是否缺少货架寿命结束时间。
5. `RETENTION_LEGAL_HOLD` 时，检查法律锁定是否已解除。
6. `RETENTION_INVESTIGATION_OPEN` 时，检查调查状态。
7. `RETENTION_NOT_ELAPSED` 时，把 `retain_until` 交给调度系统，而不是立即再次提交销毁请求。

### Outbox 命令不再自动重试

如果命令停留在已死信状态，说明自动重试预算已耗尽。此时只能通过人工重放获得新的投递机会。重放是受审计的人类操作，必须提供 reason。已发布的消息不可重放，过期的命令也不能复活。

**Section sources**
- [containment.rs:1-200](file://crates/qms-kernel/src/containment.rs#L1-L200)
- [recall.rs:1-200](file://crates/qms-kernel/src/recall.rs#L1-L200)
- [recall_clocks.rs:1-200](file://crates/qms-kernel/src/recall_clocks.rs#L1-L200)
- [retention.rs:1-200](file://crates/qms-kernel/src/retention.rs#L1-L200)
- [outbox.rs:1-200](file://crates/qms-api/src/routes/outbox.rs#L1-L200)

## 结论

质量控制能力域的七个模块共同构成一个谨慎的决策系统：

- 验收门禁要求每一版产品都用真实数据、环境、样本和责任人都能复现通过。
- CAPA 把观察期证据与效果结论强绑定，无效结果必须重新打开并升级。
- 容缺围堵明确区分“发命令”和“已物理持有”，并在终态后拒绝静默降级。
- 召回数量坚持五类互斥加总额平衡，批号迁移只能按允许表流动。
- 召回时钟只提供法定窗口的客观计算和公开通报判定，不把自动化替代监管判断。
- 记录保留按最新有效规则的最大保留期收敛，并由法律锁定或调查无条件阻止销毁。
- 资质检查保证 G3 质量审批不会落在失去资格的人员身上。

避免循环依赖的最佳实践是保持“kernel 零 I/O、API 负责连接”的清晰边界。召回时钟不写事件；记录保留不直接操作持有链；资质不决定具体业务流程，只声明谁不能做哪些 G3 动作；容缺围堵不自行释放所有隔离，而是把剩余独立持有交由关闭门限计算。这样的划分既便于单元测试，又能在质量事件发生风暴时保持各模块仍可独立回归。