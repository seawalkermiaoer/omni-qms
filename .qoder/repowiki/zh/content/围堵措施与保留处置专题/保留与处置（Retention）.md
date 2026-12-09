# 保留与处置（Retention）

<cite>
**本文引用的文件**   
- [crates/qms-kernel/src/retention.rs](file://crates/qms-kernel/src/retention.rs)
- [crates/qms-api/src/routes/retention.rs](file://crates/qms-api/src/routes/retention.rs)
- [migrations/20261205000008_retention.sql](file://migrations/20261205000008_retention.sql)
- [crates/qms-kernel/tests/retention.rs](file://crates/qms-kernel/tests/retention.rs)
- [crates/qms-api/tests/retention.rs](file://crates/qms-api/tests/retention.rs)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：规则配置与保留计算示例](#附录规则配置与保留计算示例)

## 简介

保留系统用于回答一个审计关键问题：**某份记录是否可以被处置**。它不是“全局保留期”，而是由以下事实共同决定：

1. 记录自身的类别、产品、实体和有效期；
2. 针对该记录的每条适用法规版本；
3. 是否存在法律保留或开放调查；
4. 所有适用截止日期是否均已到期。

当任一条件不满足时，系统返回保留阻断信息，而不是直接放行。即使所有保留期限都已过期，只要存在未释放的法律保留，也不能处置。批准处置只写入审批记录，不会删除任何证据、审计轨迹或版本数据。

## 项目结构

保留能力横跨三个仓库层：

| 层级 | 主要职责 | 关键路径 |
|---|---|---|
| 领域内核 | 定义规则、事实、评估算法和阻断语义 | `crates/qms-kernel/src/retention.rs` |
| API 路由 | 权限校验、JSON 构造、数据库读写、错误包装 | `crates/qms-api/src/routes/retention.rs` |
| 持久化 | 规则、持有和处置三张表及租户行级安全策略 | `migrations/20261205000008_retention.sql` |

```mermaid
graph TB
    Client["API 调用方"] --> ApiRoutes["API 保留路由"]
    ApiRoutes --> LoadFacts["加载记录事实"]
    ApiRoutes --> LoadRules["加载规则列表"]
    LoadFacts --> KernelEvaluate["内核保留评估"]
    LoadRules --> KernelEvaluate
    KernelEvaluate --> Decision["保留决策"]
    Decision --> DisposalApprove["处置审批"]
    DisposalApprove --> HoldsDb[("保留持有表")]
    DisposalApprove --> RulesDb[("保留规则表")]
    DisposalApprove --> DisposalsDb[("保留处置表")]
```

**图示来源**   
- [crates/qms-api/src/routes/retention.rs:266-365](file://crates/qms-api/src/routes/retention.rs#L266-L365)
- [crates/qms-kernel/src/retention.rs:121-270](file://crates/qms-kernel/src/retention.rs#L121-L270)
- [migrations/20261205000008_retention.sql:15-70](file://migrations/20261205000008_retention.sql#L15-L70)

## 核心组件

### RetentionRule：带版本化的保留要求

一条保留规则描述的是“某类记录在某项法规下的保留要求”，其关键字段包括：

| 字段 | 含义 | 影响 |
|---|---|---|
| `record_category` | 记录类别，如进货检验、召回等 | 必须精确匹配才能适用 |
| `product_ref` | 可选产品引用 | 为 `None` 时对所有产品适用；不为空时仅匹配相同产品 |
| `entity_ref` | 可选实体引用 | 为空表示不限实体；为空时仅匹配记录中的同值实体 |
| `regulation_ref` | 法规编号，用于版本分组 | 同一法规的多个版本按 `version` 淘汰旧版 |
| `version` | 版本号 | 数值越大越新，同一 scope 下仅最新一条生效 |
| `months_after_shelf_life` | 自货架期结束起的保留月数 | 需要记录存在明确的有效期终点 |
| `minimum_years` | 自记录创建起的最少年限 | 以记录创建时间为基准平移年数 |

两条期限来源可以单独使用，也可以同时声明；最终保留截止日期取两者中的最晚值。

约束层面，数据库通过列级检查保证“至少有一个非负期限”。如果插入的数据既没有 `months_after_shelf_life` 也没有 `minimum_years`，或两者都是负数，则入库失败。

**本节来源**   
- [crates/qms-kernel/src/retention.rs:16-29](file://crates/qms-kernel/src/retention.rs#L16-L29)
- [migrations/20261205000008_retention.sql:15-31](file://migrations/20261205000008_retention.sql#L15-L31)
- [crates/qms-api/src/routes/retention.rs:307-329](file://crates/qms-api/src/routes/retention.rs#L307-L329)

### RecordFacts：来自记录自身的事实

`RecordFacts` 是“关于某条记录、保留算法所依赖的不可信输入视图”。它的字段分为两类：

| 事实字段 | 加载方式 | 为什么不能伪造 |
|---|---|---|
| `record_category` | 优先从对象载荷中提取，否则回退到存储元数据中的类型字段 | API 直接从对象表读取；调用方不传入 |
| `product_ref` | 从对象载荷解析 | 由 API 提取并传给评估函数 |
| `entity_ref` | 从对象载荷解析 | 由 API 提取并传给评估函数 |
| `shelf_life_end` | 从对象载荷解析为 UTC 时间 | 调用方无法提供一个早于真实值的日期 |
| `recorded_at` | 对象创建时间或首次发生时间 | 来自数据库 |
| `legal_hold` | 查询 `retention_holds` 中尚未释放且类型为 `LEGAL_HOLD` 的记录 | 来自数据库当前状态 |
| `investigation_open` | 查询 `retention_holds` 中尚未释放且类型为 `INVESTIGATION` 的记录 | 来自数据库当前状态 |

设计意图很明确：**保留时长只能由客观事实或更长的规则延长，不能被调用方向外调短**。例如调用方知道某产品保质期短，也无法用短期数据让系统认为保留期已结束。

**本节来源**   
- [crates/qms-kernel/src/retention.rs:54-69](file://crates/qms-kernel/src/retention.rs#L54-L69)
- [crates/qms-api/src/routes/retention.rs:130-219](file://crates/qms-api/src/routes/retention.rs#L130-L219)

### applies_to 与 scope_key

`applies_to` 采用“先宽后窄”的匹配逻辑：

```mermaid
flowchart TD
    Start(["开始"]) --> CategoryCheck{"record_category<br/>是否与记录类别相同"}
    CategoryCheck -->|否| NotApplicable["不适用"]
    CategoryCheck -->|是| ProductCheck{"product_ref<br/>是否为 None"}
    ProductCheck -->|是| EntityCheck{"entity_ref<br/>是否为 None"}
    ProductCheck -->|否| ProductMatch{"product_ref<br/>是否与记录一致"}
    ProductMatch -->|否| NotApplicable
    ProductMatch -->|是| EntityCheck
    EntityCheck -->|是| Applies["适用"]
    EntityCheck -->|否| EntityMatch{"entity_ref<br/>是否与记录一致"}
    EntityMatch -->|否| NotApplicable
    EntityMatch -->|是| Applies
```

`scope_key` 是同一法规版本淘汰比较的键：`(record_category, product_ref, entity_ref, regulation_ref)`。它不包含 `version`，因此同一个法规在完全相同的业务范围内可以有多个版本；`evaluate()` 只保留 `version` 最大的那条。

若产品或实体引用为 `None`，规则对该维度视为“未限定”。只有两者都不为 `None` 时才要求相等。这一约定使通用规则可覆盖全公司范围，产品级或实体级规则可在同名 scope 上提供新版本。

**图示来源**   
- [crates/qms-kernel/src/retention.rs:31-52](file://crates/qms-kernel/src/retention.rs#L31-L52)

**本节来源**   
- [crates/qms-kernel/src/retention.rs:31-52](file://crates/qms-kernel/src/retention.rs#L31-L52)

### RetentionBlocker：失败关闭语义

`RetentionBlocker` 是所有“不允许处置”的原因枚举。每个变体都有稳定的 `code` 和人类可读的 `message`：

| 阻塞原因 | code | 语义 |
|---|---|---|
| 无适用规则 | `RETENTION_NO_APPLICABLE_RULE` | 没有任何规则适用于该类别、产品或实体 |
| 未知类别 | `RETENTION_RECORD_CATEGORY_UNKNOWN` | 记录类别缺失，无法应用任何规则 |
| 无效规则 | `RETENTION_RULE_INVALID` | 规则存在且适用，但未声明任何有效要求 |
| 货架期未知 | `RETENTION_SHELF_LIFE_UNKNOWN` | 使用了 `months_after_shelf_life`，但记录缺少有效期终点 |
| 法律保留 | `RETENTION_LEGAL_HOLD` | 存在未释放的 `LEGAL_HOLD` |
| 调查未关闭 | `RETENTION_INVESTIGATION_OPEN` | 存在未释放的调查保留 |
| 保留未到期 | `RETENTION_NOT_ELAPSED` | 当前时间仍早于所需保留截止日期 |

`disposable` 为 `true` 的条件是 `blockers` 为空。因此即使计算出的 `retain_until` 早已过去，只要存在任意一个 blocker，记录仍然不可处置。这就是失败关闭（fail closed）语义的核心体现。

**本节来源**   
- [crates/qms-kernel/src/retention.rs:71-119](file://crates/qms-kernel/src/retention.rs#L71-L119)

### 评估流程 evaluate()

`evaluate(rules, facts, now)` 负责把“一批规则 + 一条记录事实”变成单一决策。执行顺序如下：

1. 若 `record_category` 为 `None`，立即返回 `RETENTION_RECORD_CATEGORY_UNKNOWN`，不进行后续判断。
2. 过滤出所有 `applies_to` 返回 `true` 的规则。
3. 对每个 `(record_category, product_ref, entity_ref, regulation_ref)` 组合保留 `version` 最大的一条。
4. 若最后没有可用规则，加入 `NoApplicableRule`。
5. 遍历适用规则：
   - 若 `declares_a_requirement()` 为假，加入 `RuleInvalid` 并继续下一条；
   - 若有 `months_after_shelf_life`：
     - 若 `shelf_life_end` 为 `Some`，以该时间为基准平移月数；
     - 否则加入 `ShelfLifeUnknown`；
   - 若有 `minimum_years`：
     - 以 `recorded_at` 为基准平移 `years * 12` 个月；
     - 将其作为本规则的截止候选；
   - 对已产生截止时间的规则，合并进最终的 `retain_until`，始终保留较晚的时间；
   - 将该规则的法规编号、版本和截止时间记入 `applied_rules`。
6. 若 `legal_hold` 为真，加入 `LegalHold`。
7. 若 `investigation_open` 为真，加入 `InvestigationOpen`。
8. 只有在没有任何 blocker 的情况下才检查 `now < retain_until`；若不满足，加入 `RetentionNotElapsed`。
9. 返回包含 `retain_until`、`disposable`、`blockers`、`applied_rules` 的决策。

需要注意两个细节：

- `retain_until` 是“所有适用规则中最晚截止时间”的最大值；
- `applied_rules` 只记录真正产生了截止时间的规则，无效规则和因货架期未知而未产生截止时间的规则不会进入结果列表。

```mermaid
flowchart TD
    Entry(["evaluate(rules, facts, now)"]) --> HasCategory{"记录类别<br/>是否已知"}
    HasCategory -->|否| UnknownCategory["返回 RETENTION_RECORD_CATEGORY_UNKNOWN"]
    HasCategory -->|是| Filter["筛选适用规则"]
    Filter --> LatestPerScope["每个 scope 保留最新版本"]
    LatestPerScope --> AnyRule{"是否有可用规则"}
    AnyRule -->|否| NoRule["添加 RETENTION_NO_APPLICABLE_RULE"]
    AnyRule -->|是| LoopRules["逐条处理适用规则"]
    LoopRules --> Declares{"声明了<br/>非负期限?"}
    Declares -->|否| InvalidRule["添加 RETENTION_RULE_INVALID"]
    Declares -->|是| MonthYear["计算 shelf_life 或 minimum_years 截止日期"]
    MonthYear --> MergeMax["取 retain_until 的最大值"]
    MergeMax --> LegalHold{"是否存在法律保留"}
    LegalHold -->|是| BlockLegalHold["添加 RETENTION_LEGAL_HOLD"]
    LegalHold -->|否| Investigation{"调查是否打开"}
    BlockLegalHold --> Investigation
    Investigation -->|是| BlockInvestigation["添加 RETENTION_INVESTIGATION_OPEN"]
    Investigation -->|否| CheckElapsed{"当前时间<br/>是否已超过 retain_until"}
    CheckElapsed -->|否| BlockNotElapsed["添加 RETENTION_NOT_ELAPSED"]
    CheckElapsed -->|是| Done(["返回决策"])
```

**图示来源**   
- [crates/qms-kernel/src/retention.rs:121-270](file://crates/qms-kernel/src/retention.rs#L121-L270)

**本节来源**   
- [crates/qms-kernel/src/retention.rs:121-270](file://crates/qms-kernel/src/retention.rs#L121-L270)
- [crates/qms-kernel/tests/retention.rs:14-185](file://crates/qms-kernel/tests/retention.rs#L14-L185)

## 架构总览

保留功能从 HTTP 层进入，经过鉴权与负载校验，再从对象本身加载事实，最后由内核完成确定性计算。

```mermaid
sequenceDiagram
    participant Caller as "外部调用方"
    participant Routes as "API 保留路由"
    participant Tx as "数据库事务"
    participant RulesDb as "retention_rules"
    participant FactsDb as "object_records / source_record_versions"
    participant HoldsDb as "retention_holds"
    participant Kernel as "evaluate()"
    participant DisposalDb as "retention_disposals"

    Caller->>Routes: "POST retention/disposals"
    Routes->>Routes: "权限与参数校验"
    Routes->>Tx: "begin_tenant"
    Routes->>Kernel: "evaluate(rules, facts, now)"
    Kernel->>FactsDb: "读取 record_category / shelf_life_end"
    Kernel->>HoldsDb: "查询 legal_hold / investigation_open"
    Kernel->>RulesDb: "读取 tenant 所有规则"
    RulesDb-->>Kernel: "RetentionRule[]"
    Kernel-->>Routes: "RetentionDecision"
    alt "不可处置"
        Routes-->>Caller: "RETENTION_DISPOSAL_BLOCKED"
    else "可处置"
        Routes->>DisposalDb: "INSERT 处置记录"
        DisposalDb-->>Routes: "applied_rules"
        Routes-->>Caller: "RETENTION_DISPOSAL_APPROVED"
    end
```

**图示来源**   
- [crates/qms-api/src/routes/retention.rs:451-480](file://crates/qms-api/src/routes/retention.rs#L451-L480)
- [crates/qms-api/src/routes/retention.rs:651-766](file://crates/qms-api/src/routes/retention.rs#L651-L766)
- [crates/qms-kernel/src/retention.rs:121-270](file://crates/qms-kernel/src/retention.rs#L121-L270)
- [migrations/20261205000008_retention.sql:15-70](file://migrations/20261205000008_retention.sql#L15-L70)

## 详细组件分析

### 模型与评估关系

```mermaid
classDiagram
    class RecordFacts {
        +string record_category
        +string product_ref
        +string entity_ref
        +datetime recorded_at
        +datetime shelf_life_end
        +bool legal_hold
        +bool investigation_open
    }

    class RetentionRule {
        +string record_category
        +string product_ref
        +string entity_ref
        +string regulation_ref
        +int version
        +long months_after_shelf_life
        +long minimum_years
        +applies_to(facts, category) bool
        +scope_key() tuple
        +declares_a_requirement() bool
    }

    class AppliedRule {
        +string regulation_ref
        +int version
        +datetime retain_until
    }

    class RetentionDecision {
        +datetime retain_until
        +bool disposable
        +RetainonBlocker[] blockers
        +AppliedRule[] applied_rules
    }

    class RetentionBlocker {
        +code() string
        +message() string
    }

    class Evaluation {
        +RecordFacts facts
        +RetentionDecision decision
    }

    RetentionDecision --> RetentionBlocker : "包含"
    RetentionDecision --> AppliedRule : "包含"
    RetentionRule --> RecordFacts : "applies_to 使用"
    Evaluation --> RecordFacts : "持有"
    Evaluation --> RetentionDecision : "持有"
```

**图示来源**   
- [crates/qms-kernel/src/retention.rs:16-119](file://crates/qms-kernel/src/retention.rs#L16-L119)
- [crates/qms-api/src/routes/retention.rs:266-286](file://crates/qms-api/src/routes/retention.rs#L266-L286)

### API load_facts：OBJECT_RECORD 与 SOURCE_RECORD 的差异

`load_facts` 是唯一允许读取记录内容的位置。对外暴露的类型限制为两个常量：`OBJECT_RECORD` 和 `SOURCE_RECORD`。若请求使用其他名称，返回 `RETENTION_OBJECT_TYPE_UNSUPPORTED`。

**OBJECT_RECORD 解析流程**

1. 从 `object_records` 表按 `tenant_id` 和 `id` 查询单行；不存在时返回 `RETENTION_OBJECT_NOT_FOUND`。
2. 载荷是完整的 JSON。
3. `recorded_at` 是 `created_at`。
4. `record_category`、`product_ref`、`entity_ref`、`shelf_life_end` 从载荷提取；其中 `record_category` 可回退到 `object_type` 字符串。

**SOURCE_RECORD 解析流程**

1. 从 `source_records` 查询源记录元信息。
2. 最新载荷来自子查询：按 `source_record_id`、`tenant_id` 排序后取最高 `version`。
3. `recorded_at` 来自子查询：同一 `source_record_id` 按 `version ASC` 取第一条的 `occurred_at`。
4. 若源记录不存在，返回 `RETENTION_OBJECT_NOT_FOUND`。
5. 若无存储版本，返回 `RETENTION_OBJECT_NOT_FOUND`。
6. `linked_object_type` 用作 `record_category` 的回退值。

**持有量查询**

`legal_hold` 通过 `retention_holds` 中 `released_at IS NULL` 且 `hold_kind = 'LEGAL_HOLD'` 的存在性查询得出；`investigation_open` 使用同样的方法查询 `hold_kind = 'INVESTIGATION'`。这意味着已经释放的持有不会影响保留判定。

**载荷解析辅助**

- `payload_str` 会把空或空白字符串当作不存在；
- `payload_datetime` 解析 RFC3339 字符串并统一转为 UTC。

**本节来源**   
- [crates/qms-api/src/routes/retention.rs:115-219](file://crates/qms-api/src/routes/retention.rs#L115-L219)

### 保留路由与 JSON 构造函数

API 层提供四条主要保留路径，均通过 Axum 的 `State<AppState>`、`ReqCtx` 和 `Bytes` 体实现。

#### 规则注册：POST /api/v1/retention/rules

| 字段 | 必填 | 说明 |
|---|---|---|
| `record_category` | 是 | 记录类别 |
| `regulation_ref` | 是 | 法规编号 |
| `version` | 是 | 必须大于等于 1 |
| `months_after_shelf_life` | 否 | 非负整数 |
| `minimum_years` | 否 | 非负整数 |
| `product_ref` | 否 | 产品限定 |
| `entity_ref` | 否 | 实体限定 |
| `dry_run` | 否 | 预览模式不写库 |

校验要点：

- 动作需通过 `ConfigureRetention` 授权；
- `version < 1` 返回验证错误；
- 两个期限都为空或都为负数时返回 `RETENTION_RULE_INVALID`；
- 主键唯一索引冲突返回 `RETENTION_RULE_VERSION_EXISTS`；
- dry run 会提交临时 UUID 并回滚事务，返回对象附带 `"dry_run": true`；
- 实际写入后追加 `RETENTION_RULE_REGISTERED` 审计事件。

**本节来源**   
- [crates/qms-api/src/routes/retention.rs:296-393](file://crates/qms-api/src/routes/retention.rs#L296-L393)

#### 规则列出：GET /api/v1/retention/rules?limit=N

- 需要 `Read` 授权，对象类型为 `RETENTION_RULE`；
- `limit` 默认 100，上限 500；
- 返回 `{ "items": [...] }`；
- 每项通过 `rule_json` 构造，包含 id、tenant_id、四个 scope 字段、regulation_ref、version、两个期限、创建人与创建时间。

**本节来源**   
- [crates/qms-api/src/routes/retention.rs:395-424](file://crates/qms-api/src/routes/retention.rs#L395-L424)

#### 保留评估：GET /api/v1/retention/objects/{object_type}/{object_id}

| 路径参数 | 含义 |
|---|---|
| `object_type` | 必须是 `OBJECT_RECORD` 或 `SOURCE_RECORD` |
| `object_id` | 待评估对象的 UUID |

响应结构：

```jsonc
{
  "object_type": "...",
  "object_id": "...",
  "facts": { ... },
  "decision": {
    "retain_until": "2028-01-15T00:00:00Z",
    "disposable": false,
    "blockers": [{ "code": "...", "message": "..." }],
    "applied_rules": [{ "regulation_ref": "...", "version": 1, "retain_until": "..." }]
  },
  "holds": [...],
  "disposals": [...]
}
```

内部依次执行：

1. `load_facts`；
2. `load_rules`；
3. 内核 `evaluate`；
4. 查询活动持有；
5. 查询历史处置。

**本节来源**   
- [crates/qms-api/src/routes/retention.rs:451-480](file://crates/qms-api/src/routes/retention.rs#L451-L480)
- [crates/qms-api/src/routes/retention.rs:288-295](file://crates/qms-api/src/routes/retention.rs#L288-L295)

#### 保留持有：POST /api/v1/retention/holds

| 字段 | 必填 | 说明 |
|---|---|---|
| `object_type` | 是 | 被持有的对象类型 |
| `object_id` | 是 | 被持有的对象 ID |
| `hold_kind` | 是 | 只能是 `LEGAL_HOLD` 或 `INVESTIGATION` |
| `reason` | 是 | 持有原因 |
| `dry_run` | 否 | 预览模式 |

行为：

- 需要 `ConfigureRetention` 授权；
- 必须先成功执行 `load_facts`，保证记录真实存在；
- `hold_kind` 非法时返回验证错误；
- 写入 `retention_holds`；
- dry run 返回已渲染的持有对象；
- 实际写入后追加 `RETENTION_HOLD_PLACED` 审计事件。

对应的释放接口是 `POST /api/v1/retention/holds/{id}/release`，需要 `ConfigureRetention` 授权，对象类型为 `RETENTION_HOLD`。释放时通过 `FOR UPDATE` 获取锁，重复释放返回 `RETENTION_HOLD_ALREADY_RELEASED`，并记录 `RETENTION_HOLD_RELEASED`。

**本节来源**   
- [crates/qms-api/src/routes/retention.rs:482-650](file://crates/qms-api/src/routes/retention.rs#L482-L650)

#### 处置审批：POST /api/v1/retention/disposals

| 字段 | 必填 | 说明 |
|---|---|---|
| `object_type` | 是 | 被处置的对象类型 |
| `object_id` | 是 | 被处置的对象 ID |
| `reason` | 是 | 处置原因 |
| `dry_run` | 否 | 预览模式 |

行为流程：

1. 需要 `ApproveDisposal` 授权；
2. 重新执行完整 `evaluate_object`；
3. 若 `disposable` 为假，回滚事务并返回 `RETENTION_DISPOSAL_BLOCKED`，详情中包含所有阻断器；
4. 若 `retain_until` 为 `None`，也按不可处置处理；
5. dry run 返回预期 `retain_until` 与 `applied_rules`；
6. 真实写入 `retention_disposals`，保存原因、保留截止日期、应用规则和批准人；
7. 追加 `RETENTION_DISPOSAL_APPROVED` 审计事件。

处置只记录审批，不删除任何对象、版本、签名或审计轨迹。这一点在测试中也强调为“永远不会删除证据”。

**本节来源**   
- [crates/qms-api/src/routes/retention.rs:651-766](file://crates/qms-api/src/routes/retention.rs#L651-L766)

### 时间与月份偏移的实现注意

内核使用 `shift(base, total_months)` 做月份平移。它会：

1. 把年月转换为绝对月数；
2. 除以 12 得到年份；
3. 对 12 取模得到新月份；
4. 根据下个月首日用减法得到当月天数；
5. 用 `min(原日, 当月天数)` 避免 2 月出现 31 号等非法日期；
6. 保持原始时间时分秒部分。

`apply_months` 场景是“货架期结束后再保留若干月”，而 `apply_years` 场景是“从记录创建时间起算若干整年”。两者都走同一月平移函数，区别只是基准时间和目标月数来源。

**本节来源**   
- [crates/qms-kernel/src/retention.rs:121-173](file://crates/qms-kernel/src/retention.rs#L121-L173)

## 依赖关系分析

```mermaid
graph LR
    SqlMigration["retention.sql"] --> KernelModel["kernel::retention 模型"]
    SqlMigration --> ApiJson["API JSON 构造器"]
    KernelModel --> Evaluate["evaluate()"]
    ApiJson --> LoadRules["load_rules()"]
    ApiJson --> LoadFacts["load_facts()"]
    ApiJson --> CreateRule["create_rule()"]
    ApiJson --> PlaceHold["place_hold()"]
    ApiJson --> ReleaseHold["release_hold()"]
    ApiJson --> ApproveDisposal["approve_disposal()"]
    ApiJson --> EvaluateEndpoint["evaluate_object_endpoint()"]
    Evaluate --> RetentionBlocker["RetentionBlocker"]
    Evaluate --> RetentionDecision["RetentionDecision"]
    Evaluate --> AppliedRule["AppliedRule"]
```

**图示来源**   
- [migrations/20261205000008_retention.sql:15-85](file://migrations/20261205000008_retention.sql#L15-L85)
- [crates/qms-kernel/src/retention.rs:16-270](file://crates/qms-kernel/src/retention.rs#L16-L270)
- [crates/qms-api/src/routes/retention.rs:29-219](file://crates/qms-api/src/routes/retention.rs#L29-L219)

### 耦合点

| 依赖 | 方向 | 风险 |
|---|---|---|
| API → kernel | 路由调用 `evaluate()` | kernel 只做纯函数式计算，耦合面很小 |
| API → SQL | 三条 retention 表 | 表结构变化会直接影响 JSON 构造与查询列 |
| API → schema | `retention_rules` 唯一索引 | 版本重复写入由数据库保证一致性 |
| API → 鉴权 | `ConfigureRetention`、`ApproveDisposal`、`Read` | 权限变更会影响操作合法性 |
| 评估 → 记录事实 | API 提供不可伪造事实 | 降低外部调用方篡改风险 |

### 潜在问题

1. **规则加载全部扫描**：`load_rules` 取出 tenant 的全部规则，然后在内存中筛选。如果规则数量增长较快，可考虑改为按 `record_category`、`product_ref`、`entity_ref` 预筛。
2. **多次保留查询**：每次评估都会重复查询持有和版本载荷，但在单次事务内完成，整体仍处于一次会话上下文。
3. **唯一索引含 COALESCE**：`retention_rules_scope_version_idx` 对可为空的 `product_ref` 和 `entity_ref` 做了 `' '` 归一化，这是实现“空引用视为同一默认值”的关键实现细节。
4. **月份边界**：`days_in_month` 假设给定年月合法，并通过 `expect` 断言失败。这适合系统常量输入，不适合外部时间戳拼接。

**本节来源**   
- [crates/qms-api/src/routes/retention.rs:221-264](file://crates/qms-api/src/routes/retention.rs#L221-L264)
- [migrations/20261205000008_retention.sql:33-41](file://migrations/20261205000008_retention.sql#L33-L41)
- [crates/qms-kernel/src/retention.rs:174-199](file://crates/qms-kernel/src/retention.rs#L174-L199)

## 性能考量

### 时间复杂度

| 阶段 | 输入规模 | 时间复杂度 | 说明 |
|---|---|---|---|
| `applies_to` | 单条规则 | O(1) | 至多两次 `Option` 比较 |
| scope 去重 | R 条适用规则 | O(R²) | 内层线性查找 `latest` |
| 截止日期合并 | A 条有效规则 | O(A) | 常数级比较 |
| `evaluate()` | R 条规则 | O(R²) | 取决于 `latest` 大小 |

当 R 较小时开销可忽略。若未来规则数量达到数千级别，应把 `latest` 升级为基于 key 的哈希映射，将去重降为 O(R)。

### 磁盘访问

- 一次评估读取全部规则；
- 一次 `OBJECT_RECORD` 载荷查询或一组源记录版本子查询；
- 两次持有存在性查询；
- 一次活动持有列表；
- 一次处置历史列表。

对于高频调用，建议按记录类别、产品和实体对规则建立二级缓存，或在规则写入后发布失效事件。

### I/O 改进建议

1. 为 `retention_rules` 增加按 `tenant_id`、`record_category`、`product_ref`、`entity_ref` 的组合查询索引。
2. 在 `load_rules` 中加入 `WHERE record_category = $2 AND product_ref = $3 AND entity_ref = $4`。
3. 对活跃持有查询加入按 `object_type`、`object_id` 的联合索引；迁移中已创建，但仍应按 `tenant_id` 一起查询。
4. 在批量评估场景使用连接池批量查询，避免 N+1 事务。

**本节来源**   
- [crates/qms-api/src/routes/retention.rs:221-264](file://crates/qms-api/src/routes/retention.rs#L221-L264)
- [migrations/20261205000008_retention.sql:27-70](file://migrations/20261205000008_retention.sql#L27-L70)

## 故障排查指南

### 常见错误代码

| 错误码 | 触发位置 | 排查方向 |
|---|---|---|
| `RETENTION_OBJECT_TYPE_UNSUPPORTED` | `load_facts` 入口 | `object_type` 必须是 `OBJECT_RECORD` 或 `SOURCE_RECORD` |
| `RETENTION_OBJECT_NOT_FOUND` | `load_facts` 两种分支 | 对象不存在或源记录没有存储版本 |
| `RETENTION_RECORD_CATEGORY_UNKNOWN` | `evaluate()` 早期返回 | 记录缺少 `record_category` |
| `RETENTION_NO_APPLICABLE_RULE` | 没有适用规则 | 检查类别、产品、实体与规则是否严格一致 |
| `RETENTION_RULE_INVALID` | `declares_a_requirement()` | 两条期限字段均未声明或非负值；API 层也会在入库前再次校验 |
| `RETENTION_SHELF_LIFE_UNKNOWN` | `months_after_shelf_life` 分支 | 记录缺少 `shelf_life_end` |
| `RETENTION_LEGAL_HOLD` | `legal_hold` 判断 | 检查 `retention_holds` 中是否存在未释放的 `LEGAL_HOLD` |
| `RETENTION_INVESTIGATION_OPEN` | `investigation_open` 判断 | 检查 `retention_holds` 中是否存在未释放的调查 |
| `RETENTION_NOT_ELAPSED` | 最后未到期检查 | 确认 `now` 是否已超过 `retain_until` |
| `RETENTION_RULE_VERSION_EXISTS` | `create_rule` 唯一索引冲突 | 同一 scope 下的相同法规版本号已注册 |
| `RETENTION_DISPOSAL_BLOCKED` | `approve_disposal` | `disposable` 为假或 `retain_until` 为 `None` |
| `RETENTION_HOLD_NOT_FOUND` | `release_hold` | hold_id 不存在于该 tenant |
| `RETENTION_HOLD_ALREADY_RELEASED` | `release_hold` | 已被释放的行不允许再次释放 |

### 保留未到期

若 `disposable` 为假且返回 `RETENTION_NOT_ELAPSED`，请检查：

1. `decision.retain_until` 是否仍在未来；
2. `applied_rules` 中每个规则的 `retain_until`；
3. 是否存在两条不同法规产生的截止日期；
4. 是否正确使用了 `months_after_shelf_life` 而非错误的 `recorded_at`。

### 保留被阻断但没有明显原因

由于“所有 blocker 都必须为空”才可处置，可能同时存在多条阻断信息。查看 `blockers[].code` 数组，并按以下顺序处理：

1. 先修复分类、规则版本或货架期等“配置型”问题；
2. 再移除无效规则；
3. 最后释放法律保留或关闭调查；
4. 最后确认保留期限已过。

### 处置被拒绝

`RETENTION_DISPOSAL_BLOCKED` 的响应体中包含 `details.blockers`，可直接复制其中的 `code` 进行自动诊断。不要只看 HTTP 状态码。

**本节来源**   
- [crates/qms-api/src/routes/retention.rs:130-219](file://crates/qms-api/src/routes/retention.rs#L130-L219)
- [crates/qms-api/src/routes/retention.rs:296-766](file://crates/qms-api/src/routes/retention.rs#L296-L766)
- [crates/qms-kernel/src/retention.rs:71-119](file://crates/qms-kernel/src/retention.rs#L71-L119)
- [crates/qms-api/tests/retention.rs:108-215](file://crates/qms-api/tests/retention.rs#L108-L215)

## 结论

保留系统的设计重点不是“计算出一个最短保留期”，而是确保：

1. 每一条适用的法规版本都被单独处理；
2. 版本升级时只使用最新发布版本；
3. 所有适用规则的截止日期都满足后才会进入最终到期检查；
4. 任何未知类别、未知货架期或无要求的规则都按失败关闭处理；
5. 法律和调查保留在任何期限结束后仍然阻止处置；
6. 所有重要事实都来自记录自身或数据库，调用方无法伪造更短的保留期；
7. 处置审批是合规审计凭证，不删除已有证据。

这使得系统更适合医药、器械和设备类质量体系：监管变更可以通过新版本渐进切换，历史数据不会因为新版本缩短而突然变得可处置，法律保留可以在保留期结束后继续拦截。

## 附录：规则配置与保留计算示例

### 场景一：以货架期为基础

假设一条名为 `S3-50-51` 的规则：

- `record_category` 为 `INCOMING_INSPECTION`；
- `regulation_ref` 为 `S3-50-51`；
- `version` 为 1；
- `months_after_shelf_life` 为 6；
- 不设置 `minimum_years`。

记录事实为：

- `record_category` 为 `INCOMING_INSPECTION`；
- `shelf_life_end` 为 `2026-06-15`；
- `recorded_at` 为 `2026-01-15`。

评估过程为：

1. 记录类别匹配；
2. 规则适用；
3. 没有产品或实体限定，无需二次比对；
4. `declares_a_requirement()` 为真；
5. 从 `2026-06-15` 向后平移 6 个月，得到 `2026-12-15`；
6. 没有 `minimum_years`，不产生额外截止；
7. 当前时间在 `2026-12-15` 之前，返回 `RETENTION_NOT_ELAPSED`；
8. `retain_until` 为 `2026-12-15T00:00:00Z`。

**本节来源**   
- [crates/qms-kernel/tests/retention.rs:14-70](file://crates/qms-kernel/tests/retention.rs#L14-L70)
- [crates/qms-kernel/src/retention.rs:121-244](file://crates/qms-kernel/src/retention.rs#L121-L244)

### 场景二：最长截止日期胜出

现有两条规则：

| 法规 | version | 来源 | 期限 |
|---|---|---|---|
| `S3-50-51` | 1 | `months_after_shelf_life=6` | 货架期后 6 个月 |
| `S4-23` | 1 | `months_after_shelf_life=6` | 货架期后 6 个月 |

两条规则都适用，因此都需要满足。假设两条规则都以 `2026-06-15` 为基准，各自得到相同截止日期；但若其中一条同时设置了 `minimum_years`，系统会在该规则内部先取两条截止日期中的最大值。

当评估时间远在未来时，`applied_rules` 长度为 2，`blockers` 为空，`disposable` 为 `true`。

**本节来源**   
- [crates/qms-kernel/tests/retention.rs:38-50](file://crates/qms-kernel/tests/retention.rs#L38-L50)
- [crates/qms-kernel/src/retention.rs:204-244](file://crates/qms-kernel/src/retention.rs#L204-L244)

### 场景三：版本淘汰

两条规则共享同一个 scope，但 `regulation_ref` 和 `version` 不同：

- `S3-50-51`，version 1，`minimum_years=5`；
- `S3-50-51`，version 2，`minimum_years=2`。

由于 `scope_key` 排除 `version`，system 只保留 version 2。最终 `applied_rules` 只有 1 条，`retain_until` 对应 2 年后。这说明**替换规则的正确方式是升级 version，而不是再插入一条同 scope 的旧版本**。

**本节来源**   
- [crates/qms-kernel/tests/retention.rs:127-142](file://crates/qms-kernel/tests/retention.rs#L127-L142)
- [crates/qms-kernel/src/retention.rs:39-52](file://crates/qms-kernel/src/retention.rs#L39-L52)

### 场景四：法律保留超过保留期

即使 `retain_until` 已是 2020 年，只要 `legal_hold` 为真，`blockers` 中仍有 `RETENTION_LEGAL_HOLD`，`disposable` 为假。释放持有后才会重新进入保留期和到期检查。

**本节来源**   
- [crates/qms-kernel/tests/retention.rs:91-102](file://crates/qms-kernel/tests/retention.rs#L91-L102)
- [crates/qms-api/tests/retention.rs:215-295](file://crates/qms-api/tests/retention.rs#L215-L295)

### 场景五：API 端端到端流程

推荐顺序如下：

1. 通过 `POST /api/v1/retention/rules` 注册一条记录类别、法规编号和版本唯一的规则；
2. 若返回 `RETENTION_RULE_VERSION_EXISTS`，改用更大 version 并保留同 scope；
3. 通过 `GET /api/v1/retention/objects/OBJECT_RECORD/{id}` 读取 `facts`、`decision.blockers` 和 `decision.applied_rules`；
4. 若存在 `RETENTION_LEGAL_HOLD`，先调用释放接口，或直接使用 `RETENTION_HOLD_PLACED` 的 hold_id 查询；
5. 等待 `decision.disposable` 为 `true` 后再发起处置审批；
6. 通过 `POST /api/v1/retention/disposals` 提交审批；
7. 通过 `GET /api/v1/retention/objects/{type}/{id}` 中的 `disposals` 字段查看已批准处置的历史。

**本节来源**   
- [crates/qms-api/tests/retention.rs:33-215](file://crates/qms-api/tests/retention.rs#L33-L215)
- [crates/qms-api/src/routes/retention.rs:395-766](file://crates/qms-api/src/routes/retention.rs#L395-L766)