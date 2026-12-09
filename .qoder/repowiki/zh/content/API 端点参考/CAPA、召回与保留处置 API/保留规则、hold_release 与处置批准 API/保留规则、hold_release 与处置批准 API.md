# 保留规则、Hold/Release 与处置批准 API

<cite>
**本文档引用的文件**
- [routes/retention.rs](file://crates/qms-api/src/routes/retention.rs)
- [kernel/retention.rs](file://crates/qms-kernel/src/retention.rs)
- [20261205000008_retention.sql](file://migrations/20261205000008_retention.sql)
- [routes/mod.rs](file://crates/qms-api/src/routes/mod.rs)
- [e2e/retention.spec.ts](file://apps/web/e2e/retention.spec.ts)
</cite>

## 目录
1. [引言](#引言)
2. [项目结构中的保留模块位置](#项目结构中的保留模块位置)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考虑](#性能考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 引言

本模块实现了“证据保留”能力，即系统不能对某条记录自动删除任何数据，只能通过可审计的审批流程释放保留限制。其设计要点是：

- 保留期限不是系统全局固定值，而是按 `record_category`、`product_ref`、`entity_ref` 和 `regulation_ref` 分域配置的版本化规则。
- 评估一条记录时，系统从记录自身加载事实数据，调用方无法通过请求参数缩短保留期。
- 多个适用规则必须同时满足；最终保留截止日期是所有有效规则的“最长截止期限”。
- 法律保全或调查未结会阻止处置；保留期未满也会阻止处置。
- 批准处置只写入审计记录，绝不删除原始记录、版本、签名或审计轨迹。

API 层位于 `crates/qms-api/src/routes/retention.rs`，核心评估算法位于 `crates/qms-kernel/src/retention.rs`，数据库结构由迁移文件定义。

## 项目结构中的保留模块位置

```mermaid
graph TB
    WebE2E["浏览器端到端测试<br/>retention.spec.ts"] --> ApiRoute["HTTP 路由<br/>routes/retention.rs"]
    ApiRoute --> KernelAlgo["领域算法<br/>kernel/retention.rs"]
    KernelAlgo --> Database["PostgreSQL 表<br/>20261205000008_retention.sql"]
    ApiRoute --> Audit["审计写入"]
    Audit --> Database
```

**图示来源**
- [routes/retention.rs:1-40](file://crates/qms-api/src/routes/retention.rs#L1-L40)
- [kernel/retention.rs:1-20](file://crates/qms-kernel/src/retention.rs#L1-L20)
- [20261205000008_retention.sql:1-20](file://migrations/20261205000008_retention.sql#L1-L20)
- [e2e/retention.spec.ts:1-20](file://apps/web/e2e/retention.spec.ts#L1-L20)

模块的职责划分如下：

| 层级 | 文件 | 职责 |
| --- | --- | --- |
| HTTP 路由 | `routes/retention.rs` | 解析请求体、权限校验、事务边界、错误映射、JSON 响应封装 |
| 领域算法 | `kernel/retention.rs` | 规则是否适用、范围去重、版本选择、按月推进、保留期计算、决策结构 |
| 数据库结构 | `20261205000008_retention.sql` | 三条保留相关表、约束、唯一索引、行级安全策略 |
| 端到端测试 | `e2e/retention.spec.ts` | 验证创建规则、评估、法律保全、调查、解除、处置审批和审计痕迹 |

**本节来源**
- [routes/retention.rs:1-40](file://crates/qms-api/src/routes/retention.rs#L1-L40)
- [kernel/retention.rs:1-20](file://crates/qms-kernel/src/retention.rs#L1-L20)
- [20261205000008_retention.sql:1-20](file://migrations/20261205000008_retention.sql#L1-L20)

## 核心组件

### 保留规则模型

保留规则使用以下字段描述一个版本的保留要求：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `record_category` | 文本 | 记录类别，必填 |
| `product_ref` | 可选文本 | 产品引用，可为空 |
| `entity_ref` | 可选文本 | 主体引用，可为空 |
| `regulation_ref` | 文本 | 所属法规标识 |
| `version` | 整数 | 版本号，≥1，构成范围 + 版本唯一键的一部分 |
| `months_after_shelf_life` | 可选整数 | 从货架期结束起经过的月数，必须为非负 |
| `minimum_years` | 可选整数 | 自记录时间起最少年数，必须为非负 |

同一 `tenant_id` + `record_category` + `product_ref` + `entity_ref` + `regulation_ref` + `version` 只能存在一条。若两条记录的 `product_ref` 或 `entity_ref` 为空，则使用空字符串参与唯一比较，因此空值和另一个空值是同一范围。

单条规则至少声明一项非负要求，否则数据库检查失败，接口返回 `RETENTION_RULE_INVALID`。

**本节来源**
- [20261205000008_retention.sql:9-30](file://migrations/20261205000008_retention.sql#L9-L30)
- [kernel/retention.rs:12-54](file://crates/qms-kernel/src/retention.rs#L12-L54)

### 记录事实模型

`RecordFacts` 表示一次保留评估所依据的证据相关事实：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `record_category` | 可选文本 | 优先来自记录 `payload.record_category`；源记录回退到 `object_type` |
| `product_ref` | 可选文本 | 来自记录 `payload.product_ref` |
| `entity_ref` | 可选文本 | 来自记录 `payload.entity_ref` |
| `recorded_at` | 带时区时间戳 | OBJECT_RECORD 取 `created_at`；SOURCE_RECORD 取最早版本的 `occurred_at` |
| `shelf_life_end` | 可选带时区时间戳 | 来自记录 `payload.shelf_life_end` |
| `legal_hold` | 布尔 | 是否存在未释放的 `LEGAL_HOLD` |
| `investigation_open` | 布尔 | 是否存在未释放的 `INVESTIGATION` |

重要设计约束是：`record_category`、`product_ref`、`entity_ref`、`recorded_at`、`shelf_life_end` 都从记录自身读取，不允许调用方伪造。这样防止客户端通过传入更小的类别、更早的记录时间或更早的货架期结束时间来规避保留要求。

**本节来源**
- [kernel/retention.rs:56-70](file://crates/qms-kernel/src/retention.rs#L56-L70)
- [routes/retention.rs:90-195](file://crates/qms-api/src/routes/retention.rs#L90-L195)
- [routes/retention.rs:201-230](file://crates/qms-api/src/routes/retention.rs#L201-L230)

### 保留判定结果模型

保留评估输出包含：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `retain_until` | 可选带时区时间戳 | 所有有效规则产生的最长保留截止时间 |
| `disposable` | 布尔 | 无阻断原因且当前时间已超过 `retain_until` 时为真 |
| `blockers` | 阻断原因列表 | 每一项含 `code` 和 `message` |
| `applied_rules` | 适用规则列表 | 每项含 `regulation_ref`、`version`、`retain_until` |

**本节来源**
- [kernel/retention.rs:140-156](file://crates/qms-kernel/src/retention.rs#L140-L156)
- [routes/retention.rs:85-95](file://crates/qms-api/src/routes/retention.rs#L85-L95)

### 阻断原因枚举

| 枚举值 | code | message 语义 |
| --- | --- | --- |
| `NoApplicableRule` | `RETENTION_NO_APPLICABLE_RULE` | 没有任何规则适用于该记录 |
| `RecordCategoryUnknown` | `RETENTION_RECORD_CATEGORY_UNKNOWN` | 记录类别未知 |
| `RuleInvalid{ regulation_ref }` | `RETENTION_RULE_INVALID` | 规则没有声明有效要求 |
| `ShelfLifeUnknown{ regulation_ref }` | `RETENTION_SHELF_LIFE_UNKNOWN` | 以货架期为基准的规则无法确定货架期 |
| `LegalHold` | `RETENTION_LEGAL_HOLD` | 记录处于法律保全中 |
| `InvestigationOpen` | `RETENTION_INVESTIGATION_OPEN` | 调查尚未关闭 |
| `RetentionNotElapsed{ retain_until }` | `RETENTION_NOT_ELAPSED` | 保留尚未到期 |

这些编码被转换为统一 API 错误码后出现在冲突请求体 `blockers` 详情中。

**本节来源**
- [kernel/retention.rs:72-130](file://crates/qms-kernel/src/retention.rs#L72-L130)
- [routes/retention.rs:70-84](file://crates/qms-api/src/routes/retention.rs#L70-L84)

## 架构总览

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Route as "保留路由"
    participant Tx as "租户事务"
    participant Rules as "保留规则表"
    participant Records as "记录表"
    participant Holds as "保留保全表"
    participant Disposals as "处置审批表"
    participant Algo as "内核评估函数"

    Client->>Route: POST /api/v1/retention/holds
    Route->>Tx: 开启租户事务
    Route->>Records: load_facts 校验对象存在
    Route->>Holds: INSERT hold 并返回 id
    Route->>Tx: 写入审计记录
    Tx-->>Route: commit
    Route-->>Client: 201 HOLD

    Client->>Route: GET /api/v1/retention/objects/{type}/{id}
    Route->>Tx: 开启租户事务
    Route->>Rules: SELECT rules by tenant
    Route->>Records: load_facts
    Route->>Algo: evaluate(rules, facts, now)
    Route->>Holds: active_holds
    Route->>Disposals: disposal_approvals
    Tx-->>Route: commit
    Route-->>Client: 200 facts、decision、holds、disposals
```

**图示来源**
- [routes/retention.rs:196-330](file://crates/qms-api/src/routes/retention.rs#L196-L330)
- [routes/retention.rs:330-470](file://crates/qms-api/src/routes/retention.rs#L330-L470)
- [kernel/retention.rs:180-270](file://crates/qms-kernel/src/retention.rs#L180-L270)

API 路由采用 Axum 风格：每个入口函数接收 `State<AppState>`、`ReqCtx`、路径或查询参数以及请求体；需要写操作的请求先鉴权，再进入租户事务；成功时追加审计条目并提交事务。

## 详细组件分析

### 创建保留规则：`POST /api/v1/retention/rules`

#### 鉴权

需要 `Action::ConfigureRetention`。请求对象标记为 `RETENTION_RULE`。

#### 输入校验

| 请求字段 | 说明 | 默认行为 |
| --- | --- | --- |
| `record_category` | 必填 | 空字符串或缺失返回字段解析错误 |
| `regulation_ref` | 必填 | 空字符串或缺失返回字段解析错误 |
| `version` | 必填 | 必须 ≥1，否则返回验证错误 |
| `months_after_shelf_life` | 可选 | 省略或负值不视为有效声明 |
| `minimum_years` | 可选 | 省略或负值不视为有效声明 |
| `product_ref` | 可选 | 可为空 |
| `entity_ref` | 可选 | 可为空 |
| `dry_run` | 可选 | 预演不会持久化 |

若两项保留声明都为空、负值或不提供，则返回冲突错误 `RETENTION_RULE_INVALID`。真正的一致性校验由数据库约束处理，插入失败时路由将 SQL 错误码 `23505` 转换为 `RETENTION_RULE_VERSION_EXISTS`。

#### 事务与审计

成功后写入 `retention_rules`，随后写入名为 `RETENTION_RULE_REGISTERED` 的审计条目，内容包含 `retention_rule_id`、`record_category`、`product_ref`、`entity_ref`、`regulation_ref`、`version`、`months_after_shelf_life` 和 `minimum_years`。

#### curl 示例

```bash
curl -X POST https://example.com/api/v1/retention/rules \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "record_category": "INCOMING_INSPECTION",
    "regulation_ref": "S3-50-51",
    "version": 1,
    "months_after_shelf_life": 6,
    "product_ref": "PROD-001",
    "entity_ref": "ORG-ABC"
  }'
```

#### 流程图

```mermaid
flowchart TD
    Start(["开始"]) --> Parse["解析请求体"]
    Parse --> Auth{"权限 ConfigureRetention"}
    Auth -->|否| Deny["拒绝鉴权"]
    Auth -->|是| CheckVersion["校验 version ≥ 1"]
    CheckVersion --> Requirements["检查至少一项非负保留声明"]
    Requirements --> Insert["插入 retention_rules"]
    Insert --> Unique{"唯一约束成功？"}
    Unique -->|否| Conflict["返回 RETENTION_RULE_VERSION_EXISTS"]
    Unique -->|是| Audit["写入 RETENTION_RULE_REGISTERED 审计"]
    Audit --> DryRun{"dry_run 为真？"}
    DryRun -->|是| Preview["返回预览且不提交"]
    DryRun -->|否| Commit["提交事务并返回 201"]
```

**图示来源**
- [routes/retention.rs:330-430](file://crates/qms-api/src/routes/retention.rs#L330-L430)

**本节来源**
- [routes/retention.rs:330-430](file://crates/qms-api/src/routes/retention.rs#L330-L430)
- [20261205000008_retention.sql:9-30](file://migrations/20261205000008_retention.sql#L9-L30)

### 列出保留规则：`GET /api/v1/retention/rules?limit=N`

#### 鉴权

只需要 `Action::Read`，对象标记仍为 `RETENTION_RULE`。

#### 分页

`limit` 使用统一的查询解析器，默认 100，上限 500。结果按 `created_at DESC` 排序。

#### 响应格式

响应体是一个对象，其中 `items` 是保留规则数组。每条规则包含 `id`、`tenant_id`、`record_category`、`product_ref`、`entity_ref`、`regulation_ref`、`version`、`months_after_shelf_life`、`minimum_years`、`created_by_actor_id` 和 `created_at`。

#### curl 示例

```bash
curl 'https://example.com/api/v1/retention/rules?limit=200' \
  -H "Authorization: Bearer $TOKEN"
```

**本节来源**
- [routes/retention.rs:430-460](file://crates/qms-api/src/routes/retention.rs#L430-L460)

### 评估对象：`GET /api/v1/retention/objects/{object_type}/{object_id}`

#### 支持的对象类型

仅允许 `OBJECT_RECORD` 或 `SOURCE_RECORD`，其他类型返回 `RETENTION_OBJECT_TYPE_UNSUPPORTED`。

#### FACTS 数据来源

对于 `OBJECT_RECORD`，读取 `object_records` 中的 `payload`、`object_type` 和 `created_at`。如果记录不存在或不属于当前租户，返回 `RETENTION_OBJECT_NOT_FOUND`。

对于 `SOURCE_RECORD`，读取：

- 最新版本的 `payload`；
- 最早版本的 `occurred_at` 作为 `recorded_at`。

若最新版本不存在或最早发生时间不存在，同样返回 `RETENTION_OBJECT_NOT_FOUND`。

随后分别查询 `retention_holds` 判断是否存在未释放的法律保全或未结调查。

`record_category` 的获取顺序是记录 `payload.record_category`，其次回退到链接对象的 `object_type`。

#### evaluate 调用

服务端先加载全部租户规则，再调用内核评估函数，然后读取当前活跃保全与历史处置审批。

#### 响应结构

| 字段 | 含义 |
| --- | --- |
| `object_type` | 对象类型 |
| `object_id` | 对象 UUID |
| `facts` | RecordFacts |
| `decision` | RetentionDecision |
| `holds` | 未释放保全数组 |
| `disposals` | 处置审批数组 |

#### curl 示例

```bash
curl 'https://example.com/api/v1/retention/objects/OBJECT_RECORD/a1b2c3d4-e5f6-7890-abcd-ef1234567890' \
  -H "Authorization: Bearer $TOKEN"
```

**本节来源**
- [routes/retention.rs:90-195](file://crates/qms-api/src/routes/retention.rs#L90-L195)
- [routes/retention.rs:196-260](file://crates/qms-api/src/routes/retention.rs#L196-L260)
- [routes/retention.rs:460-520](file://crates/qms-api/src/routes/retention.rs#L460-L520)
- [kernel/retention.rs:56-70](file://crates/qms-kernel/src/retention.rs#L56-L70)

### 放置保全：`POST /api/v1/retention/holds`

#### 输入

| 字段 | 说明 |
| --- | --- |
| `object_type` | 对象类型，需先校验是否存在 |
| `object_id` | 对象 UUID |
| `hold_kind` | `LEGAL_HOLD` 或 `INVESTIGATION` |
| `reason` | 保全原因 |

#### 前置条件

必须先执行 `load_facts`。如果记录不存在，持保失败。这是防止对虚假对象留下永久保全的关键步骤。

#### 保存与审计

成功后向 `retention_holds` 插入一行，设置 `placed_by_actor_id` 和 `placed_at`，`released_at`、`released_by_actor_id`、`release_reason` 保持 NULL。审计事件为 `RETENTION_HOLD_PLACED`。

#### curl 示例

```bash
curl -X POST https://example.com/api/v1/retention/holds \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "object_type": "OBJECT_RECORD",
    "object_id": "a1b2c3d4-e5f6-7890-abcd-ef1234567890",
    "hold_kind": "INVESTIGATION",
    "reason": "监管调查尚未结案"
  }'
```

**本节来源**
- [routes/retention.rs:520-600](file://crates/qms-api/src/routes/retention.rs#L520-L600)
- [20261205000008_retention.sql:31-45](file://migrations/20261205000008_retention.sql#L31-L45)

### 释放保全：`POST /api/v1/retention/holds/{id}/release`

#### 悲观锁定

释放接口先执行 `SELECT ... FOR UPDATE`，在同一租户和主键范围内阻塞并发更新。这避免了两个管理员同时释放同一保全的竞争问题。

#### already released 处理

如果目标行的 `released_at` 已有值，接口立即返回 `RETENTION_HOLD_ALREADY_RELEASED`，且已持有锁的行会随事务终止而释放。

#### 释放结果

成功时更新 `released_at`、`released_by_actor_id`、`release_reason`，并写入 `RETENTION_HOLD_RELEASED` 审计事件。

#### curl 示例

```bash
curl -X POST https://example.com/api/v1/retention/holds/hold-id-here/release \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{ "reason": "调查已结案，解除保全" }'
```

**本节来源**
- [routes/retention.rs:600-690](file://crates/qms-api/src/routes/retention.rs#L600-L690)

### 批准处置：`POST /api/v1/retention/disposals`

#### 鉴权

需要 `Action::ApproveDisposal`。

#### 评估优先级

批准后再次执行完整的 `evaluate_object`，包括重新计算当前时间下的决策。这样处置记录反映的是批准时刻的真实保留状态，而不是调用方提供的历史状态。

#### blocked 分支

如果 `disposable` 为假，接口返回 409 冲突错误 `RETENTION_DISPOSAL_BLOCKED`，并在响应详情中包含所有阻断原因的 `code` 与 `message`。

#### 已到期分支

处置通过后：

1. 从 `decision.retain_until` 取出最长保留截止时间；
2. 序列化 `applied_rules`；
3. 插入 `retention_disposals`；
4. 写入 `RETENTION_DISPOSAL_APPROVED` 审计条目；
5. 返回 `CREATED`。

即使处置获批，系统也不会删除证据。测试脚本明确断言 `getObjectRecord` 仍能读到原记录。

#### curl 示例

```bash
curl -X POST https://example.com/api/v1/retention/disposals \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "object_type": "OBJECT_RECORD",
    "object_id": "a1b2c3d4-e5f6-7890-abcd-ef1234567890",
    "reason": "保留期已满且调查已结案"
  }'
```

**本节来源**
- [routes/retention.rs:690-766](file://crates/qms-api/src/routes/retention.rs#L690-L766)

### 核心评估算法

```mermaid
flowchart TD
    Entry(["evaluate(rules, facts, now)"]) --> Category{"category 是否为空"}
    Category -->|是| Unknown["阻断：RETENTION_RECORD_CATEGORY_UNKNOWN"]
    Category -->|否| ScopeFilter["过滤 record_category 适用的规则"]
    ScopeFilter --> Dedup["按 scope_key 保留最高 version"]
    Dedup --> Any{"是否存在适用规则"}
    Any -->|否| NoRule["阻断：RETENTION_NO_APPLICABLE_RULE"]
    Any -->|是| ProcessRules["逐条处理规则"]
    ProcessRules --> MonthCheck["months_after_shelf_life：shift(shelf_life_end, months)"]
    ProcessRules --> YearCheck["minimum_years：shift(recorded_at, years*12)"]
    MonthCheck --> Deadline["合并得到单个规则 deadline"]
    YearCheck --> Deadline
    Deadline --> Longest["保留最长 retain_until 和 applied_rules"]
    Longest --> LegalHold{"存在 legal_hold"}
    LegalHold -->|是| BlockHold["阻断：RETENTION_LEGAL_HOLD"]
    LegalHold -->|否| Investigation{"存在 investigation_open"}
    Investigation -->|是| BlockInv["阻断：RETENTION_INVESTIGATION_OPEN"]
    Investigation -->|否| Elapsed{"当前时间早于 retain_until"}
    Elapsed -->|是| NotElapsed["阻断：RETENTION_NOT_ELAPSED"]
    Elapsed -->|否| Disposable["disposable = true"]
    BlockHold --> End(["返回 decision"])
    BlockInv --> End
    NotElapsed --> End
    Disposable --> End
```

**图示来源**
- [kernel/retention.rs:180-270](file://crates/qms-kernel/src/retention.rs#L180-L270)

#### 关键算法细节

1. **Scope 内只保留最新版规则**  
   规则通过 `(record_category, product_ref, entity_ref, regulation_ref)` 形成范围键，相同范围只保留 `version` 较大的项。这防止被废弃的版本延长或缩短当前保留要求。

2. **所有适用规则都要满足**  
   `longest deadline wins` 是“全部满足”的实现方式：多个规则的截止时间取最晚者，任何较短的期限都不会提前放行。

3. **按月推进的 shift 函数**  
   `shift(base, months)` 先把年月换算成从公元元年起的月份总数，再除以 12 得出目标年和当月。为保证月末日期有效，它取 `base.day().min(目标月天数)`，因此 1 月 31 日加一个月通常落在目标月的最后一天。

4. **shelf life 未知时的处理**  
   如果规则要求 `months_after_shelf_life` 但 `facts.shelf_life_end` 为空，规则被视为无效并产生 `RETENTION_SHELF_LIFE_UNKNOWN` 阻断。此时规则不会贡献有效 deadline。

5. **最后才加入 RetentionNotElapsed**  
   只有在没有其他阻断时，才会根据当前时间与 `retain_until` 的关系追加 `RETENTION_NOT_ELAPSED`。

**本节来源**
- [kernel/retention.rs:180-270](file://crates/qms-kernel/src/retention.rs#L180-L270)

## 依赖关系分析

```mermaid
classDiagram
    class RetentionRule {
        +string record_category
        +string product_ref
        +string entity_ref
        +string regulation_ref
        +int32 version
        +int64 months_after_shelf_life
        +int64 minimum_years
        +applies_to(facts, category) bool
        +scope_key() tuple
        +declares_a_requirement() bool
    }

    class RecordFacts {
        +string record_category
        +string product_ref
        +string entity_ref
        +datetime recorded_at
        +datetime shelf_life_end
        +bool legal_hold
        +bool investigation_open
    }

    class RetentionBlocker {
        +code() string
        +message() string
    }

    class AppliedRule {
        +string regulation_ref
        +int32 version
        +datetime retain_until
    }

    class RetentionDecision {
        +datetime retain_until
        +bool disposable
        +list blockers
        +list applied_rules
    }

    class EvaluationApi {
        +create_rule()
        +list_rules()
        +evaluate_object_endpoint()
        +place_hold()
        +release_hold()
        +approve_disposal()
        +load_facts()
        +load_rules()
        +active_holds()
        +disposal_approvals()
    }

    EvaluationApi --> RetentionRule : "装载"
    EvaluationApi --> RecordFacts : "构造"
    EvaluationApi --> RetentionDecision : "生成"
    RetentionDecision --> RetentionBlocker : "包含"
    RetentionDecision --> AppliedRule : "包含"
```

**图示来源**
- [kernel/retention.rs:12-156](file://crates/qms-kernel/src/retention.rs#L12-L156)
- [routes/retention.rs:1-40](file://crates/qms-api/src/routes/retention.rs#L1-L40)
- [routes/retention.rs:230-330](file://crates/qms-api/src/routes/retention.rs#L230-L330)

### 外部依赖链

| 依赖 | 作用 |
| --- | --- |
| `qms_kernel::gate::Action` | 配置保留、读取规则和批准处置所需权限 |
| `sqlx` | PostgreSQL 查询和事务控制 |
| `chrono` | UTC 时间、RFC3339 解析和按月日期算术 |
| `serde_json` | 审计负载、响应体和 `applied_rules` 序列化 |
| `uuid` | 规则、保全、处置 ID |

数据库层面，三张表均启用行级安全，并通过 `tenant_id` 和 `qms_current_tenant()` 实现多租户隔离。

**本节来源**
- [routes/retention.rs:1-40](file://crates/qms-api/src/routes/retention.rs#L1-L40)
- [20261205000008_retention.sql:47-87](file://migrations/20261205000008_retention.sql#L47-L87)

## 性能考虑

1. **规则全量加载**  
   每次保留评估都会拉取租户全部 `retention_rules`。如果未来单租户保留规则数量增长到数千条，应改为按 `record_category` 过滤后再在应用层去重。

2. **唯一索引高效**  
   `retention_rules_scope_version_idx` 已将六列组合建立唯一索引，重复创建规则会在索引层快速失败。

3. **`FOR UPDATE` 行锁代价可控**  
   释放保全能精确锁定单行，但在高并发下会串行化同一保全的释放操作。由于释放通常是管理员低频操作，这是可接受的取舍。

4. **`ACTIVE HOLDS` 与 `DISPOSALS` 查询**  
   两张表都有 `(tenant_id, object_type, object_id)` 索引，查询成本为常数级。

5. **`limit` 上限**  
   规则列表使用默认 100、最大 500，避免一次返回全库规则集。

[本节未直接分析具体代码片段，仅提供通用优化建议]

## 故障排查指南

| 症状 | 可能原因 | 处理方法 |
| --- | --- | --- |
| 创建规则返回 `RETENTION_RULE_INVALID` | `months_after_shelf_life` 和 `minimum_years` 都是负值或未提供 | 至少提供一个非负保留要求 |
| 创建规则返回 `RETENTION_RULE_VERSION_EXISTS` | 相同范围 + 法规 + 版本已存在 | 递增 `version`，或修改范围键 |
| 评估返回 `RETENTION_OBJECT_TYPE_UNSUPPORTED` | `object_type` 不是 `OBJECT_RECORD` 或 `SOURCE_RECORD` | 改用受支持类型 |
| 评估返回 `RETENTION_OBJECT_NOT_FOUND` | 记录不存在、无版本或不属于当前租户 | 用正确的 `tenant_id` 和对象 ID 重试 |
| 处置返回 `RETENTION_DISPOSAL_BLOCKED` | `disposable` 为假 | 查看响应 `blockers` 详情 |
| 释放保全返回 `RETENTION_HOLD_ALREADY_RELEASED` | 该行已经有 `released_at` | 不得重复释放；确认使用的 `hold_id` 是否正确 |
| 法律保全或调查长期阻止到期 | 仍存在 `held_at IS NULL` 的对应保全 | 用 `/holds/{id}/release` 释放，并提供原因 |
| 调查结束后仍然无法处置 | 保留期仍未达到 `retain_until` | 等待 `RETENTION_NOT_ELAPSED` 中的截止时间 |

CAPA 和召回联动的主要影响点在 `investigation_open` 上：只要 `retention_holds` 中存在类型为 `INVESTIGATION` 且未释放的行，评估就会加入 `RETENTION_INVESTIGATION_OPEN` 阻断，从而阻止保留到期和处置审批。

端到端测试还验证了 Agent 不能配置保留规则，也不能批准处置。这体现为 `ConfigureRetention` 或 `ApproveDisposal` 权限失败。

**本节来源**
- [routes/retention.rs:330-430](file://crates/qms-api/src/routes/retention.rs#L330-L430)
- [routes/retention.rs:520-600](file://crates/qms-api/src/routes/retention.rs#L520-L600)
- [routes/retention.rs:600-690](file://crates/qms-api/src/routes/retention.rs#L600-L690)
- [routes/retention.rs:690-766](file://crates/qms-api/src/routes/retention.rs#L690-L766)
- [e2e/retention.spec.ts:1-200](file://apps/web/e2e/retention.spec.ts#L1-L200)

## 结论

这套保留 API 把“能否处置证据”的决策拆成四层：

1. **分类层**：规则按记录类别、产品和主体分域，并按法规版本生效。
2. **事实层**：保留期基线来自记录本身，调用方无法伪造。
3. **评估层**：同一范围只保留最新规则，多条适用规则的最长截止日期胜出；shelf life 未知、类别未知、法律保全、调查未结或保留期未满都会成为阻断原因。
4. **处置层**：`RETENTION_DISPOSAL_BLOCKED` 暴露具体阻断原因；批准后写入审计记录和数据，但不删除任何证据。

如果后续要扩展规模，建议优先调整规则加载策略、补充单元测试覆盖月末偏移和跨年边界，并继续保持 `FOR UPDATE` 释放等并发敏感操作的显式锁定策略。

[本节为总结性内容，未直接分析具体代码片段]