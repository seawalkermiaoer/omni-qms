# 纠正预防措施（CAPA）与容缺围堵措施（Containment）

<cite>
**本文档引用的文件**
- [crates/qms-kernel/src/capa.rs](file://crates/qms-kernel/src/capa.rs)
- [crates/qms-kernel/src/containment.rs](file://crates/qms-kernel/src/containment.rs)
- [crates/qms-kernel/tests/capa_and_recall.rs](file://crates/qms-kernel/tests/capa_and_recall.rs)
- [crates/qms-kernel/tests/containment_rules.rs](file://crates/qms-kernel/tests/containment_rules.rs)
- [apps/web/src/features/containment/ContainmentForm.tsx](file://apps/web/src/features/containment/ContainmentForm.tsx)
- [apps/web/src/features/capa/CapaSection.tsx](file://apps/web/src/features/capa/CapaSection.tsx)
- [crates/qms-api/src/routes/outbox.rs](file://crates/qms-api/src/routes/outbox.rs)
- [crates/qms-api/src/routes/quality.rs](file://crates/qms-api/src/routes/quality.rs)
</cite>

## 目录

1. [概述](#概述)
2. [模块结构](#模块结构)
3. [CAPA 状态机与有效性评审](#capa-状态机与有效性评审)
4. [容缺围堵措施状态机与命令回执核对](#容缺围堵措施状态机与命令回执核对)
5. [完整调用路径](#完整调用路径)
6. [依赖关系分析](#依赖关系分析)
7. [性能考虑](#性能考虑)
8. [故障排查](#故障排查)
9. [测试最小示例集](#测试最小示例集)
10. [结论](#结论)

## 概述

qms-kernel 的 `capa` 与 `containment` 两个 Rust 模块，把质量体系中的两条核心审核流程实现为**纯函数式状态机**：

- **CAPA 计划（纠正预防措施）**：从创建计划开始，进入执行阶段，观察一段“观察窗口”，由独立评审员记录有效性结果；有效则关闭，无效则重新开放并升级。
- **容缺围堵措施（Containment）**：发出 Outbox 命令不等于实际 hold，只有在源系统返回匹配命令、报告“已 Hold”并且附带证据时，才转为 Verified。超时时按到期策略升级到负责人或总监。

这两个模块刻意不持有数据库连接，只暴露类型、校验函数和状态转移函数，从而保证质量规则可被 API 层、测试与下游工作流共同复用。

## 模块结构

```mermaid
graph TB
    subgraph "前端"
        CF["ContainmentForm<br/>生成提交载荷"]
        CS["CapaSection<br/>发起 CAPA 计划与有效性评审"]
    end

    subgraph "qms-api"
        Q["quality.rs"]
        O["outbox.rs"]
    end

    subgraph "qms-kernel"
        CAPA["capa.rs"]
        CNT["containment.rs"]
        EVID["evidence::EvidenceRef"]
    end

    CF --> Q
    CS --> Q
    Q --> CNT
    Q --> CAPA
    CNT --> EVID
    CAPA --> EVID
    O -.-> Q
```

**图示来源**
- [crates/qms-api/src/routes/quality.rs:565-690](file://crates/qms-api/src/routes/quality.rs#L565-L690)
- [crates/qms-api/src/routes/outbox.rs:200-330](file://crates/qms-api/src/routes/outbox.rs#L200-L330)
- [apps/web/src/features/containment/ContainmentForm.tsx:1-200](file://apps/web/src/features/containment/ContainmentForm.tsx#L1-L200)
- [apps/web/src/features/capa/CapaSection.tsx:1-75](file://apps/web/src/features/capa/CapaSection.tsx#L1-L75)

**节来源**
- [crates/qms-kernel/src/capa.rs:1-269](file://crates/qms-kernel/src/capa.rs#L1-L269)
- [crates/qms-kernel/src/containment.rs:1-300](file://crates/qms-kernel/src/containment.rs#L1-L300)

## CAPA 状态机与有效性评审

### CapaState 七态

| 状态 | 常量名 | 业务含义 |
|---|---|---|
| 打开 | `Open` | 计划已创建但尚未执行 |
| 执行中 | `InProgress` | 纠正措施正在落实 |
| 有效性评审 | `EffectivenessReview` | 已达到评审时机，等待独立评审 |
| 有效 | `Effective` | 观察期内未再出现同一问题，可关闭 |
| 无效 | `Ineffective` | 观察期内仍出现同一问题 |
| 重新开放 | `Reopened` | 无效后回到执行中 |
| 已关闭 | `Closed` | 流程终结 |

序列大致为 `Open → InProgress → EffectivenessReview → Effective / Ineffective`；`Ineffective` 会回到 `Reopened`，最终经 `Effective` 到达 `Closed`。

`is_reviewable()` 用于约束“谁可以记入有效性评审”：只有 `InProgress` 与 `EffectivenessReview` 允许提交评审。其余状态（含 `Effective`、`Ineffective`、`Reopened`、`Closed`）均拒绝。

### CapaPlan 字段语义

| 字段 | 语义 |
|---|---|
| `root_cause` | 根本原因文本，不得为空 |
| `root_cause_evidence` | 引用至少一个证据快照，否则缺失根因证据 |
| `criteria` | 衡量是否有效的成功标准 |
| `metric` | 统计指标名称 |
| `observation_window_start` | 观察窗起点 |
| `observation_window_end` | 观察窗终点；必须严格晚于起点 |
| `owner_actor_id` | 责任方actor |
| `reviewer_actor_id` | 独立评审人；不能等于责任人 |
| `due_date` | 最迟完成日期 |

### validate_plan 校验链

校验以“早失败”顺序进行：`criteria` → `metric` → `root_cause` → `root_cause_evidence` → `reviewer_actor_id` 非空 → 观察窗有序 → `reviewer ≠ owner`。任一检查失败即立即返回对应 `CapaError`，后续检查不再执行。

### 有效性输入、结果与 apply_effectiveness

`EffectivenessInput` 包含评审结果、证据、评审人、评审时间和指标结果；`apply_effectiveness(state, plan, input)` 的顺序是：

1. 状态必须在 `is_reviewable()`；
2. 有效性证据非空；
3. `reviewed_at` 不得早于 `observation_window_end`；
4. 分支产出 `EffectivenessResult{resulting_state, reopen, escalate}`：

```mermaid
flowchart TD
    Start(["apply_effectiveness"]) --> CheckReviewable{"状态可评审？"}
    CheckReviewable -->|"否"| Err1["NotInReviewableState"]
    CheckReviewable -->|"是"| CheckEvidence{"有有效性证据？"}
    CheckEvidence -->|"否"| Err2["MissingEffectivenessEvidence"]
    CheckEvidence -->|"是"| CheckWindow{"reviewed_at ≥ 观察窗结束？"}
    CheckWindow -->|"否"| Err3["ReviewBeforeWindowEnd"]
    CheckWindow -->|"是"| Branch{"outcome 是什么？"}
    Branch -->|"Effective"| OkEffective["Effective<br/>reopen=false, escalate=false"]
    Branch -->|"Ineffective"| OkIneffective["Reopened<br/>reopen=true, escalate=true"]
```

**图示来源**
- [crates/qms-kernel/src/capa.rs:201-269](file://crates/qms-kernel/src/capa.rs#L201-L269)

### can_close 的有效性约束

`can_close()` 只接受 `Effective`；其它所有状态都返回 `InvalidTransition`，其目标状态固定为 `Closed`，便于调用方展示“该状态无法直接关闭”的错误。

### CapaError 代码分组

| 变体 | code() 分组 |
|---|---|
| `MissingCriteria`、`MissingMetric`、`MissingRootCause`、`MissingEvidence`、`MissingReviewer`、`InvalidObservationWindow`、`ReviewerEqualsOwner` | `CAPA_PLAN_INVALID` |
| `ReviewBeforeWindowEnd`、`MissingEffectivenessEvidence`、`NotInReviewableState` | `CAPA_EFFECTIVENESS_INVALID` |
| `InvalidTransition` | `CAPA_INVALID_TRANSITION` |

`message()` 返回人类可读的英文提示；前端通过 `code` 映射到 `capa.errors.*` i18n 键。

**节来源**
- [crates/qms-kernel/src/capa.rs:1-269](file://crates/qms-kernel/src/capa.rs#L1-L269)
- [apps/web/src/features/capa/CapaSection.tsx:1-75](file://apps/web/src/features/capa/CapaSection.tsx#L1-L75)
- [crates/qms-kernel/tests/capa_and_recall.rs:1-200](file://crates/qms-kernel/tests/capa_and_recall.rs#L1-L200)

## 容缺围堵措施状态机与命令回执核对

### 语义前提：Outbox 发出命令 ≠ hold

`containment.rs` 的文件注释明确指出：**向 Outbox 写入命令不是 hold**。初始状态始终是 `Pending`，只有收到“匹配的命令、实际 Held 状态、至少一条证据”的组合回执，才能变成 `Verified`。这一假设贯穿 `apply_source_ack` 的所有分支。

### ContainmentState 四态

| 状态 | 常量名 | 含义 |
|---|---|---|
| 待处理 | `Pending` | 命令已发出，未见回执 |
| 已确认 | `Acknowledged` | 源系统已接收，但尚未证明实际 Hold |
| 已验证 | `Verified` | 物理 hold 已由证据证实 |
| 失败 | `Failed` | 拒绝、失败或未 hold |

### ReportedStatus 与 ActualState

- `ReportedStatus`：`Accepted`、`Rejected`、`Failed`、`Verified`，表示源系统对命令的处理结果。
- `ActualState`：`Held`、`NotHeld`、`Unknown`，表示源系统报告的物理状态。

### apply_source_ack 状态转移表

输入是 `(current, command, ack)`；先做身份校验，再按优先级判断：

1. 若 `ack.command_id` 与命令不一致，返回 `CommandMismatch`。
2. 若 `ack.source_system` 与命令不一致，返回 `SourceSystemMismatch`。
3. 若当前已经是 `Verified`：仅当回执仍满足 `is_verifying` 才幂等返回 `Verified`；否则返回 `AlreadyVerified`。
4. 若回执状态是 `Rejected` 或 `Failed`，直接到 `Failed`。
5. 若回执状态是 `Verified`：必须 `actual_state == Held` 且至少一条证据，否则分别报错。
6. 否则按 `actual_state` 判定：`NotHeld → Failed`，`Unknown → Acknowledged`，`Held + evidence → Verified`，`Held + 无证据 → VerifiedRequiresEvidence`。

```mermaid
stateDiagram-v2
    [*] --> Pending : initial_state()
    Pending --> Acknowledged : Accepted/未知实际状态但有回执
    Pending --> Failed      : Rejected 或 Failed 回执
    Pending --> Verified    : Accepted/Held + 证据
    Acknowledged --> Verified   : H eld + 证据
    Acknowledged --> Failed     : NotHeld
    Acknowledged --> Acknowledged: Unknown + 证据
    Verified --> Verified   : 幂等重复 Verifying 回执
    Verified --> Failed     : Rejected/NotHeld(不允许，走 AlreadyVerified)
    Verified --> Failed     : Failed
    Acknowledged --> Verified   : Verified + Held + 证据
    Verified --> Verified   : Verified + Held + 证据
    Acknowledged --> Verified   : H eld + 证据
    Pending --> Failed      : NotHeld 或 R ejected/Fail ed
    Verified --> Failed     : NotHeld 或 R ejected/Fail ed
```

**图示来源**
- [crates/qms-kernel/src/containment.rs:1-300](file://crates/qms-kernel/src/containment.rs#L1-L300)

### ManualFallback 与 apply_manual_fallback

当源系统不可达时使用人工补充。`ManualFallback` 需要 `actual_state`、`reason`、`evidence`、`performed_at`。

`apply_manual_fallback(current, fallback)` 的规则：

- 已 `Verified` 时一律返回 `AlreadyVerified`，体现**已知 verified 不可降级**原则；
- `reason` 去空白后为空返回 `FallbackRequiresReason`；
- 无证据返回 `VerifiedRequiresEvidence`；
- 按 `actual_state` 转移到 `Held → Verified`、`NotHeld → Failed`、`Unknown → Acknowledged`。

注意：手动补充不是源回执，它不会伪造任何 `SourceAck`，也不改变命令的生命周期。

### Escalation 与 escalation_for

`Escalation` 取值为 `None`、`Owner`、`Director`。

`escalation_for(state, deadline_at, now)` 的逻辑是：

- 若 `now ≤ deadline_at`，返回 `None`，尚未超时；
- 超时时根据状态选择级别：`Pending → Director`、`Acknowledged → Owner`、`Verified / Failed → None`。

这意味着越早期的状态在超时需要更高级别的介入，而已经验证或失败的容缺不需要继续升级。

### ContainmentError 全部变体及 code()/message()

| 变体 | code() | message() 要点 |
|---|---|---|
| `CommandMismatch { expected, received }` | `CONTAINMENT_COMMAND_MISMATCH` | “回执来自命令 X，但该动作发出了 Y” |
| `SourceSystemMismatch { expected, received }` | `CONTAINMENT_SOURCE_SYSTEM_MISMATCH` | “回执来自系统 X，目标系统是 Y” |
| `VerifiedRequiresHeldState` | `CONTAINMENT_VERIFIED_REQUIRES_HELD_STATE` | “VERIFIED 声明要求实际 Hold 状态” |
| `VerifiedRequiresEvidence` | `CONTAINMENT_VERIFIED_REQUIRES_EVIDENCE` | “验证至少需要一个证据引用” |
| `AlreadyVerified` | `CONTAINMENT_ALREADY_VERIFIED` | “已验证的容缺动作不可降级” |
| `FallbackRequiresReason` | `CONTAINMENT_FALLBACK_REQUIRES_REASON` | “现场替代方案需要提供理由” |
| `UnknownStateTransition` | `CONTAINMENT_UNKNOWN_STATE_TRANSITION` | “回执没有描述已知状态转移” |

**节来源**
- [crates/qms-kernel/src/containment.rs:1-300](file://crates/qms-kernel/src/containment.rs#L1-L300)
- [crates/qms-kernel/tests/containment_rules.rs:1-238](file://crates/qms-kernel/tests/containment_rules.rs#L1-L238)

## 完整调用路径

### 从前端到内核的端到端链路

```mermaid
sequenceDiagram
    participant UI as "前端 ContainmentForm"
    participant API as "qms-api quality.rs"
    participant Kernel as "kernel containment.rs"
    participant DB as "数据库"

    UI->>API: POST /api/v1/containment-actions/:id/source-ack
    API->>API: 解析 payload 并校验 status/actual_state
    API->>DB: SELECT FOR UPDATE 装载 containment_actions
    API->>Kernel: apply_source_ack(Pending, ContainmentCommand, SourceAck)
    Kernel-->>API: Acknowledged 或 Verified 或错误
    API->>DB: INSERT containment_acks
    API->>DB: UPDATE containment_actions.status
    API-->>UI: dry_run 预览或最终状态
```

**图示来源**
- [crates/qms-api/src/routes/quality.rs:565-690](file://crates/qms-api/src/routes/quality.rs#L565-L690)
- [crates/qms-kernel/src/containment.rs:1-300](file://crates/qms-kernel/src/containment.rs#L1-L300)

关键实现点：

1. `source_ack` 使用 `Action::AcknowledgeCommand` 权限，资源限定为 `CONTAINMENT_ACTION` 和 action id。
2. `command_id`、`source_system`、`status`、`actual_state` 是必填字符串；`target_version` 可选，用于断言目标对象版本未迁移。
3. 请求先通过 `ReportedStatus::parse` 与 `ActualState::parse` 校验，避免非法枚举进入内核。
4. `ContainmentCommand` 的数据全部读自数据库行：`command_id`、`target_source_system`、`deadline_at`；这保证了内核比较的是“持久化后的原始命令”。
5. `apply_source_ack` 只做纯逻辑，不接触 I/O；任何业务约束失败都以 `ContainmentError` 返回。
6. dry_run 模式回滚事务并返回仅含 `dry_run: true` 的预览 JSON。
7. 落库包含两部分：`containment_acks` 审计表和 `containment_actions` 的状态及时间戳列；`ACKNOWLEDGED`、`VERIFIED`、`FAILED` 各自拥有独立的 time-to-live 字段。
8. `assert_target_version` 与 `assert_source_system_allowed` 是 API 层的额外边界，分别保护“目标对象已迁移”与“只能代表自己系统的源系统”。

### Outbox 出站消息的关系

`qms-api/src/routes/outbox.rs` 提供：

- `GET /api/v1/outbox?limit=N`：列出租户下的出站消息及其尝试次数、上次错误、下次尝试时间与死信时间。
- `POST /api/v1/outbox/{id}/replay`：由人工触发，把 `PENDING`、`CLAIMED`、`FAILED`、`DEAD_LETTER` 等未终态消息置回 `PENDING` 并给予新重试预算；已 `PUBLISHED` 的消息返回冲突；过期的 `EXPIRED` 消息不复用。
- `POST /api/v1/outbox/{id}/delivery-attempt`：连接器记录单次投递结果，受默认最大尝试次数保护；耗尽后进入死信。

二者与 `containment` 的关系是“职责分离”：

- `outbox.rs` 管理**消息级生命周期**（是否发出、尝试几次、是否过期）。
- `containment.rs` 管理**业务级实体状态**（是否真 Hold）。
- 因此，“Outbox 已发出 ≠ hold”成立：一条消息可以是 `PENDING`/`CLAIMED`，此时 `initial_state()` 仍是 `Pending`；即使已 `PUBLISHED`，只要没收到有效 `SourceAck`，也不会自动变为 `Verified`。

对于“容缺升级到质量事件工作流的入口”：质量事件的升级通常发生在 `escalation_for()` 返回 `Owner` 或 `Director` 之后，由上层编排器基于 `deadline_at` 与 `now` 决定下一步动作；内核只提供升级等级，不包含具体事件创建工作流细节。

### CAPA 前端的可用性

`CapaSection.tsx` 暴露两类 mutation：创建 CAPA 计划与提交有效性评审。提交效果后会更新本地 `result`，前端根据 `EffectivenessResult.resulting_state`、`reopen`、`escalate` 决定是否引导用户进入重新开放或升级。

**节来源**
- [crates/qms-api/src/routes/quality.rs:565-690](file://crates/qms-api/src/routes/quality.rs#L565-L690)
- [crates/qms-api/src/routes/outbox.rs:1-330](file://crates/qms-api/src/routes/outbox.rs#L1-L330)
- [apps/web/src/features/containment/ContainmentForm.tsx:1-200](file://apps/web/src/features/containment/ContainmentForm.tsx#L1-L200)
- [apps/web/src/features/capa/CapaSection.tsx:1-75](file://apps/web/src/features/capa/CapaSection.tsx#L1-L75)

## 依赖关系分析

```mermaid
graph LR
    EF["evidence::EvidenceRef"] --> CAPA
    EF --> CNT
    CAPA --> ERR_CAPA["CapaError"]
    CNT --> ERR_CNT["ContainmentError"]
    CNT --> ESC["Escalation"]
    CNT --> ACK["SourceAck"]
    CNT --> CMD["ContainmentCommand"]
```

**图示来源**
- [crates/qms-kernel/src/capa.rs:1-269](file://crates/qms-kernel/src/capa.rs#L1-L269)
- [crates/qms-kernel/src/containment.rs:1-300](file://crates/qms-kernel/src/containment.rs#L1-L300)

耦合特点：

- 两个模块都不依赖 qms-api，也不访问数据库，属于干净的业务内核。
- 两者都依赖 `EvidenceRef`，说明“证据引用”是跨领域的质量事实。
- `containment.rs` 导出 `EvidenceReference = EvidenceRef` 别名，让导入它的 API 模块少一个 import。
- API 层通过 `qms_kernel::gate::Action` 控制准入，但没有把 gate 逻辑下沉进内核，保持内核最小。
- 外部扩展点是“上游编排者读取 `escalation_for`”和“下游根据 `ApplyEffectivenessResult.reopen/escalate` 触发召回或再次执行纠正”。

**节来源**
- [crates/qms-kernel/src/capa.rs:1-269](file://crates/qms-kernel/src/capa.rs#L1-L269)
- [crates/qms-kernel/src/containment.rs:1-300](file://crates/qms-kernel/src/containment.rs#L1-L300)

## 性能考虑

- 两个内核函数的复杂度均为 `O(n)`，其中 `n` 主要是证据列表长度。`validate_plan`、`apply_effectiveness`、`apply_source_ack` 都是单次线性扫描，没有递归。
- 校验采用短路返回，避免对不完整计划产生多余计算。
- `apply_source_ack` 先做 `command_id` 与 `source_system` 两路常数判断，能尽早拒绝错配回执，降低后续匹配成本。
- API 层使用 `SELECT ... FOR UPDATE` 装载待变更动作，避免并发回执竞争改写同一行为；批量查询限制为硬上限，防止前端一次加载过多数据。
- `containment_escalation` 与 `containment_rules` 测试覆盖了大量分支组合，可作为回归基准；新增规则时应优先加入这些用例而非只在 API 层测试覆盖。

[本节为通用指导，不直接分析具体文件，故无节来源]

## 故障排查

### CAPA 相关错误

| 现象 | 最可能原因 | 处理建议 |
|---|---|---|
| 计划创建失败并返回 `CAPA_PLAN_INVALID` | 缺少 criteria/metric/root_cause/evidence/reviewer，或 reviewer 等于 owner，或观察窗无序 | 回填必需字段并确保 `reviewer ≠ owner`，且 `observation_window_end > observation_window_start` |
| 有效性评审失败并返回 `CAPA_EFFECTIVENESS_INVALID` | 不在可评审状态、缺少有效性证据、评审时间早于观察窗结束 | 先推进到 `InProgress` 或 `EffectivenessReview`，附证据并把 `reviewed_at` 放到 `observation_window_end` 之后 |
| 关闭失败并返回 `CAPA_INVALID_TRANSITION` | 并非 `Effective` 状态 | 先记录有效性评审并达到 `Effective`，不要试图关闭 `InProgress` 或 `Reopened` |

### Containment 相关错误

| 现象 | code() | 处理建议 |
|---|---|---|
| 回执与命令不一致 | `CONTAINMENT_COMMAND_MISMATCH` | 后端传入的 `command_id` 必须来自同一次 action 写入 |
| 回执来源系统与目标不一致 | `CONTAINMENT_SOURCE_SYSTEM_MISMATCH` | 确认 `source_system` 与持久化的 `target_source_system` 一致 |
| 用非 Held 状态尝试验证 | `CONTAINMENT_VERIFIED_REQUIRES_HELD_STATE` | 真实 hold 后才能发送 `Verified`；其他情况应退回 `Acknowledged` |
| 用 Verified 却无证据 | `CONTAINMENT_VERIFIED_REQUIRES_EVIDENCE` | 补充 `evidence` 数组，至少一个证据引用 |
| 对已验证动作再次回执 | `CONTAINMENT_ALREADY_VERIFIED` | 已验证是不可降级的终点；需要重新发起新的容缺行动 |
| 人工替代缺少理由 | `CONTAINMENT_FALLBACK_REQUIRES_REASON` | 填写 `fallback.reason` |
| 人工替代缺少证据 | `CONTAINMENT_VERIFIED_REQUIRES_EVIDENCE` | 补上证据 |

### Outbox 相关错误

| 现象 | 错误码 | 处理建议 |
|---|---|---|
| 对已发出的消息 replay | `OUTBOX_ALREADY_PUBLISHED` | 已投递的消息不复用；如需重发，请发出新命令 |
| 对已过期的消息 replay | `OUTBOX_EXPIRED` | 过期命令不再覆盖目标，需要发出新命令 |
| 连接器报超出重试上限 | `OUTBOX_DEAD_LETTERED` | 进入死信队列后必须人工 replay |
| 尝试 replay 不存在 | `OUTBOX_MESSAGE_NOT_FOUND` | 检查消息 id 与 tenant 范围 |

**节来源**
- [crates/qms-api/src/routes/outbox.rs:1-330](file://crates/qms-api/src/routes/outbox.rs#L1-L330)
- [crates/qms-api/src/routes/quality.rs:565-690](file://crates/qms-api/src/routes/quality.rs#L565-L690)

## 测试最小示例集

### CAPA 用例集合

以下为 `capa_and_recall.rs` 覆盖的核心场景：

| 场景 | 断言要点 |
|---|---|
| 完整计划合法 | `validate_plan(&plan())` 成功 |
| 各字段缺失 | 分别断言 `MissingCriteria`、`MissingMetric`、`MissingRootCause`、`MissingEvidence`、`MissingReviewer` |
| 观察窗逆序 | 断言 `InvalidObservationWindow` |
| reviewer 等于 owner | 断言 `ReviewerEqualsOwner` |
| 观察窗结束前评审 | 断言 `ReviewBeforeWindowEnd` |
| 缺少有效性证据 | 断言 `MissingEffectivenessEvidence` |
| 有效评审结果 | `resulting_state == Effective`，`reopen=false`，`escalate=false` |
| 无效评审结果 | `resulting_state == Reopened`，`reopen=true`，`escalate=true` |
| 只能关闭 Effective | 除 `Effective` 外五个状态均不得关闭 |

**节来源**
- [crates/qms-kernel/tests/capa_and_recall.rs:1-200](file://crates/qms-kernel/tests/capa_and_recall.rs#L1-L200)

### Containment 用例集合

| 场景 | 断言要点 |
|---|---|
| 发出命令不等于 hold | `initial_state() == Pending`，不等于 `Verified` |
| 仅接受的回执 | `Pending` + `Accepted` + `Unknown` + 无证据 → `Acknowledged` |
| 带证据的实际 Hold | `Acknowledged` + `Accepted` + `Held` + 证据 → `Verified` |
| 未持货不能验证 | `NotHeld` 或 `Unknown` 带 Verified 报 `VerifiedRequiresHeldState` |
| 缺少证据 | `Verified` + `Held` + 无证据报 `VerifiedRequiresEvidence` |
| Rejected/Failed 转失败 | `Rejected`/`Failed` 或 `NotHeld` → `Failed` |
| 重复回执幂等 | 相同 ack 两次得到相同结果 |
| 已验证不可降级 | 已 `Verified` 再收其他回执返回 `AlreadyVerified` |
| 命令不匹配 | `CommandMismatch` |
| 源系统不匹配 | `SourceSystemMismatch` |
| 超时报 Director | `Pending` 超过 `deadline_at` → `Director` |
| 超时报 Owner | `Acknowledged` 超过 `deadline_at` → `Owner` |
| 已验证不升级 | `Verified` + 过期 → `None` |
| 释放一个 hold 不影响其他 | `remaining_independent_holds` 过滤给定 action_id |

以上第 1、7、8、4–5 条合起来恰好构成文档目标要求的四个最小示例：`Rejected`、`Unknown`、`VerifiedWithEvidence`、`AlreadyVerified`。

**节来源**
- [crates/qms-kernel/tests/containment_rules.rs:1-238](file://crates/qms-kernel/tests/containment_rules.rs#L1-L238)

## 结论

`capa` 与 `containment` 是 qms-kernel 中最具代表性的“纯函数 + 强类型”质量规则模块：

- CAPA 通过 `CapaPlan` 的九字段契约、`validate_plan` 的短路校验链、以及 `apply_effectiveness` 的明确分支，把“有效→关闭、无效→重新开放并升级”这一质量闭环表达为一组可测试的输出值。
- Containment 通过 `initial_state()` 与 `apply_source_ack` 的状态转移表，把“Outbox 发消息不是 hold”这条重要业务假设固化为不可绕过的不变量；`ManualFallback` 进一步区分了“源系统不可达的人工事实”和“源回执”，并用 `AlreadyVerified` 阻止对已验证行为的降级。
- `escalation_for` 把超时决策收敛到三级枚举，为上游调度器提供统一入口。
- API 层负责把 `containment.rs` 与 `capa.rs` 暴露给 REST 路由，并在入库前补齐 `command_id`、`source_system`、`received_at`、目标版本与凭据校验。

在扩展新行为时，推荐优先遵循现有模式：定义显式枚举与错误变体 → 写出短路径校验 → 用 kernel 测试覆盖主要分支 → 再由 API 测试或端到端用例把路由、数据库与内核串联起来。

[本节为总结性内容，不直接分析具体文件，故无节来源]