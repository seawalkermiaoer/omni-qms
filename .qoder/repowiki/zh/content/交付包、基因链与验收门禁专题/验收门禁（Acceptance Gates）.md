# 验收门禁（Acceptance Gates）

<cite>
**本文档引用的文件**
- [20261205000011_acceptance_gates.sql](file://migrations/20261205000011_acceptance_gates.sql)
- [acceptance.rs（内核实现）](file://crates/qms-kernel/src/acceptance.rs)
- [acceptance.rs（API 路由）](file://crates/qms-api/src/routes/acceptance.rs)
- [mod.rs（路由聚合与 ReqCtx）](file://crates/qms-api/src/routes/mod.rs)
- [delivery.rs（交付包）](file://crates/qms-api/src/routes/delivery.rs)
- [acceptance_gates.rs（集成测试）](file://crates/qms-api/tests/acceptance_gates.rs)
- [acceptance.rs（内核单元测试）](file://crates/qms-kernel/tests/acceptance.rs)
- [acceptance-gates.spec.ts（E2E 用例）](file://apps/web/e2e/acceptance-gates.spec.ts)
</cite>

## 目录
1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 引言

验收门禁是最终计划第 9 章的核心控制点：在生产发布之前，平台必须确保五条“门”全部关闭。每条门都基于真实数据（版本、环境、样本、预期与实测结果、缺陷、负责人），由内核 `evaluate_gate` 独立判定，外部无法静默篡改。Go-Live 门还额外要求客户授权负责人对七项签署项逐项书面批准，技术证据不得替代该批准。生产发布必须五门全闭——这是业务硬性约束，任何单门未关都会导致 `production_release_permitted` 为 `false`。

本专题文档聚焦五张表结构、RLS 隔离、`GateId` 与 `SignOffItem` 定义、`evaluate_gate` 判定流程、缺陷等级与豁免规则、基线度量改进声明、API 端点模型、以及它与交付包、同步对账、对象记录、事件工作流的集成点。

## 项目结构

验收门禁横跨数据库迁移层、内核纯逻辑层、API 路由层以及端到端测试层，整体组织方式如下：

```mermaid
graph TB
    subgraph "数据库迁移层"
        SQL["20261205000011_acceptance_gates.sql"]
    end

    subgraph "内核逻辑层 qms-kernel"
        KernelAcceptance["acceptance.rs<br/>GateId / GateRecord / GateVerdict<br/>evaluate_gate / waive_defect<br/>claim_improvement / BaselineMetric"]
    end

    subgraph "API 路由层 qms-api"
        RouteAcceptance["routes/acceptance.rs<br/>record_round / list_gates / gate_detail<br/>close_gate / sign-off / resolve / waive<br/>baseline 记录与列举"]
        RouteMod["routes/mod.rs<br/>ReqCtx / AuthorizeExt"]
        DeliveryRoute["routes/delivery.rs<br/>交付包组装"]
    end

    subgraph "测试层"
        ApiTest["tests/acceptance_gates.rs"]
        KernelTest["kernel/tests/acceptance.rs"]
        E2ETest["apps/web/e2e/acceptance-gates.spec.ts"]
    end

    SQL --> KernelAcceptance
    KernelAcceptance --> RouteAcceptance
    RouteMod --> RouteAcceptance
    DeliveryRoute --> RouteAcceptance
    ApiTest --> RouteAcceptance
    KernelTest --> KernelAcceptance
    E2ETest --> RouteAcceptance
```

**图示来源**
- [20261205000011_acceptance_gates.sql:1-127](file://migrations/20261205000011_acceptance_gates.sql#L1-L127)
- [acceptance.rs（内核实现）:1-425](file://crates/qms-kernel/src/acceptance.rs#L1-L425)
- [acceptance.rs（API 路由）:1-1183](file://crates/qms-api/src/routes/acceptance.rs#L1-L1183)

各层次职责清晰：迁移负责持久化结构与 RLS 策略；内核负责不可变判定逻辑；API 负责鉴权、参数校验、事务边界与审计日志；测试覆盖端到端语义与防御性边界。

**章节来源**
- [20261205000011_acceptance_gates.sql:1-127](file://migrations/20261205000011_acceptance_gates.sql#L1-L127)
- [acceptance.rs（内核实现）:1-60](file://crates/qms-kernel/src/acceptance.rs#L1-L60)

## 核心组件

### 五张数据表

| 表名 | 主键 | 租户隔离列 | 关键业务字段 | 唯一索引 |
| --- | --- | --- | --- | --- |
| `acceptance_rounds` | `id uuid` | `tenant_id` | `gate`、`round_no`、`version_text`、`environment`、`sample_ref`、`owner_name`、`evidence jsonb`、`passed bool`、`verdict jsonb` | `(tenant_id, gate, round_no)` |
| `acceptance_defects` | `id uuid` | `tenant_id` | `gate`、`defect_ref`、`severity`、`description`、`owner_name`、`resolved_at`、`waived_at`、`waiver_reason`、`waiver_approver` | `(tenant_id, gate, defect_ref)` |
| `acceptance_sign_offs` | `id uuid` | `tenant_id` | `gate`、`item`、`statement`、`approved_by_actor_id` | `(tenant_id, gate, item)` |
| `acceptance_gate_closures` | `id uuid` | `tenant_id` | `gate`、`round_no`、`closed_by_actor_id`、`closed_at` | `(tenant_id, gate)` |
| `acceptance_baselines` | `id uuid` | `tenant_id` | `metric_name`、`numerator`、`denominator`、`observation_days`、`baseline_rate`、`measured_at`、`recorded_by_actor_id` | `(tenant_id, metric_name)` |

所有五张表均通过 `ALTER TABLE ... ENABLE ROW LEVEL SECURITY` 开启行级安全，并各自绑定一条 `*_tenant_isolation` 策略，使用 `qms_current_tenant()` 作为当前租户上下文进行 `USING` 与 `WITH CHECK` 双重限制。这保证了跨租户访问在数据库层面即被拦截，即使 API 层漏掉 `WHERE tenant_id = $1`，也不会越权。

`*identity_idx` 唯一索引构成了幂等保护：同一租户内同一门不能重复记录轮次、同一门内的同一缺陷不能重复登记、同一门内的同一签署项不能重复审批、每扇门只能被关闭一次。

`acceptance_rounds.evidence` 与 `verdict` 都以 `jsonb` 存储，便于保留原始证据快照与可复算的裁决结果。`accepted_...` 相关注释明确指出“这里没有数据会被删除”，符合质量追溯的审计诉求。

**章节来源**
- [20261205000011_acceptance_gates.sql:1-127](file://migrations/20261205000011_acceptance_gates.sql#L1-L127)

### 五种门：GateId

| Rust 枚举成员 | 字符串形式 | 门序号 | 说明 |
| --- | --- | --- | --- |
| `DataIngestion` | `DATA_INGESTION` | 1 | 数据接入：验证源头数据能正确进入系统 |
| `QualityExecution` | `QUALITY_EXECUTION` | 2 | 质量执行：运行中的质量检查通过 |
| `BusinessClosure` | `BUSINESS_CLOSURE` | 3 | 业务闭环：业务侧确认闭环 |
| `SecurityContinuity` | `SECURITY_CONTINUITY` | 4 | 安全连续性：数据安全与隔离持续有效 |
| `GoLiveSignOff` | `GO_LIVE_SIGNOFF` | 5 | 上线签署：客户要求负责人逐项批准 |

`GateId` 提供 `all()` 返回固定五个值、`as_str()` / `parse()` 双向转换、`number()` 输出人类可读的门序号。只有 `GoLiveSignOff` 在 `required_sign_off()` 中返回非空签署项集合，其他门的 `required_sign_off()` 为空数组。

**章节来源**
- [acceptance.rs（内核实现）:12-110](file://crates/qms-kernel/src/acceptance.rs#L12-L110)
- [acceptance.rs（API 路由）:38-70](file://crates/qms-api/src/routes/acceptance.rs#L38-L70)

### 七项签署：SignOffItem

| Rust 枚举成员 | 字符串形式 | 含义 |
| --- | --- | --- |
| `IntendedUse` | `INTENDED_USE` | 预期用途 |
| `ApplicableRegulations` | `APPLICABLE_REGULATIONS` | 适用法规 |
| `ValidationScope` | `VALIDATION_SCOPE` | 验证范围 |
| `OperatingSop` | `OPERATING_SOP` | 操作规程 |
| `FailureEscalation` | `FAILURE_ESCALATION` | 失败升级路径 |
| `RetentionPolicy` | `RETENTION_POLICY` | 数据保留策略 |
| `AcceptanceReport` | `ACCEPTANCE_REPORT` | 验收报告 |

`SignOffItem::all()` 固定返回上述七个值，`as_str()` / `parse()` 用于序列化与解析。`sign_off_blockers(record)` 会根据 `record.gate.required_sign_off()` 过滤掉已签署项，生成 `SIGNOFF_MISSING` 阻塞项——因此 Go-Live 门至少会有七个 `SIGNOFF_MISSING` 阻塞，直到全部签署完毕。

**章节来源**
- [acceptance.rs（内核实现）:112-160](file://crates/qms-kernel/src/acceptance.rs#L112-L160)
- [acceptance.rs（API 路由）:440-470](file://crates/qms-api/src/routes/acceptance.rs#L440-L470)

## 架构总览

```mermaid
sequenceDiagram
    participant Client as "调用方"
    participant API as "Axum 路由"
    participant Kernel as "内核 acceptance"
    participant DB as "PostgreSQL RLS"
    participant Audit as "审计表"

    Client->>API: POST /api/v1/acceptance/rounds
    API->>API: parse_body + req_i64(req, version...)
    API->>Kernel: evaluate_gate(GateRecord, last_failed_round)
    Kernel-->>API: GateVerdict(passed/blockers)
    API->>DB: BEGIN + INSERT rounds/defects
    DB-->>API: inserted row
    API->>Audit: append_audit("ACCEPTANCE_ROUND_RECORDED")
    API-->>Client: 201 + round_json
```

**图示来源**
- [acceptance.rs（API 路由）:250-400](file://crates/qms-api/src/routes/acceptance.rs#L250-L400)
- [acceptance.rs（内核实现）:270-370](file://crates/qms-kernel/src/acceptance.rs#L270-L370)

API 层只做两件事：用 `authorize(... Action::WriteRecord ...)` 做权限门控，并把原始负载交给内核 `evaluate_gate` 计算裁决。裁决结果与 `verdict_json` 一起写入 `acceptance_rounds`，从而形成“可复算的真相”——即便外部直接操作数据库，也无法让失败的轮次看起来像通过的。

**章节来源**
- [acceptance.rs（API 路由）:1-70](file://crates/qms-api/src/routes/acceptance.rs#L1-L70)
- [mod.rs（路由聚合与 ReqCtx）:1-120](file://crates/qms-api/src/routes/mod.rs#L1-L120)

## 详细组件分析

### 判定流程：evaluate_gate

`evaluate_gate(record, last_failed_round)` 是唯一裁决入口，其判定顺序为：

1. **必填元数据校验**：`version`、`environment`、`sample`、`owner` 任一为空（含空白字符）即生成对应 `*_MISSING` 阻塞。
2. **证据校验**：证据列表为空则 `NO_EVIDENCE`；每项证据若 `expected` 或 `actual` 为空，分别生成 `EXPECTED_MISSING` / `ACTUAL_MISSING`。
3. **差异解释校验**：当 `expected` 与 `actual` 均非空且两者不等时，若 `explanation` 或 `owner` 为空，则生成 `DIFFERENCE_UNEXPLAINED`。
4. **缺陷校验**：遍历所有缺陷。已 `resolved` 的直接跳过；`HIGH` 级别永久生成 `HighRiskDefectOpen{id}`（无论数据中是否标记 waived）；其余非 waived 缺陷生成 `DefectOpen{id}`。
5. **签署项校验**：附加 `sign_off_blockers(record)` 产生的 `SignOffMissing`。
6. **重验轮次校验**：若传入 `last_failed_round` 且本次 `round <= failed_round`，生成 `ReVerificationRequired{failed_round}`。

最终 `passed = blockers.is_empty()`，因此失败永远无法从外部标绿。

```mermaid
flowchart TD
    Start(["evaluate_gate(record, last_failed_round)"]) --> Meta["校验 version/environment/sample/owner"]
    Meta --> Evidence{"evidence 是否为空?"}
    Evidence -->|"是"| BlockNoEvidence["追加 NO_EVIDENCE"]
    Evidence -->|"否"| PerItem["逐项校验 expected/actual 与差异解释"]
    PerItem --> Defects["遍历缺陷"]
    BlockNoEvidence --> Defects
    Defects --> IsResolved{"已 resolved ?"}
    IsResolved -->|"是"| NextDefect["跳过该缺陷"]
    IsResolved -->|"否"| IsHigh{"severity == HIGH ?"}
    IsHigh -->|"是"| HighBlock["追加 HighRiskDefectOpen"]
    IsHigh -->|"否"| NotWaived{"waived ?"}
    NotWaived -->|"否"| DefectBlock["追加 DefectOpen"]
    NotWaived -->|"是"| NextDefect
    NextDefect --> Signoff["叠加 SignOffMissing 阻断项"]
    Signoff --> ReCheck{"是否存在 last_failed_round<br/>且 current round <= failed round ?"}
    ReCheck -->|"是"| ReVerify["追加 ReVerificationRequired"]
    ReCheck -->|"否"| Compute["passed = blockers 是否为空"]
    ReVerify --> Compute
    Compute --> End(["返回 GateVerdict"])
```

**图示来源**
- [acceptance.rs（内核实现）:270-370](file://crates/qms-kernel/src/acceptance.rs#L270-L370)

**章节来源**
- [acceptance.rs（内核实现）:270-370](file://crates/qms-kernel/src/acceptance.rs#L270-L370)
- [acceptance.rs（内核单元测试）:60-200](file://crates/qms-kernel/tests/acceptance.rs#L60-L200)

### GateVerdict 语义：passed / blockers / GateNumber

`GateVerdict` 包含 `gate`、`round`、`passed`、`blockers` 四个字段：

- `passed` 完全由 `blockers` 是否为空推导，不允许外部分支改写。
- `blockers` 是 `GateBlocker` 的有序列表，描述本轮未能通过的具体原因。
- `GateNumber` 由 `GateId::number()` 产生（1–5），对外暴露给客户阅读。

`verdict_json(verdict)` 输出 JSON 形状为 `{ gate, gate_number, round, passed, blockers[] }`，其中每个 `blocker` 是一个带 `code` 字段的对象，可能附带 `item`、`defect_ref`、`failed_round` 等上下文信息。

**章节来源**
- [acceptance.rs（内核实现）:240-270](file://crates/qms-kernel/src/acceptance.rs#L240-L270)
- [acceptance.rs（API 路由）:72-120](file://crates/qms-api/src/routes/acceptance.rs#L72-L120)

### 缺陷等级：DefectSeverity

| 枚举值 | 字符串 | 行为 |
| --- | --- | --- |
| `Low` | `LOW` | 可通过商业豁免关闭；豁免后不再阻塞门 |
| `Medium` | `MEDIUM` | 需人工解决，不得豁免 |
| `HIGH` | `HIGH` | 永不豁免；即使数据中标记 `waived` 仍生成 `HighRiskDefectOpen` |

`DefectSeverity::parse()` 是反向解析入口，API 层用它把数据库文本还原为类型，解析失败会返回内部错误。

**章节来源**
- [acceptance.rs（内核实现）:162-200](file://crates/qms-kernel/src/acceptance.rs#L162-L200)

### 豁免机制：WaiverError 与 waive_defect

`waive_defect(defect, reason, approver)` 的三条前置规则：

1. 高严重性缺陷返回 `HighRiskNotWaivable`——**高严重性缺陷不得豁免**，这条硬约束在内核函数里就断言，调用方无法绕过。
2. `reason.trim().is_empty()` 返回 `ReasonRequired`。
3. `approver.trim().is_empty()` 返回 `ApproverRequired`。

成功时返回新的 `Defect { waived: true, ..defect.clone() }`。API 层将这三种错误映射为具体错误码：`ACCEPTANCE_HIGH_RISK_NOT_WAIVABLE`、`ACCEPTANCE_WAIVER_REASON_REQUIRED`、`ACCEPTANCE_WAIVER_APPROVER_REQUIRED`。

需要强调的是，即使调用方在提交轮次时把缺陷数据写成 `waived: true`，内核在判定阶段对 `HIGH` 级别仍然强制产生 `HighRiskDefectOpen`，这是“深度防御”设计——数据不可信，必须由判定逻辑重新审视。

**章节来源**
- [acceptance.rs（内核实现）:242-295](file://crates/qms-kernel/src/acceptance.rs#L242-L295)
- [acceptance.rs（API 路由）:600-700](file://crates/qms-api/src/routes/acceptance.rs#L600-L700)
- [acceptance_gates.rs（集成测试）:280-420](file://crates/qms-api/tests/acceptance_gates.rs#L280-L420)

### 门阻塞因子：GateBlocker

| 变体 | 代码 | 携带上下文 | 触发条件 |
| --- | --- | --- | --- |
| `VersionMissing` | `ACCEPTANCE_VERSION_MISSING` | 无 | `version` 为空 |
| `EnvironmentMissing` | `ACCEPTANCE_ENVIRONMENT_MISSING` | 无 | `environment` 为空 |
| `SampleMissing` | `ACCEPTANCE_SAMPLE_MISSING` | 无 | `sample` 为空 |
| `OwnerMissing` | `ACCEPTANCE_OWNER_MISSING` | 无 | `owner` 为空 |
| `NoEvidence` | `ACCEPTANCE_NO_EVIDENCE` | 无 | 证据列表为空 |
| `ExpectedMissing { item }` | `ACCEPTANCE_EXPECTED_MISSING` | `item` | 某项证据的 `expected` 为空 |
| `ActualMissing { item }` | `ACCEPTANCE_ACTUAL_MISSING` | `item` | 某项证据的 `actual` 为空 |
| `DifferenceUnexplained { item }` | `ACCEPTANCE_DIFFERENCE_UNEXPLAINED` | `item` | 预期与实际不同但缺少 `explanation` 或 `owner` |
| `DefectOpen { id }` | `ACCEPTANCE_DEFECT_OPEN` | `defect_ref` | 低/中等缺陷未解决且未豁免 |
| `HighRiskDefectOpen { id }` | `ACCEPTANCE_HIGH_RISK_DEFECT_OPEN` | `defect_ref` | 高严重性缺陷未关闭 |
| `SignOffMissing { item }` | `ACCEPTANCE_SIGNOFF_MISSING` | `item` | Go-Live 门某签署项缺失 |
| `ReVerificationRequired { failed_round }` | `ACCEPTANCE_REVERIFICATION_REQUIRED` | `failed_round` | 本轮编号不大于上次失败轮次 |

所有 `code()` 输出以 `ACCEPTANCE_` 前缀开头，便于在审计日志与前端统一展示。`blocker_json(blocker)` 根据变体动态填充 `code` 及可选字段，随后由上层收集到 `verdict.blockers`。

**章节来源**
- [acceptance.rs（内核实现）:201-260](file://crates/qms-kernel/src/acceptance.rs#L201-L260)
- [acceptance.rs（API 路由）:42-90](file://crates/qms-api/src/routes/acceptance.rs#L42-L90)

### 基线度量改进声明：BaselineMetric 与 claim_improvement

`BaselineMetric` 表示一个度量项及其观测窗口：

| 字段 | 类型 | 是否可选 | 说明 |
| --- | --- | --- | --- |
| `name` | String | 否 | 度量名称，非空 |
| `numerator` | f64? | 是 | 分子，可为 null |
| `denominator` | f64? | 是 | 分母，必须为正有限数 |
| `observation_days` | i64? | 是 | 观察周期（天），必须大于 0 |
| `baseline_rate` | f64? | 是 | 基准率，必须为有限数 |

`claim_improvement(metric)` 的计算流程：

1. `denominator` 必须存在且为有限正数，否则返回 `DenominatorMissing`。
2. `observation_days` 必须大于 0，否则返回 `ObservationPeriodMissing`。
3. `baseline_rate` 必须为有限数，否则返回 `BaselineMissing`。
4. 计算 `current_rate = numerator / denominator`（分子缺省为 0）。
5. 返回 `ImprovementClaim { current_rate, baseline_rate, delta }`，其中 `delta = current_rate - baseline_rate`。

`claim_json` 把结果包装为三元组 `(permitted, blocker, claim)`：成功时 `improvement_claim_permitted = true`、`claim_blocker = null` 且给出 `claim` 对象；失败时 `permitted = false`、`claim_blocker` 为报错原因对象。

`acceptance_baselines` 表的 `ON CONFLICT (tenant_id, metric_name) DO UPDATE` 保证同度量名只有一条最新记录；更新时同时刷新 `measured_at` 和 `recorded_by_actor_id`。`POST` 返回创建时为 `201 CREATED`，覆写时为 `200 OK`。

**章节来源**
- [acceptance.rs（内核实现）:372-425](file://crates/qms-kernel/src/acceptance.rs#L372-L425)
- [acceptance.rs（API 路由）:930-1183](file://crates/qms-api/src/routes/acceptance.rs#L930-L1183)

### API 端点列表

| 方法 | 路径 | 鉴权动作 | 请求体 | 响应状态 | 说明 |
| --- | --- | --- | --- | --- | --- |
| `POST` | `/api/v1/acceptance/rounds` | `WriteRecord` + `GATE_OBJECT` | `gate`, `round`, `version`, `environment`, `sample`, `owner`, `evidence[]`, `defects[]`, `dry_run` | `201 Created` / `200 OK(dry_run)` | 记录一轮验证，自动重开旧缺陷 |
| `GET` | `/api/v1/acceptance/gates` | `Read` + `GATE_OBJECT` | 无 | `200 OK` | 五门状态汇总 + `production_release_permitted` |
| `GET` | `/api/v1/acceptance/gates/{gate}` | `Read` + `GATE_OBJECT` | 无 | `200 OK` | 单门详情、历轮、缺陷、签署、裁决 |
| `POST` | `/api/v1/acceptance/gates/{gate}/close` | `CloseRecord` + `GATE_OBJECT` | `dry_run` | `200 OK` / `409 Conflict` | 关闭一扇门 |
| `POST` | `/api/v1/acceptance/gates/{gate}/sign-off` | `Sign` + `SIGNOFF_OBJECT` | `item`, `statement`, `dry_run` | `201 Created` / `409 Conflict` | 签署 Go-Live 门单项 |
| `POST` | `/api/v1/acceptance/gates/{gate}/defects/{defect_ref}/resolve` | `WriteRecord` + `DEFECT_OBJECT` | `dry_run` | `200 OK` / `409 Conflict` | 解决一条缺陷 |
| `POST` | `/api/v1/acceptance/gates/{gate}/defects/{defect_ref}/waive` | `Sign` + `DEFECT_OBJECT` | `reason`, `approver`, `dry_run` | `200 OK` / `422 Unprocessable` | 豁免低风险缺陷 |
| `POST` | `/api/v1/acceptance/baselines` | `WriteRecord` + `BASELINE_OBJECT` | `metric_name`, `numerator?`, `denominator?`, `observation_days?`, `baseline_rate?`, `dry_run` | `201/200 OK` / `422` | 记录度量基线 |
| `GET` | `/api/v1/acceptance/baselines` | `Read` + `BASELINE_OBJECT` | 无 | `200 OK` | 列举全部基线 |

**章节来源**
- [acceptance.rs（API 路由）:250-400](file://crates/qms-api/src/routes/acceptance.rs#L250-L400)
- [acceptance.rs（API 路由）:550-750](file://crates/qms-api/src/routes/acceptance.rs#L550-L750)
- [acceptance.rs（API 路由）:750-1183](file://crates/qms-api/src/routes/acceptance.rs#L750-L1183)

#### 请求与响应模型约定

**轮次记录请求（`POST /acceptance/rounds`）**

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `gate` | string | 是 | 五个门之一 |
| `round` | integer | 是 | ≥ 1 |
| `version` | string | 是 | 版本文本 |
| `environment` | string | 是 | 环境名称 |
| `sample` | string | 是 | 样本引用 |
| `owner` | string | 是 | 责任人 |
| `evidence` | array of Evidence | 是 | 证据条目 |
| `defects` | array of Defect | 是 | 申报的缺陷，服务端强制置 `resolved=false, waived=false` |
| `dry_run` | boolean | 否 | 仅预览不落库 |

`Evidence` 模型包含 `item`、`expected`、`actual`、`explanation`、`owner`；`Defect` 模型包含 `id`、`severity`、`description`、`owner`、`resolved`、`waived`。

**轮次响应（round_json）**

`round_json` 产出 `{ id, gate, gate_number, round, version, environment, sample, owner, evidence, passed, blockers[], recorded_by_actor_id, created_at }`，dry_run 模式下额外附加 `"dry_run": true`。

**缺陷 JSON（defect_json）**

`defect_json` 产出 `{ id, gate, defect_ref, severity, description, owner, resolved, resolved_at, resolved_by_actor_id, waived, waived_at, waiver_reason, waiver_approver, created_at }`。`resolved` 与 `waived` 由对应的 `_at` 时间戳是否存在决定。

**裁决 JSON（verdict_json）**

`verdict_json` 产出 `{ gate, gate_number, round, passed, blockers[] }`。

**parse_gate 校验**

`parse_gate(raw)` 先 trim 再调用 `GateId::parse`，失败返回 `ACCEPTANCE_GATE_UNKNOWN` 并列出五个合法值，便于客户端纠错。

**章节来源**
- [acceptance.rs（API 路由）:38-120](file://crates/qms-api/src/routes/acceptance.rs#L38-L120)
- [acceptance.rs（API 路由）:250-400](file://crates/qms-api/src/routes/acceptance.rs#L250-L400)
- [acceptance.rs（API 路由）:120-210](file://crates/qms-api/src/routes/acceptance.rs#L120-L210)

### 轮次记录与重开逻辑

`record_round` 的关键业务语义：

- `round < 1` 直接返回 `ACCEPTATION_ROUND_INVALID`。
- 同一租户同一门同一轮次重复插入返回 `ACCEPTANCE_ROUND_EXISTS`。
- 同一个轮次内的缺陷 `id` 去重，重复返回 `ACCEPTATION_DEFECT_DUPLICATE`。
- 上报缺陷的服务端强制写入 `resolved: false, waived: false`，避免通过请求数据作弊。
- 写入时使用 `ON CONFLICT (tenant_id, gate, defect_ref) DO UPDATE`，不仅更新缺陷信息与责任人，还会**清空 `resolved_at` / `waivered_at` 并置 NULL**。这意味着后续轮次如果再次发现同一缺陷，它会被“重新打开”并清除原有豁免——这正是“失败轮次不得被静默标绿”的实现基础。
- 事务内调用 `last_failed_round` 并传给 `evaluate_gate`，得到 `ReVerificationRequired` 阻塞。
- dry_run 模式会在查询后立即 rollback 并附加 `dry_run: true`。

审计日志 `ACCEPTANCE_ROUND_RECORDED` 会记录 `gate`、`round`、`version`、`environment`、`sample`、`owner`、`passed`、`blockers`、`defects`、`evidence_items`。

**章节来源**
- [acceptance.rs（API 路由）:250-400](file://crates/qms-api/src/routes/acceptance.rs#L250-L400)
- [acceptance.rs（API 路由）:550-580](file://crates/qms-api/src/routes/acceptance.rs#L550-L580)

### 门关闭与 Go-Live 签署

`close_gate` 的流程：

1. 鉴权 `Action::CloseRecord` + `GATE_OBJECT`。
2. 加载 `gate_state` 并检查 `verdict.passed`，若不通过则 `ROLLBACK` 并返回 `409 Conflict` + `ACCEPTANCE_GATE_NOT_PASSED`，同时在错误详情中附带 `blockers`。
3. dry_run 返回预览 `{ closed: false, blockers }`。
4. 正常流程读取最新轮号 `closed_round`，插入 `acceptance_gate_closures`。由于唯一索引 `(tenant_id, gate)`，重复关闭返回 `ACCEPTANCE_GATE_ALREADY_CLOSED`。
5. 追加审计日志 `ACCEPTANCE_GATE_CLOSED`。

`sign_off` 的校验：

- 仅接受 `GoLiveSignOff`，否则 `ACCEPTANCE_SIGNOFF_NOT_APPLICABLE`。
- `item` 必须属于 `SignOffItem::all()`，否则 `ACCEPTANCE_SIGNOFF_ITEM_UNKNOWN`。
- `statement` 非空白，否则 `ACCEPTANCE_SIGNOFF_STATEMENT_REQUIRED`。
- 插入冲突（同一门同一项重复签署）返回 `ACCEPTANCE_SIGNOFF_EXISTS`。

**章节来源**
- [acceptance.rs（API 路由）:750-930](file://crates/qms-api/src/routes/acceptance.rs#L750-L930)

### 五张表数据结构图

```mermaid
erDiagram
    TENANTS {
        uuid id PK
    }

    ACCEPTANCE_ROUNDS {
        uuid id PK
        uuid tenant_id FK
        text gate
        bigint round_no
        text version_text
        text environment
        text sample_ref
        text owner_name
        jsonb evidence
        boolean passed
        jsonb verdict
        uuid recorded_by_actor_id
        timestamptz created_at
    }

    ACCEPTANCE_DEFECTS {
        uuid id PK
        uuid tenant_id FK
        text gate
        text defect_ref
        text severity
        text description
        text owner_name
        timestamptz resolved_at
        uuid resolved_by_actor_id
        timestamptz waived_at
        text waiver_reason
        text waiver_approver
        uuid created_by_actor_id
        timestamptz created_at
    }

    ACCEPTANCE_SIGN_OFFS {
        uuid id PK
        uuid tenant_id FK
        text gate
        text item
        text statement
        uuid approved_by_actor_id
        timestamptz approved_at
    }

    ACCEPTANCE_GATE_CLOSURES {
        uuid id PK
        uuid tenant_id FK
        text gate
        bigint round_no
        uuid closed_by_actor_id
        timestamptz closed_at
    }

    ACCEPTANCE_BASELINES {
        uuid id PK
        uuid tenant_id FK
        text metric_name
        double precision numerator
        double precision denominator
        bigint observation_days
        double precision baseline_rate
        timestamptz measured_at
        uuid recorded_by_actor_id
    }

    TENANTS ||--o{ ACCEPTANCE_ROUNDS : "tenant_isolation"
    TENANTS ||--o{ ACCEPTANCE_DEFECTS : "tenant_isolation"
    TENANTS ||--o{ ACCEPTANCE_SIGN_OFFS : "tenant_isolation"
    TENANTS ||--o{ ACCEPTANCE_GATE_CLOSURES : "tenant_isolation"
    TENANTS ||--o{ ACCEPTANCE_BASELINES : "tenant_isolation"
```

**图示来源**
- [20261205000011_acceptance_gates.sql:1-127](file://migrations/20261205000011_acceptance_gates.sql#L1-L127)

## 依赖关系分析

```mermaid
graph LR
    subgraph "API 路由"
        AcceptanceRoutes["routes/acceptance.rs"]
        RouteMod["routes/mod.rs<br/>ReqCtx / AuthorizeExt"]
        DeliveryRoutes["routes/delivery.rs"]
    end

    subgraph "内核逻辑"
        KernelAcceptance["kernel/acceptance.rs"]
        KernelGate["kernel/gate.rs<br/>Action/Actor/Gate"]
        KernelClosure["kernel/closure.rs"]
    end

    subgraph "基础设施"
        DBModule["db.rs<br/>append_audit begin_tenant Tx"]
        ErrorModule["error.rs<br/>ApiError ApiResult"]
        StateModule["state.rs AppState pool"]
        StorageModule["storage.rs"]
    end

    subgraph "外部消费"
        EndToEnd["apps/web/e2e/acceptance-gates.spec.ts"]
        ApiTests["tests/acceptance_gates.rs"]
        KernelTests["kernel/tests/acceptance.rs"]
    end

    AcceptanceRoutes --> KernelAcceptance
    AcceptanceRoutes --> KernelGate
    AcceptanceRoutes --> RouteMod
    AcceptanceRoutes --> DBModule
    AcceptanceRoutes --> ErrorModule
    AcceptanceRoutes --> StateModule
    DeliveryRoutes --> AcceptanceRoutes
    KernelAcceptance --> KernelGate
    KernelAcceptance --> KernelClosure
    RouteMod --> DBModule
    EndToEnd --> AcceptanceRoutes
    ApiTests --> AcceptanceRoutes
    KernelTests --> KernelAcceptance
```

**图示来源**
- [acceptance.rs（API 路由）:1-70](file://crates/qms-api/src/routes/acceptance.rs#L1-L70)
- [acceptance.rs（内核实现）:1-40](file://crates/qms-kernel/src/acceptance.rs#L1-L40)
- [mod.rs（路由聚合与 ReqCtx）:1-120](file://crates/qms-api/src/routes/mod.rs#L1-L120)
- [delivery.rs（交付包）:1-40](file://crates/qms-api/src/routes/delivery.rs#L1-L40)

### 与交付包（Delivery Package）的集成

交付包接口定义在 `delivery.rs` 中，负责把源码映射、测试证据、对账报表、操作规程、报警责任人、数据出口方式六大工件汇编起来，并由内核 `assess` 判断是否允许交付。验收门禁与它的耦合点在于：交付包在汇编时会读取平台实际持有的数据，任何未被解释的差异或缺少责任人的情形都会被视作缺口。验收门禁确保了这些缺口不会被“技术上看起来通过了”所掩盖——因为只有通过全部五道门，`production_release_permitted` 才会放行，而交付包的评估也依赖于同样的可信数据来源。

**章节来源**
- [delivery.rs（交付包）:1-40](file://crates/qms-api/src/routes/delivery.rs#L1-L40)

### 与同步对账（Sync Reconciliation）的集成

同步模块负责源系统数据的拉取、去重与一致性校验，其状态（如 `source_sync_runs`、`sync_import_checkpoint`）与验收门禁共享 `tenant_id` 隔离。验收门禁在记录轮次时会把“样本引用”（`sample_ref`）与“证据”（`evidence`）固化下来，而同步对账的状态正是构成这些证据的事实来源。`acceptance_defects` 中的 `resolved_at` / `waiver_reason` / `waiver_approver` 也为同步问题提供了归因追踪链。

**章节来源**
- [20261205000011_acceptance_gates.sql:40-100](file://migrations/20261205000011_acceptance_gates.sql#L40-L100)

### 与对象记录（Object Records）的集成

API 层的每个动作都通过 `append_audit(...).object(OBJECT_TYPE, object_id)` 关联到统一的对象记录体系。验收门禁使用的对象类型常量包括 `GATE_OBJECT = "ACCEPTANCE_GATE"`、`ROUND_OBJECT = "ACCEPTANCE_ROUND"`、`DEFECT_OBJECT = "ACCEPTANCE_DEFECT"`、`SIGNOFF_OBJECT = "ACCEPTANCE_SIGNOFF"`、`BASELINE_OBJECT = "ACCEPTANCE_BASELINE"`。这使得审计轨迹可以按对象维度回溯，也与平台其它能力（如保留策略、回收命令）共用同一记录骨架。

**章节来源**
- [acceptance.rs（API 路由）:20-30](file://crates/qms-api/src/routes/acceptance.rs#L20-L30)
- [acceptance.rs（API 路由）:550-580](file://crates/qms-api/src/routes/acceptance.rs#L550-L580)

### 与事件工作流（Event Workflows）的集成

`events` 路由与工作流状态机共同驱动事件的流转，而验收门禁的输出（特别是 `acceptance_gate_closures` 的 `closed_round`、`closed_by_actor_id`、`closed_at`）是事件流结束条件的上游依赖。`list_gates` 返回的 `production_release_permitted` 正是整个事件工作流能否推进到“生产发布”状态的判据——只要任意一门未关，该值为 `false`，下游的事件分支应拒绝继续。

**章节来源**
- [acceptance.rs（API 路由）:580-640](file://crates/qms-api/src/routes/acceptance.rs#L580-L640)

## 性能考量

- **判定开销极低**：`evaluate_gate` 是一次线性扫描，复杂度为 O(E + D)，E 为证据条目数、D 为缺陷条数，通常都在个位数规模。
- **单次事务完成**：`record_round` 在单个事务内依次写入缺陷、读取现状、计算裁决、写入轮次，避免了中间状态不一致。
- **索引友好**：所有读取查询都带 `tenant_id` 与 `gate` 谓词，配合 `*identity_idx` 与 `round_no` 排序，可命中 B-Tree 索引；`last_failed_round` 走 `max(round_no) WHERE passed = false`，在小表上表现良好。
- **JSONB 读写代价**：`evidence` 与 `verdict` 均以 `jsonb` 存储，每次插入都需要序列化，但数量极小，不构成瓶颈。
- **RLS 开销**：每条语句都额外经过 `qms_current_tenant()` 比较，开销微乎其微，换来的是数据库级租户隔离保障。

[本节为通用性能指导，无需特定文件引用]

## 故障排查指南

### 常见错误码与定位路径

| 错误码 | HTTP 状态 | 触发位置 | 排查方向 |
| --- | --- | --- | --- |
| `ACCEPTANCE_GATE_UNKNOWN` | 422 | `parse_gate` | `gate` 不在五个门列表中 |
| `ACCEPTATION_ROUND_INVALID` | 422 | `record_round` | `round` < 1 |
| `ACCEPTATION_ROUND_EXISTS` | 409 | `record_round` | 同一租户/门/轮次重复记录 |
| `ACCEPTATION_DEFECT_DUPLICATE` | 422 | `record_round` | 同一轮次内缺陷 `id` 重复 |
| `ACCEPTATION_GATE_NOT_PASSED` | 409 | `close_gate` | 门仍有 blockers，查看响应 `details.blockers` |
| `ACCEPTATION_GATE_ALREADY_CLOSED` | 409 | `close_gate` | 该门已关闭 |
| `ACCEPTATION_DEFECT_NOT_FOUND` | 404 | `resolve_defect` / `waive_defect` | 该租户下不存在此缺陷 |
| `ACCEPTATION_DEFECT_ALREADY_RESOLVED` | 409 | `resolve_defect` / `waive_defect` | 缺陷已解决 |
| `ACCEPTATION_HIGH_RISK_NOT_WAIVABLE` | 422 | `waive_defect_endpoint` | 高严重性缺陷不可豁免 |
| `ACCEPTATION_WAIVER_REASON_REQUIRED` | 422 | `waive_defect_endpoint` | 豁免理由为空 |
| `ACCEPTATION_WAIVER_APPROVER_REQUIRED` | 422 | `waive_defect_endpoint` | 豁免批准人为空 |
| `ACCEPTATION_SIGNOFF_NOT_APPLICABLE` | 422 | `sign_off` | 只对 Go-Live 门开放 |
| `ACCEPTATION_SIGNOFF_ITEM_UNKNOWN` | 422 | `sign_off` | `item` 不属于七个签署项 |
| `ACCEPTATION_SIGNOFF_STATEMENT_REQUIRED` | 422 | `sign_off` | 签署声明为空 |
| `ACCEPTATION_SIGNOFF_EXISTS` | 409 | `sign_off` | 同一门同一项重复签署 |
| `ACCEPTATION_METRIC_NAME_REQUIRED` | 422 | `record_baseline` | 度量名为空 |

### 常见问题诊断树

```mermaid
flowchart TD
    Start(["门无法关闭"]) --> CheckPassed{"verdict.passed 是否为 false ?"}
    CheckPassed -->|"是"| ReadBlockers["读取 details.blockers 逐个处理"]
    CheckPassed -->|"否"| CheckClosed{"是否已关闭 ?"}
    CheckClosed -->|"是"| AlreadyClosed["返回 ACCEPTATION_GATE_ALREADY_CLOSED"]
    CheckClosed -->|"否"| CloseOK["关闭成功"]

    ReadBlockers --> BlockType{"阻塞类型 ?"}
    BlockType -->|"VERSION/ENVIRONMENT/SAMPLE/OWNER"| FixMeta["补全版本/环境/样本/负责人"]
    BlockType -->|"NO_EVIDENCE"| AddEvidence["补充预期与实测证据"]
    BlockType -->|"EXPECTED/ACTUAL_MISSING"| AddField["补齐 missing field"]
    BlockType -->|"DIFFERENCE_UNEXPLAINED"| Explain["填写 explanation 与 owner"]
    BlockType -->|"DEFECT_OPEN/HighRiskDefectOpen"| ResolveDefect["resolve 或 waive 缺陷"]
    BlockType -->|"SIGNOFF_MISSING"| SignOff["对 Go-Live 门逐项 sign-off"]
    BlockType -->|"ReVerificationRequired"| NewRound["提交更高 round_no 的轮次"]

    FixMeta --> ReEvaluate["重新提交轮次并重评"]
    AddEvidence --> ReEvaluate
    AddField --> ReEvaluate
    Explain --> ReEvaluate
    ResolveDefect --> ReEvaluate
    SignOff --> ReEvaluate
    NewRound --> ReEvaluate
    ReEvaluate --> Done(["门关闭"])
```

**图示来源**
- [acceptance.rs（API 路由）:550-750](file://crates/qms-api/src/routes/acceptance.rs#L550-L750)
- [acceptance.rs（内核实现）:270-370](file://crates/qms-kernel/src/acceptance.rs#L270-L370)

### 排查建议清单

1. **先查 `GET /acceptance/gates/{gate}` 的 `verdict.blockers`**，不要只看 `passed`。
2. **注意 `last_failed_round`**：如果存在 `ACCEPTATION_REVERIFICATION_REQUIRED`，必须先提交更高级别的轮次，仅解决缺陷或签署不够。
3. **区分 resolve 与 waive**：`resolve` 不改变轮次历史，不会消除 `ReVerificationRequired`；`waive` 只对低严重性有效，且必须有理由与批准人。
4. **高严重性缺陷无法豁免**：这是内核硬编码，任何绕过尝试都会在 `evaluate_gate` 处被拦截。
5. **Go-Live 门的签署与技术证据是两条独立轨道**：即使有满额技术证据，只要未完成七项签署，或仍未重新过一遍认证轮次，门仍是关闭状态。
6. **确认租户隔离**：同一门在不同租户下的数据完全隔离；若另一租户看到 `latest_round` 为 `null` 且出现 `ACCEPTATION_NO_EVIDENCE`，属于预期行为。
7. **dry_run 模式不写库**：调用后 `GET` 应看到 `latest_round` 仍为 `null`，这是验证请求格式是否正确的手段。
8. **审计追踪**：每个动作都写入审计表（`ACCEPTATION_ROUND_RECORDED`、`ACCEPTATION_DEFECT_RESOLVED`、`ACCEPTATION_GATE_CLOSED`、`ACCEPTATION_DEFECT_WAIVED`、`ACCEPTATION_SIGNOFF_RECORDED`、`ACCEPTATION_BASELINE_RECORDED`），可通过审计端点复核。

**章节来源**
- [acceptance_gates.rs（集成测试）:1-200](file://crates/qms-api/tests/acceptance_gates.rs#L1-L200)
- [acceptance_gates.rs（集成测试）:200-658](file://crates/qms-api/tests/acceptance_gates.rs#L200-L658)
- [acceptance_gates.rs（集成测试）:620-758](file://crates/qms-api/tests/acceptance_gates.rs#L620-L758)

## 结论

验收门禁是一套“数据即证据、判定不可篡改”的强控制面。五张表围绕 `tenant_id` 做了数据库级 RLS 隔离，`acceptance_defects` 与 `acceptance_gate_closures` 的唯一索引保证了幂等，`verify verdict` 与 `last_failed_round` 共同锁死了“失败不得静默标绿、失败后必须更高轮次才能关闭”两条铁律。`evaluate_gate` 把十类 `GateBlocker` 集中收敛为一个布尔 `passed`，使得 `close_gate` 与 `list_gates.production_release_permitted` 的判断极其简单可靠。

`GateId` 的五门与 `SignOffItem` 的七项形成了清晰的准入契约：前四门靠技术证据与缺陷解决，第五门必须落到客户的书面批准上，而这份批准绝不能被“技术证据看起来不错”所替代。`waive_defect` 对 `HIGH` 级别的拒绝、以及 `evaluate_gate` 对高严重性缺陷的二次兜底，构成了双保险。

在生产发布场景，五门全闭是业务硬性约束。排查时应优先从 `blockers` 入手，按“必填元数据 → 证据 → 差异解释 → 缺陷 → 签署 → 重验轮次”的顺序逐一消解，并确保审计日志与对象记录链路完整。这套设计把合规承诺固化为代码与数据库约束，而非流程提醒，从而显著降低了生产发布的合规风险。

[本节为总结性内容，无需特定文件引用]