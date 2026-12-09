# 召回数量平衡与时钟快照、保留规则与处置（Recall / RecallClocks / Retention）

<cite>
**本文引用的文件**   
- [recall.rs](file://crates/qms-kernel/src/recall.rs)
- [recall_clocks.rs](file://crates/qms-kernel/src/recall_clocks.rs)
- [retention.rs](file://crates/qms-kernel/src/retention.rs)
- [quality.rs](file://crates/qms-api/src/routes/quality.rs)
- [recalls.rs](file://crates/qms-api/src/routes/recalls.rs)
- [retention.rs](file://crates/qms-api/src/routes/retention.rs)
- [lib.rs](file://crates/qms-api/src/lib.rs)
- [openapi.rs](file://crates/qms-api/src/openapi.rs)
- [recall_clocks.rs](file://crates/qms-kernel/tests/recall_clocks.rs)
- [retention.rs](file://crates/qms-kernel/tests/retention.rs)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考虑](#性能考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 引言

本专题文档聚焦 `qms-kernel` 中的三个质量控制模块：

| 模块 | 职责边界 | 关键函数 | 主要 API |
|---|---|---|---|
| 召回 | 校验批次数量是否互斥且与受影响总量平衡，并允许受控的类别迁移 | `check_balance`、`category_totals`、`allowed_transition`、`validate_lot_transition` | `/recalls/{id}/quantities` |
| 法定召回时钟 | 以纯函数方式计算各召回级别的开始窗口、完成截止、进度报告和公告义务 | `assess`、`may_claim_no_public_notice`、`RecallLevel` | `/recalls/{id}/statutory` |
| 保留规则 | 按记录版本、产品和实体选取最长适用规则，结合法律保全和调查硬阻塞判断可处置性 | `evaluate`、`days_in_month`、`shift` | `/retention/rules`、`/retention/objects/{type}/{id}` |

三者共同构成合规处置闭环：先确认召回数量对账正确，再通过法定时钟判断监管里程碑，最后由保留规则决定是否允许删除或转移物理资产。召回部分只负责“数量和状态迁移是否合法”，时钟部分只负责“里程碑是否逾期”，保留部分只负责“事实记录能否安全清除”。

## 项目结构

```mermaid
graph TB
    subgraph "API 路由层"
        Quality["quality.rs<br/>召回与法定里程碑路由"]
        RetentionRoute["retention.rs<br/>保留规则与对象路由"]
        RouteLib["lib.rs<br/>路由注册"]
        OpenAPI["openapi.rs<br/>OpenAPI 定义"]
    end

    subgraph "内核业务逻辑"
        Recall["recall.rs<br/>数量平衡与批次迁移"]
        Clock["recall_clocks.rs<br/>法定时钟评估"]
        RetentionKernel["retention.rs<br/>保留规则与处置决策"]
    end

    subgraph "持久化"
        RecallTable["recalls 表"]
        StatutoryTable["recall_statutory 扩展字段"]
        RetentionRuleTable["retention_rules 表"]
        RecordTables["object_records 与 source_records"]
    end

    RouteLib --> Quality
    RouteLib --> RetentionRoute
    Quality --> Recall
    Quality --> Clock
    RetentionRoute --> RetentionKernel
    RetentionRoute --> RecordTables
    Quality --> RecallTable
    Quality --> StatutoryTable
    OpenAPI --> RouteLib
    RetentionKernel --> RetentionRuleTable
```

**图表来源** 
- [lib.rs:132-136](file://crates/qms-api/src/lib.rs#L132-L136)
- [quality.rs:44-167](file://crates/qms-api/src/routes/quality.rs#L44-L167)
- [retention.rs:1-40](file://crates/qms-api/src/routes/retention.rs#L1-L40)
- [openapi.rs:320-336](file://crates/qms-api/src/openapi.rs#L320-L336)

## 核心组件

召回模块维护五类互斥库存位置、批次归属、差异解释以及类别迁移契约；法定召回模块把监管时间窗抽象为级别常量与纯函数评估；保留模块则以版本化规则加硬阻塞实现“失败即关闭”的数据保留策略。

### 召回核心类型

| 类型 | 语义 | 重要成员或行为 |
|---|---|---|
| `QuantityCategory` | 五类互斥召回分类 | `ALL`、`as_str`、`parse` |
| `LotAllocation` | 单个批次的类别归属 | `lot_ref`、`quantity`、`unit`、`category` |
| `Explanation` | 差异说明 | `difference`、`reason`、`named_owner` |
| `QuantityBalance` | 对账结果 | `affected`、`unit`、`categories`、`difference` |
| `LotTransition` | 经校验的迁移 | `from`、`to`、`quantity` |
| `RecallError` | 拒绝原因 | `code()`、`message()` |

**本节来源** 
- [recall.rs:20-140](file://crates/qms-kernel/src/recall.rs#L20-L140)

### 法定时钟核心类型

| 类型 | 语义 | 重要成员或行为 |
|---|---|---|
| `RecallLevel` | Level 1、2、3 三类召回 | `start_hours`、`completion_days`、`progress_report_days`、`may_exempt_progress_reports` |
| `StatutoryMilestones` | 已收集的里程碑事实 | 全部可选时间点及通知、免责声明 |
| `ClockFinding` | 单次发现项 | `code`、`message`、`deadline`、`overdue` |
| `ClockAssessment` | 一次评估结果 | `has`、`codes`、`is_overdue`、`public_notice_required` |
| `may_claim_no_public_notice` | 公共通知豁免条件 | 消费者销售为零、通知充分且未失败 |

**本节来源** 
- [recall_clocks.rs:15-115](file://crates/qms-kernel/src/recall_clocks.rs#L15-L115)
- [recall_clocks.rs:115-150](file://crates/qms-kernel/src/recall_clocks.rs#L115-L150)
- [recall_clocks.rs:200-297](file://crates/qms-kernel/src/recall_clocks.rs#L200-L297)

### 保留核心类型

| 类型 | 语义 | 重要成员或行为 |
|---|---|---|
| `RetentionRule` | 一条版本化保留要求 | `applies_to`、`scope_key`、`declares_a_requirement` |
| `RecordFacts` | 待评估记录的只读事实 | 由 API 从记录加载 |
| `AppliedRule` | 实际生效的一条规则 | `regulation_ref`、`version`、`retain_until` |
| `RetentionDecision` | 最终处置决策 | `retain_until`、`disposable`、`blockers`、`applied_rules` |
| `RetentionBlocker` | 阻止处置的原因 | 全量变体及 `code()`、`message()` |

**本节来源** 
- [retention.rs:15-115](file://crates/qms-kernel/src/retention.rs#L15-L115)
- [retention.rs:115-200](file://crates/qms-kernel/src/retention.rs#L115-L200)

## 架构总览

```mermaid
sequenceDiagram
    participant Client as "调用方"
    participant Quantities as "POST /recalls/:id/quantities"
    recall_mod as "recall.check_balance"
    retention_route as "POST /retention/objects/:type/:id"
    retention_mod as "retention.evaluate"
    database as "数据库"

    Client->>Quantities: "提交受影响数量、批次分配与差异解释"
    Quantities->>recall_mod: "单位一致性、互斥分类与总量平衡校验"
    recall_mod-->>Quantities: "QuantityBalance 或 RecallError"
    Note over Quantities,recall_mod: "BALANCE_NOT_MET 用于数量不对账<br/>EXPLANATION_MISMATCH 用于差异之和与差值不一致"

    Client->>retention_route: "查询对象保留状态"
    retention_route->>database: "读取 object_record 或 source_record"
    database-->>retention_route: "记录类别、货架期与时间戳"
    retention_route->>retention_mod: "传入只读 RecordFacts 与可用规则"
    retention_mod-->>retention_route: "RetentionDecision"
    retention_route-->>Client: "retain_until、blockers、applied_rules"
```

**图表来源** 
- [quality.rs:1444-1530](file://crates/qms-api/src/routes/quality.rs#L1444-L1530)
- [retention.rs:120-210](file://crates/qms-api/src/routes/retention.rs#L120-L210)
- [recall.rs:240-347](file://crates/qms-kernel/src/recall.rs#L240-L347)
- [retention.rs:200-270](file://crates/qms-kernel/src/retention.rs#L200-L270)

## 详细组件分析

### 召回数量平衡

召回的核心约束是“受影响总数等于各类别之和，且同一批次只能属于一个类别”。

#### 类别五分类

| 枚举值 | 序列化名 | 典型含义 |
|---|---|---|
| `InventoryHeld` | `INVENTORY_HELD` | 仍在仓库或现场被管控 |
| `RecoveredPendingDisposal` | `RECOVERED_PENDING_DISPOSAL` | 已回收但尚未销毁 |
| `Disposed` | `DISPOSED` | 已完成处置 |
| `InTransitControlled` | `IN_TRANSIT_CONTROLLED` | 在途且处于受控流转 |
| `Unrecovered` | `UNRECOVERED` | 已确认为无法收回 |

`QuantityCategory::ALL` 提供完整集合，`as_str` 面向网络传输，`parse` 面向外部输入。五者共同构成 `check_balance` 中初始化为零的 totals 基线。

**本节来源** 
- [recall.rs:22-60](file://crates/qms-kernel/src/recall.rs#L22-L60)

#### 迁移图

`disposed` 是终态，没有任何出边；其余允许迁移如下：

```mermaid
stateDiagram-v2
    [*] --> INVENTORY_HELD : "起始持有"
    INVENTORY_HELD --> RECOVERED_PENDING_DISPOSAL : "回收进入待处置"
    INVENTORY_HELD --> DISPOSED : "直接销毁"
    RECOVERED_PENDING_DISPOSAL --> DISPOSED : "执行销毁"
    IN_TRANSIT_CONTROLLED --> INVENTORY_HELD : "到货清点"
    IN_TRANSIT_CONTROLLED --> RECOVERED_PENDING_DISPOSAL : "接收后转待处置"
    UNRECOVERED --> INVENTORY_HELD : "后续追索入库"
    UNRECOVERED --> RECOVERED_PENDING_DISPOSAL : "追回"
    UNRECOVERED --> IN_TRANSIT_CONTROLLED : "改判在途受控"
    DISPOSED --> [*]
    note right of DISPOSED : "终态，不可再迁移"
```

**图表来源** 
- [recall.rs:201-220](file://crates/qms-kernel/src/recall.rs#L201-L220)

#### 重复批次与负数量校验

`category_totals` 首先用 `seen` 向量检测重复 `lot_ref`，随后检查 `quantity < 0`，再把数量累加进每个分类的 BTreeMap。即使某个分类没有批次，也会保留零值，因此返回给调用方的 `categories` 是完整五分类视图。

**本节来源** 
- [recall.rs:222-255](file://crates/qms-kernel/src/recall.rs#L222-L255)

#### 对账主流程

```mermaid
flowchart TD
    Start["接收 affected、unit、allocations、explanations"] --> EmptyCheck{" allocations 是否为空"}
    EmptyCheck -->|是| ErrorEmpty["返回 EMPTY_ALLOCATIONS"]
    EmptyCheck -->|否| AffectedNegative{"affected 是否为负"}
    AffectedNegative -->|是| NegativeAffected["返回针对 &lt;affected&gt; 的负数量错误"]
    AffectedNegative -->|否| UnitCheck["逐一检查 allocation.unit 与 unit"]
    UnitCheck --> UnitOk{"单位一致"}
    UnitOk -->|否| UnitError["返回单元不匹配错误"]
    UnitOk --> Totals["category_totals 去重并汇总"]
    Totals --> Diff{"affected 与累计 allocated 之差"}
    Diff -->|等于零| Balanced["返回成功 QuantityBalance"]
    Diff -->|不为零且有解释| SumExplanations["累加 explanation.difference"]
    SumExplanations --> ExplainMatch{"解释总和是否等于差值"}
    ExplainMatch -->|否| ExplainMismatch["返回 EXPLANATION_MISMATCH"]
    ExplainMatch -->|是| Balanced
    Diff -->|不为零且无解释| BalanceNotMet["返回 BALANCE_NOT_MET"]
```

**图表来源** 
- [recall.rs:257-310](file://crates/qms-kernel/src/recall.rs#L257-L310)

`BALANCE_NOT_MET` 表示受影响数量与分类合计根本未对上；`EXPLANATION_MISMATCH` 表示已经提供了差异解释，但解释项的 `difference` 之和与真实差值不一致。后者发生在“用户确实试图解释差额，却写错了数字”的场景。

**本节来源** 
- [recall.rs:257-310](file://crates/qms-kernel/src/recall.rs#L257-L310)

#### 批次迁移校验

`validate_lot_transition` 按以下顺序阻止重复计数：

1. `existing.lot_ref != proposed.lot_ref` → `UnknownLot`。
2. 类别发生迁移且不在 `allowed_transition` 中 → `IllegalCategoryTransition`。
3. `existing.quantity != proposed.quantity` → `LotQuantityMismatch`。

迁移过程中批次数量不变，因此变化体现在 `from` 与 `to` 两个位置，而非重新计数，从而避免同一物理批次同时计入两个类别。

**本节来源** 
- [recall.rs:312-347](file://crates/qms-kernel/src/recall.rs#L312-L347)

#### 召回错误码

| 错误变体 | `code()` | 使用场景 |
|---|---|---|
| `EmptyAllocations` | `RECALL_NO_ALLOCATIONS` | 提交空分配列表 |
| `DuplicateLot` | `RECALL_DUPLICATE_LOT` | 同一 `lot_ref` 出现在多个分类或重复项 |
| `UnitMismatch` | `RECALL_UNIT_MISMATCH` | `allocation.unit` 与召回主单位不一致 |
| `NegativeQuantity` | `RECALL_NEGATIVE_QUANTITY` | 批次数量为负或 `affected` 为负 |
| `BalanceNotMet` | `RECALL_BALANCE_NOT_MET` | 数量不平衡且无有效解释 |
| `ExplanationMismatch` | `RECALL_EXPLANATION_MISMATCH` | 解释项 sum 与差值不相等 |
| `EmptyExplanationReason` | `RECALL_EXPLANATION_REASON_REQUIRED` | 解释缺少 reason |
| `EmptyExplanationOwner` | `RECALL_EXPLANATION_OWNER_REQUIRED` | 解释缺少 named_owner |
| `LotQuantityMismatch` | `RECALL_LOT_QUANTITY_MISMATCH` | 迁移时批次数量发生变化 |
| `IllegalCategoryTransition` | `RECALL_ILLEGAL_CATEGORY_TRANSITION` | 类别迁移超出允许图 |
| `UnknownLot` | `RECALL_UNKNOWN_LOT` | 迁移批次不属于该召回 |

**本节来源** 
- [recall.rs:120-195](file://crates/qms-kernel/src/recall.rs#L120-L195)

### 法定召回时钟

#### 级别常数

| 级别 | 开始小时 | 完成天数 | 进度报告间隔天数 | 可豁免进度报告 |
|---|---|---|---|---|
| Level 1 | 24 | 10 | 1 | 否 |
| Level 2 | 36 | 20 | 5 | 是 |
| Level 3 | 48 | 30 | 10 | 是 |

`may_exempt_progress_reports` 仅禁止 Level 1 申请豁免；Level 2 和 Level 3 可在提交前声明豁免，但仍需在 `assess` 中验证其合法性。

**本节来源** 
- [recall_clocks.rs:15-95](file://crates/qms-kernel/src/recall_clocks.rs#L15-L95)

#### 公共通知豁免

豁免公共通知必须同时满足三项事实：

- `sold_to_consumers == Some(false)`
- `notification_sufficient == Some(true)`
- `notification_failed_at.is_none()`

任一缺失或为假都会使 `may_claim_no_public_notice` 返回假，并让 `assess` 生成 `PUBLIC_NOTICE_REQUIRED`。

**本节来源** 
- [recall_clocks.rs:116-145](file://crates/qms-kernel/src/recall_clocks.rs#L116-L145)
- [recall_clocks.rs:280-297](file://crates/qms-kernel/src/recall_clocks.rs#L280-L297)

#### 发现项与查询用法

`assess` 返回 `ClockAssessment`，其中包含一组 `ClockFinding`。常用查询方法如下：

- `codes()`：提取所有发现代码。
- `has("CODE")`：判断是否存在指定发现。
- `is_overdue()`：只要存在任意 `overdue = true` 的发现就返回真。
- `public_notice_required`：标识是否需要公共通知。

```mermaid
classDiagram
    class RecallLevel {
        +ALL()
        +as_str()
        +parse(value)
        +start_hours()
        +completion_days()
        +progress_report_days()
        +may_exempt_progress_reports()
    }

    class StatutoryMilestones {
        +risk_known_at
        +started_at
        +plan_reported_at
        +completed_at
        +summary_reported_at
        +last_progress_report_at
        +progress_report_exempt
        +extension_regulator_ref
        +extension_until
        +sold_to_consumers
        +notification_sufficient
        +notification_failed_at
    }

    class ClockFinding {
        +code
        +message
        +deadline
        +overdue
    }

    class ClockAssessment {
        +findings
        +public_notice_required
        +codes()
        +has(code)
        +is_overdue()
    }

    ClockAssessment --> ClockFinding : "包含"
```

**图表来源** 
- [recall_clocks.rs:15-115](file://crates/qms-kernel/src/recall_clocks.rs#L15-L115)

#### 评估规则

```mermaid
flowchart TD
    Assess["assess(level, milestones, now)"] --> RiskWindow{"是否记录风险发现时间"}
    RiskWindow -->|是| StartDeadline["开始截止时间 = risk_known_at + start_hours"]
    StartDeadline --> Started{"started_at 是否在截止前"}
    Started -->|迟于截止| StartOverdue["START_OVERDUE"]
    Started -->|按时| NoStartFinding["不产生开始超期"]
    Started -->|未开始且 now > deadline| StartOverdue
    Started -->|未开始且仍在窗口| StartPending["START_PENDING"]

    RiskWindow -->|否| PlanReported{"是否报告计划"}
    PlanReported -->|是| ExtensionCheck{"extension_regulator_ref 非空？"}
    ExtensionCheck -->|否| ExtensionNotApproved["EXTENSION_NOT_APPROVED"]
    ExtensionCheck -->|是| EffectiveDeadline["有效截止取 regulator 延期或原截止的最大值"]
    EffectiveDeadline --> Completed{"是否按期完成"}
    Completed -->|迟于有效截止| CompletionOverdue["COMPLETION_OVERDUE"]
    Completed -->|未到期| CompletionPending["COMPLETION_PENDING"]

    PlanReported -->|否且已豁免| LevelCheck{"Level 1 仍不允许豁免"}
    LevelCheck -->|是| ExemptionNotAllowed["PROGRESS_EXEMPTION_NOT_ALLOWED"]
    LevelCheck -->|否| ProgressLogic["继续处理进度报告逻辑"]

    PlanReported -->|否且未豁免| ProgressMissing["无首次进度报告则 PROGRESS_REPORT_MISSING"]
    ProgressMissing --> NextProgress{"距上次进度超过 progress_report_days"}
    NextProgress -->|是| ProgressOverdue["PROGRESS_REPORT_OVERDUE"]
    NextProgress -->|否| Success["通过本轮进度检查"]
```

**图表来源** 
- [recall_clocks.rs:147-275](file://crates/qms-kernel/src/recall_clocks.rs#L147-L275)

总结判定类别：

| 阶段 | 关键比较 | 主要发现代码 |
|---|---|---|
| 启动步骤 | `started_at` 与 `risk_known_at + start_hours` | `START_OVERDUE`、`START_PENDING` |
| 完成期限 | `completed_at` 与有效期 | `COMPLETION_OVERDUE`、`COMPLETION_PENDING` |
| 延期 | `extension_regulator_ref` 是否为非空引用 | `EXTENSION_NOT_APPROVED` |
| 总结报告 | `summary_reported_at` 与 `completed_at + SUMMARY_REPORT_DAYS` | `SUMMARY_REPORT_OVERDUE`、`SUMMARY_REPORT_PENDING` |
| 进度报告 | `last_progress_report_at + progress_report_days` | `PROGRESS_REPORT_MISSING`、`PROGRESS_REPORT_OVERDUE`、`PROGRESS_EXEMPTION_NOT_ALLOWED` |
| 公共通知 | `may_claim_no_public_notice` | `NOTIFICATION_FAILED`、`PUBLIC_NOTICE_REQUIRED` |

测试覆盖表明：Level 1 不允许豁免进度报告；只有 Level 2 和 Level 3 可豁免；任何未知或 `None` 的事实都不会默认豁免公共通知。

**本节来源** 
- [recall_clocks.rs:147-297](file://crates/qms-kernel/src/recall_clocks.rs#L147-L297)
- [recall_clocks.rs:50-168](file://crates/qms-kernel/tests/recall_clocks.rs#L50-L168)

### 保留规则与处置

#### 规则作用域

`RetentionRule.applies_to` 按三部分匹配：

1. `record_category` 必须相等。
2. 若规则指定了 `product_ref`，记录的 `product_ref` 也必须相等。
3. 若规则指定了 `entity_ref`，记录的 `entity_ref` 也必须相等。

`scope_key` 是 `(record_category, product_ref, entity_ref, regulation_ref)`，用于在同系列法规的不同版本之间选择最新一条。`declares_a_requirement` 接受至少一个非负的月份或年限要求。

**本节来源** 
- [retention.rs:25-105](file://crates/qms-kernel/src/retention.rs#L25-L105)

#### RecordFacts 为什么由 API 加载

`RecordFacts` 注释明确要求：记录和货架期的选择应由 API 层从记录本身加载，而不是由调用方传参。原因在于，如果由调用方决定记录类别或货架期结束时间，就可能构造出比系统规则更短的保留区间。API 层从 `object_records` 或带版本历史的 `source_records` 中提取类别和时间戳，并把 `legal_hold`、`investigation_open` 作为只读事实，再由 `evaluate` 做出安全决策。

**本节来源** 
- [retention.rs:105-125](file://crates/qms-kernel/src/retention.rs#L105-L125)
- [retention.rs:120-210](file://crates/qms-api/src/routes/retention.rs#L120-L210)

#### 月末对齐策略

| 辅助函数 | 输入 | 输出与边界语义 |
|---|---|---|
| `days_in_month` | 年与当前月索引 | 计算下月第一天再减去一天，得到当月实际天数 |
| `shift` | 基准时间和总月数 | 按年×12+月的总月偏移，落到目标年的目标月，并用目标月最大日期截断 |

例如，某月最后一天加一个月，应保持月末对齐；跨闰年或大小月时不会因简单加法而产生非法日期。这是 `months_after_shelf_life` 和 `minimum_years * 12` 统一采用“目标月月末对齐”的基础。

**本节来源** 
- [retention.rs:190-210](file://crates/qms-kernel/src/retention.rs#L190-L210)

#### evaluate 决策流程

```mermaid
flowchart TD
    Start["evaluate(rules, facts, now)"] --> HasCategory{"facts.record_category 是否存在"}
    HasCategory -->|否| UnknownCategory["阻断：RECORD_CATEGORY_UNKNOWN"]

    HasCategory -->|是| FilterRules["筛选 applies_to(category, product, entity) 的规则"]
    FilterRules --> LatestPerRegulation["按 scope_key 取最新版本"]
    LatestPerRegulation --> AnyRule{"是否存在适用规则"}
    AnyRule -->|否| NoApplicable["阻断：NO_APPLICABLE_RULE"]
    AnyRule -->|是| PerRule["逐条计算 retain_until"]

    PerRule --> ShelfLife{"是否有 months_after_shelf_life"}
    ShelfLife -->|有且 shelf_life_end 未知| ShelfUnknown["阻断：SHELF_LIFE_UNKNOWN"]
    ShelfLife -->|有且已知| ShiftMonths["shift(shelf_life_end, months)"]
    PerRule --> MinimumYears{"是否有 minimum_years"}
    MinimumYears --> YearsShift["shift(recorded_at, years * 12)"]
    YearsShift --> MaxDeadline["deadline 取两者较大值"]
    ShiftMonths --> MaxDeadline
    MaxDeadline --> RetainUntil["全局 retain_until 取最大值"]
    RetainUntil --> Holds{"是否存在 legal_hold 或 investigation_open"}
    Holds -->|存在| HardBlock["追加 LegalHold 或 InvestigationOpen"]
    Holds -->|不存在| CheckElapsed{"retain_until 是否已过"}
    CheckElapsed -->|未到| NotElapsed["追加 RETENTION_NOT_ELAPSED"]
    CheckElapsed -->|已到| Dispose["disposable = true"]
    HardBlock --> DisposedFalse["disposable = false"]
    NotElapsed --> DisposedFalse

    DisposedFalse --> Decision["返回 RetentionDecision"]
    Dispose --> Decision
```

**图表来源** 
- [retention.rs:210-270](file://crates/qms-kernel/src/retention.rs#L210-L270)

核心语义是“fail closed”：

1. 无适用规则 → 不得处置。
2. 记录类别未知 → 不得处置。
3. 规则没有实际要求 → 视为无效规则并阻断。
4. 货架期结束时间未知 → 阻断。
5. 法律保全或调查开启 → 硬阻塞，即使 retain_until 已过。
6. 无任何 blocker 后，才比较 `retain_until ≤ now`。

### 数据流与端点

召回数量的 API 入口位于质量路由：

- `POST /api/v1/recalls/{id}/quantities` 解析受影响数量、批次分配与解释，调用 `check_balance`，并返回数量平衡结果或 `RecallError`。
- `GET /api/v1/recalls` 列出召回。
- `POST /api/v1/recalls/{id}/statutory` 保存法定里程碑后立即复用 `assess`，返回以当前时间为基准的时钟评估。

保留规则的 API 入口位于保留路由：

- `GET /api/v1/retention/rules` 返回版本化规则。
- `POST /api/v1/retention/objects/OBJECT_RECORD/{id}` 或 `SOURCE_RECORD/{id}` 由 `load_facts` 从数据库加载类别与时间，再调用 `evaluate`。

```mermaid
sequenceDiagram
    participant Caller as "调用方"
    participant RecallsApi as "POST /recalls/{id}/quantities"
    recall_kernel as "check_balance"
    StatutoryApi as "POST /recalls/{id}/statutory"
    clock_kernel as "assess"
    RetentionApi as "POST /retention/objects/:type/:id"
    retention_kernel as "evaluate"

    Caller->>RecallsApi: "提交数量与差异解释"
    RecallsApi->>recall_kernel: "校验单位、互斥批次与平衡"
    recall_kernel-->>RecallsApi: "QuantityBalance 或 RecallError"
    RecallApi-->>Caller: "对账结果"

    Caller->>StatutoryApi: "提交里程碑"
    StatutoryApi->>clock_kernel: "level + StatutoryMilestones + now"
    clock_kernel-->>StatutoryApi: "ClockAssessment"
    StatutoryApi-->>Caller: "当前时钟快照"

    Caller->>RetentionApi: "查询对象保留状态"
    RetentionApi->>retention_kernel: "RecordFacts + 规则 + now"
    retention_kernel-->>RetentionApi: "RetentionDecision"
    RetentionApi-->>Caller: "blockers 与 retain_until"
```

**图表来源** 
- [quality.rs:1444-1530](file://crates/qms-api/src/routes/quality.rs#L1444-L1530)
- [quality.rs:1321-1390](file://crates/qms-api/src/routes/quality.rs#L1321-L1390)
- [retention.rs:120-210](file://crates/qms-api/src/routes/retention.rs#L120-L210)

## 依赖关系分析

```mermaid
graph LR
    Lib["lib.rs<br/>路由注册"] --> Quality["quality.rs"]
    Lib --> RetentionRoute["retention.rs"]
    Quality --> RecallKernel["recall.rs"]
    Quality --> ClockKernel["recall_clocks.rs"]
    RetentionRoute --> RetentionKernel["retention.rs"]
    Quality --> Database["recalls 与统计分子段"]
    RetentionRoute --> Records["object_records<br/>source_records"]
    RetentionRoute --> RuleStore["retention_rules"]
```

**图表来源** 
- [lib.rs:132-136](file://crates/qms-api/src/lib.rs#L132-L136)
- [quality.rs:44-167](file://crates/qms-api/src/routes/quality.rs#L44-L167)
- [retention.rs:1-40](file://crates/qms-api/src/routes/retention.rs#L1-L40)

API 层仅承担权限校验、参数解析、数据库访问和响应构建；真正的数量平衡、法定时钟与保留决策都是无副作用纯函数。`assess` 只在 `statutory` 端点中被 `Utc::now()` 触发，这避免了 `quantities` 端点在数量对账时反向依赖时钟模块，也避免了 `retention.evaluate` 反向依赖召回模块。

## 性能考虑

| 环节 | 复杂度特征 | 优化建议 |
|---|---|---|
| `check_balance` | 遍历分配列表一次；BTreeMap 保证每分类 O(log 5)；解释求和 O(m) | 大批次时应确保 `explanations` 长度合理，避免超长差异行 |
| `validate_lot_transition` | O(1) 键查找与类别判定 | 适合批量迁移前逐项预校验 |
| `assess` | 固定六个时间窗检查 | 开销接近常数；每次调用成本主要由客户端组织里程碑的事实决定 |
| `evaluate` | 规则过滤 × 每条规则两次 `shift` | 可按 `record_category` 预先分组索引；`latest_per_scope` 已在内部保持最小副本 |
| `days_in_month` | 恒定次数日期运算 | 由 `shift` 线性调用，总体仍为规则数量的线性代价 |

由于所有核心函数都接受明确输入并返回确定结果，它们天然易于并行或缓存。对于频繁调用的对象保留评估，可以在 API 层缓存 `RetentionRule` 与最近一次 `evaluate` 结果的时间戳，并在记录变更时失效缓存。

## 故障排查指南

### 召回数量问题

| 现象 | 可能原因 | 处理方式 |
|---|---|---|
| `RECALL_NO_ALLOCATIONS` | 提交中没有 `lot_allocation` | 至少添加一个有效分配 |
| `RECALL_DUPLICATE_LOT` | `lot_ref` 在五类中出现多次 | 同一批次只能属于一类 |
| `RECALL_UNIT_MISMATCH` | 分配单位与召回主单位不同 | 统一为召回级 `unit` |
| `RECALL_NEGATIVE_QUANTITY` | 批次数量或 `affected` 为负 | 改为非负整数 |
| `RECALL_BALANCE_NOT_MET` | 五类合计 ≠ `affected` 且无解释 | 补充差异解释或对账分配 |
| `RECALL_EXPLANATION_MISMATCH` | `explanation.difference` 之和 ≠ `affected - allocated` | 修正解释总额使其严格相等 |
| `RECALL_ILLEGAL_CATEGORY_TRANSITION` | 类别迁移不在允许图中 | 按迁移图调整路径 |
| `RECALL_LOT_QUANTITY_MISMATCH` | 迁移改变了批次数量 | 迁移阶段只改变类别 |
| `RECALL_UNKNOWN_LOT` | `lot_ref` 不属于该召回 | 核对召回级批次清单 |

特别注意：`BALANCE_NOT_MET` 是在差值不为零且没有解释项时返回；而 `EXPLANATION_MISMATCH` 是在解释了差值、但解释总和与实际差值不符时返回。前者通常意味着“还没解释”，后者意味着“解释了但数字不对”。

**本节来源** 
- [recall.rs:120-347](file://crates/qms-kernel/src/recall.rs#L120-L347)

### 法定时钟问题

| 现象 | 判定来源 | 排查方向 |
|---|---|---|
| `START_OVERDUE` | `started_at` 晚于 `risk_known_at + start_hours` | 检查实际启动时间与风险发现时间 |
| `COMPLETION_OVERDUE` | 完成时间晚于有效期 | 检查完成时间及延期批复 |
| `EXTENSION_NOT_APPROVED` | `extension_regulator_ref` 为空或空白 | 登记监管机构批复引用 |
| `SUMMARY_REPORT_OVERDUE` | 总结报告晚于 `completed_at + 5 天` | 补交总结报告 |
| `PROGRESS_REPORT_MISSING` | 首次进度报告未记录 | 补充首次报告时间 |
| `PROGRESS_REPORT_OVERDUE` | 超过该级别间隔 | 按计划提交下一次报告 |
| `PROGRESS_EXEMPTION_NOT_ALLOWED` | Level 1 声明豁免 | Level 1 不可豁免 |
| `PUBLIC_NOTICE_REQUIRED` | 未能证明无消费者销售、通知充分且未失败 | 补齐证据或发布公共通知 |

查询建议优先使用 `assessment.has("CODE")` 做快速分支，再用 `assessment.codes()` 做调试日志，最后用 `assessment.is_overdue()` 判断整体是否逾期。

**本节来源** 
- [recall_clocks.rs:147-297](file://crates/qms-kernel/src/recall_clocks.rs#L147-L297)
- [recall_clocks.rs:50-168](file://crates/qms-kernel/tests/recall_clocks.rs#L50-L168)

### 保留规则问题

| 阻断原因 | `code()` | 处理方法 |
|---|---|---|
| `NoApplicableRule` | `RETENTION_NO_APPLICABLE_RULE` | 增加适用于该记录类别、产品、实体的规则 |
| `RecordCategoryUnknown` | `RETENTION_RECORD_CATEGORY_UNKNOWN` | 检查记录载荷或源记录版本 |
| `RuleInvalid` | `RETENTION_RULE_INVALID` | 修复未声明要求的规则版本 |
| `ShelfLifeUnknown` | `RETENTION_SHELF_LIFE_UNKNOWN` | 补充记录货架期结束时间 |
| `LegalHold` | `RETENTION_LEGAL_HOLD` | 等待法律撤销 |
| `InvestigationOpen` | `RETENTION_INVESTIGATION_OPEN` | 关闭相关调查 |
| `RetentionNotElapsed` | `RETENTION_NOT_ELAPSED` | 根据 `retain_until` 延后处置 |

`RetentionDecision.disposable` 只有在 blockers 完全为空时才为真，因此只要有任何一条阻断规则、或 `retain_until` 未来，就不能批准删除。这一“fail closed”设计避免了数据被提前删除。

**本节来源** 
- [retention.rs:115-270](file://crates/qms-kernel/src/retention.rs#L115-L270)
- [retention.rs:26-185](file://crates/qms-kernel/tests/retention.rs#L26-L185)

## 结论

召回、召回时钟与保留分别回答了三个互补问题：

1. **召回**确认“每一批产品在哪一个互斥类别中”，并通过 `check_balance` 保证受影响总量与分类之和严丝合缝。
2. **召回时钟**基于监管级别和已收集里程碑生成发现项，但不替代人类作出合规决策。
3. **保留规则**以“适用规则取最新版本、适用要求取最长时间、硬阻塞高于时间限制”的原则，保证数据在任何歧义下都不被误删。

数据流上，数量对账不依赖时钟；法定时钟只读取存储的里程碑并以当前时间计算快照；保留决策完全独立，且 API 从记录本身加载 `RecordFacts`，防止调用方缩短保留期。三者通过 REST 端点串联，但内核层保持无共享状态与低耦合，便于单独测试、缓存和审计。