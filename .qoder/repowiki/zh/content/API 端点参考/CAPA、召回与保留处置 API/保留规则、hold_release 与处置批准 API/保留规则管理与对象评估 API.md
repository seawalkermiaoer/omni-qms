# 保留规则管理与对象评估 API

<cite>
**本文引用的文件**   
- [crates/qms-api/src/routes/retention.rs](file://crates/qms-api/src/routes/retention.rs)
- [crates/qms-kernel/src/retention.rs](file://crates/qms-kernel/src/retention.rs)
- [crates/qms-api/tests/retention.rs](file://crates/qms-api/tests/retention.rs)
- [migrations/20261205000008_retention.sql](file://migrations/20261205000008_retention.sql)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细端点分析](#详细端点分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介

本 API 用于管理合规数据“保留（Retention）”要求：管理员为不同的记录类别、产品与主体注册受法规版本约束的保留期规则，并据此对实体对象执行可处置性评估。该功能不是系统级统一保留期，而是“多规则、按版本、按范围”的组合策略；只有当所有适用规则都被满足，且没有任何未释放的法律保全或未结束调查时，对象才可被处置。处置审批只记录审计轨迹，不会删除任何原始证据。

文档聚焦三个端点：

- `POST /api/v1/retention/rules`：注册保留规则。
- `GET /api/v1/retention/rules?limit=N`：列出租户内全部保留规则。
- `GET /api/v1/retention/objects/{object_type}/{object_id}`：加载对象事实与规则，调用内核评估并返回处置决策。

同时说明错误码、dry-run 预览、按月推进语义、以及因 `INVESTIGATION` hold 导致 `disposable=false` 的关键联动路径。

## 项目结构

保留相关能力由两层组成：API 层处理 HTTP 协议、鉴权、入参校验、事务与 JSON 序列化；内核层提供纯函数式保留评估算法。持久化通过 Postgres 迁移表完成，包括规则表、保留 hold 表与处置审批表。

```mermaid
graph TB
    Client["客户端或外部系统"] --> Api["HTTP API 路由<br/>POST GET /retention/*"]
    Api --> Auth["权限控制<br/>Action::Read / Action::ConfigureRetention"]
    Api --> Tx["Postgres 事务上下文"]
    Api --> Kernel["保留评估内核<br/>evaluate / RecordFacts / RetentionRule"]
    Kernel --> Rules["retention_rules 表"]
    Kernel --> Holds["retention_holds 表"]
    Kernel --> Disposals["retention_disposals 表"]
    Api --> Audit["审计写入<br/>RETENTION_RULE_REGISTERED 等"]
```

**图表来源**
- [crates/qms-api/src/routes/retention.rs:330-420](file://crates/qms-api/src/routes/retention.rs#L330-L420)
- [crates/qms-api/src/routes/retention.rs:421-476](file://crates/qms-api/src/routes/retention.rs#L421-L476)
- [crates/qms-kernel/src/retention.rs:197-270](file://crates/qms-kernel/src/retention.rs#L197-L270)
- [migrations/20261205000008_retention.sql:12-87](file://migrations/20261205000008_retention.sql#L12-L87)

**本节来源**
- [crates/qms-api/src/routes/retention.rs:1-50](file://crates/qms-api/src/routes/retention.rs#L1-L50)
- [crates/qms-kernel/src/retention.rs:1-20](file://crates/qms-kernel/src/retention.rs#L1-L20)
- [migrations/20261205000008_retention.sql:1-87](file://migrations/20261205000008_retention.sql#L1-L87)

## 核心组件

### 保留规则数据结构

保留规则按记录类别、可选产品引用与主体引用、法规引用以及版本号构成范围。它声明两种保留要求之一：距货架期结束的月数，或自记录创建日起的最小年数。

| 字段 | 类型 | 必填 | 含义 |
| --- | --- | --- | --- |
| `record_category` | 字符串 | 是 | 记录类别，决定规则是否匹配事实中的分类。 |
| `product_ref` | 字符串 | 否 | 可选产品限定。为空串时等价于不限定产品。 |
| `entity_ref` | 字符串 | 否 | 可选主体限定。为空串时等价于不限定主体。 |
| `regulation_ref` | 字符串 | 是 | 该规则所依据的法规标识，用于唯一确定 scope 及失败消息。 |
| `version` | 整数 | 是 | 版本，必须 ≥ 1。同一 scope 下不可重复。 |
| `months_after_shelf_life` | 非负整数 | 至少一个 | 以货架期结束为基准向后推的月数。 |
| `minimum_years` | 非负整数 | 至少一个 | 以记录创建时间为基准推过的最小年数。 |
| `dry_run` | 布尔值 | 否 | 请求预览；不持久化但返回带 `"dry_run": true` 的响应。 |

其中 JSON schema 必须把数据库中的 NULL 映射为空字符串。这一点由唯一索引 `COALESCE(product_ref, '') + COALESCE(entity_ref, '')` 表达，从而让 NULL 与空字符串在同一范围维度上等效。

**本节来源**
- [crates/qms-api/src/routes/retention.rs:1-50](file://crates/qms-api/src/routes/retention.rs#L1-L50)
- [migrations/20261205000008_retention.sql:12-34](file://migrations/20261205000008_retention.sql#L12-L34)

### 评估事实

评估事实不是由调用方随意传入，而是由 API 从实际存储的对象中读取。这样调用方无法通过更短的类别或更早的货架期来缩短保留期。

| 字段 | 类型 | 读取位置 |
| --- | --- | --- |
| `record_category` | 可选字符串 | 优先取 payload 中的 `record_category`，回退到记录的 `linked_object_type` 或 `category`。 |
| `product_ref` | 可选字符串 | payload 中的 `product_ref`，不存在则保持为空。 |
| `entity_ref` | 可选字符串 | payload 中的 `entity_ref`，不存在则保持为空。 |
| `recorded_at` | UTC 时间 | `OBJECT_RECORD` 使用 `created_at`；`SOURCE_RECORD` 使用首版 `occurred_at`。 |
| `shelf_life_end` | 可选 RFC3339 时间 | payload 中的 `shelf_life_end` 经 RFC3339 解析。 |
| `legal_hold` | 布尔值 | `retention_holds` 中是否存在未释放且 `hold_kind = 'LEGAL_HOLD'` 的行。 |
| `investigation_open` | 布尔值 | `retention_holds` 中是否存在未释放且 `hold_kind = 'INVESTIGATION'` 的行。 |

**本节来源**
- [crates/qms-api/src/routes/retention.rs:104-217](file://crates/qms-api/src/routes/retention.rs#L104-L217)
- [crates/qms-kernel/src/retention.rs:76-86](file://crates/qms-kernel/src/retention.rs#L76-L86)

## 架构总览

下图展示创建规则、列出规则与评估单个对象的整体数据流。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Api as "保留 API 路由"
    participant Db as "Postgres 表"
    participant Kernel as "保留评估内核"

    Client->>Api: "POST /retention/rules"
    Api->>Db: "INSERT retention_rules"
    Db-->>Api: "插入结果或唯一约束冲突"
    Api->>Kernel: "无需内核即可完成注册"
    Api-->>Client: "CREATED 或 409 RETENTION_RULE_VERSION_EXISTS"

    Client->>Api: "GET /retention/rules?limit=N"
    Api->>Db: "SELECT retention_rules ORDER BY created_at DESC"
    Db-->>Api: "规则列表"
    Api-->>Client: "{ items }"

    Client->>Api: "GET /retention/objects/{type}/{id}"
    Api->>Db: "load_facts"
    Api->>Db: "load_rules"
    Api->>Kernel: "evaluate(rules, facts, now)"
    Kernel-->>Api: "RetentionDecision"
    Api->>Db: "active_holds 与 disposal_approvals"
    Api-->>Client: "{ object_type, object_id, facts, decision, holds, disposals }"
```

**图表来源**
- [crates/qms-api/src/routes/retention.rs:330-420](file://crates/qms-api/src/routes/retention.rs#L330-L420)
- [crates/qms-api/src/routes/retention.rs:421-476](file://crates/qms-api/src/routes/retention.rs#L421-L476)
- [crates/qms-kernel/src/retention.rs:197-270](file://crates/qms-kernel/src/retention.rs#L197-L270)

## 详细端点分析

### POST /api/v1/retention/rules

该端点用于注册一条受法规版本约束的保留规则。

#### 鉴权

- 要求权限 `Action::ConfigureRetention`。
- 资源类型为 `RETENTION_RULE`。
- 代理或无合法人类身份的行为会被拒绝，并在审计轨迹中产生对应安全事件。

#### 参数校验

| 字段 | 校验行为 |
| --- | --- |
| `record_category` | 必填；缺失时产生验证错误。 |
| `regulation_ref` | 必填；缺失时产生验证错误。 |
| `version` | 必填；必须 ≥ 1，否则返回普通验证错误，而不是业务错误码。 |
| `months_after_shelf_life` | 可选；允许为 null。 |
| `minimum_years` | 可选；允许为 null。 |
| 双零限制 | 两者都为 null 或都为负值时返回 `RETENTION_RULE_INVALID`，状态码 422。 |
| `product_ref` | 可选字符串。 |
| `entity_ref` | 可选字符串。 |
| `dry_run` | 若为真，提交前回滚事务，返回预览对象，并在顶层附加 `"dry_run": true`，状态码为 200。 |

特别注意 `months_after_shelf_life` 与 `minimum_years` 的“至少一个非负值”要求：只要两个候选值都小于 0，或者都不存在，就判定为无效的保留要求。

#### 唯一约束与 409

唯一组合键为：

- `tenant_id`
- `record_category`
- `COALESCE(product_ref, '')`
- `COALESCE(entity_ref, '')`
- `regulation_ref`
- `version`

当 PG 插入命中约束 `23505` 时，API 会回滚无效事务并返回：

- 状态码：409
- 错误码：`RETENTION_RULE_VERSION_EXISTS`
- message：`this regulation version is already registered for the same scope`

#### 成功与 dry-run 返回

成功插入后默认返回状态码 201，响应体包含已插入规则的完整字段。dry-run 模式不写入 `retention_rules`，但仍生成 uuid 并使用相同结构返回，额外带有 `"dry_run": true`。

#### curl 示例

```bash
curl -X POST https://qms.example.com/api/v1/retention/rules \
  -H "Authorization: Bearer $TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "record_category": "INCOMING_INSPECTION",
    "regulation_ref": "S3-50-51",
    "version": 1,
    "months_after_shelf_life": 6,
    "minimum_years": null,
    "product_ref": "PROD-RET-1",
    "entity_ref": null,
    "dry_run": false
  }'
```

注册第二条不同法规版本的规则只需改变 `regulation_ref`；即使 category、产品与主体完全相同，也不违反唯一约束。

#### 失败流程

```mermaid
flowchart TD
    Start(["接收 POST /retention/rules"]) --> Auth["校验 Action::ConfigureRetention"]
    Auth --> Required["校验 record_category 与 regulation_ref"]
    Required --> VersionCheck["校验 version ≥ 1"]
    VersionCheck --> RequirementCheck{"是否存在非负的<br/>months_after_shelf_life 或 minimum_years"}
    RequirementCheck -->|否| Invalid["返回 422 RETENTION_RULE_INVALID"]
    RequirementCheck -->|是| DRY{"dry_run 为真？"}
    DRY -->|是| Preview["生成预览并附加 dry_run:true<br/>状态码 200"]
    DRY -->|否| Insert["INSERT retention_rules"]
    Insert --> UniqueCheck{"命中 23505?"}
    UniqueCheck -->|是| Conflict["回滚事务<br/>返回 409 RETENTION_RULE_VERSION_EXISTS"]
    UniqueCheck -->|否| Commit["提交事务并写入审计"]
    Commit --> Created["返回 201 CREATED"]
    Invalid --> End(["结束"])
    Preview --> End
    Conflict --> End
    Created --> End
```

**图表来源**
- [crates/qms-api/src/routes/retention.rs:330-420](file://crates/qms-api/src/routes/retention.rs#L330-L420)

**本节来源**
- [crates/qms-api/src/routes/retention.rs:330-420](file://crates/qms-api/src/routes/retention.rs#L330-L420)
- [migrations/20261205000008_retention.sql:12-34](file://migrations/20261205000008_retention.sql#L12-L34)

### GET /api/v1/retention/rules?limit=N

该端点列出当前租户的所有保留规则。

| 项目 | 行为 |
| --- | --- |
| 权限 | `Action::Read`，资源类型为 `RETENTION_RULE`。 |
| `limit` | 查询参数；默认 100，上限 500。 |
| 排序 | `created_at DESC`。 |
| 返回包装 | `{ items: [...] }`。 |
| 条目字段 | `id`、`tenant_id`、`record_category`、`product_ref`、`entity_ref`、`regulation_ref`、`version`、`months_after_shelf_life`、`minimum_years`、`created_by_actor_id`、`created_at`。 |

分页采用前端固定长度截断；如果希望获取超出 500 条的记录，应结合外部 ID 或业务时间窗口实现分页。服务端不做连续游标分页。

#### curl 示例

```bash
curl -G "https://qms.example.com/api/v1/retention/rules" \
  --data-urlencode "limit=50" \
  -H "Authorization: Bearer $TOKEN"
```

**本节来源**
- [crates/qms-api/src/routes/retention.rs:421-445](file://crates/qms-api/src/routes/retention.rs#L421-L445)

### GET /api/v1/retention/objects/{object_type}/{object_id}

该端点是保留到期评估的核心入口。它不修改数据，只负责构造事实、应用规则、汇总 holds 与审批记录，并返回是否可处置。

#### 授权

- 权限：`Action::Read`。
- 资源类型：动态使用 URL 中的 `object_type`。
- 资源标识：URL 中的 `object_id`。

#### object_type 取值

| `object_type` | 数据来源 |
| --- | --- |
| `OBJECT_RECORD` | 从 `object_records.payload.created_at` 取得创建时间；payload 中解析类别、产品、主体与货架期。 |
| `SOURCE_RECORD` | 取最新 `source_record_versions.payload` 作为事实载荷，取首版 `occurred_at` 作为记录时间；类别先取自 payload，再回退到 `linked_object_type`。 |

其他取值返回：

- 状态码：404
- 错误码：`RETENTION_OBJECT_TYPE_UNSUPPORTED`

记录不存在时返回 `RETENTION_OBJECT_NOT_FOUND`。

#### 评估流程

```mermaid
flowchart TD
    Start(["接收 GET /retention/objects/{type}/{id}"]) --> TypeCheck{"object_type 是否为<br/>OBJECT_RECORD 或 SOURCE_RECORD"}
    TypeCheck -->|否| TypeError["返回 404 RETENTION_OBJECT_TYPE_UNSUPPORTED"]
    TypeCheck --> LoadFacts["load_facts 构造 RecordFacts"]
    LoadFacts --> FactsOk{"对象是否存在"}
    FactsOk -->|否| NotFound["返回 404 RETENTION_OBJECT_NOT_FOUND"]
    FactsOk --> LoadRules["加载 tenant 内所有 retention_rules"]
    LoadRules --> Evaluate["调用 evaluate(rules, facts, now)"]
    Evaluate --> Holds["查询未释放 retention_holds"]
    Holds --> Disposal["查询 retention_disposals"]
    Disposal --> Response["返回 object_type、object_id、facts、decision、holds、disposals"]
    TypeError --> End(["结束"])
    NotFound --> End
    Response --> End
```

**图表来源**
- [crates/qms-api/src/routes/retention.rs:104-217](file://crates/qms-api/src/routes/retention.rs#L104-L217)
- [crates/qms-api/src/routes/retention.rs:421-476](file://crates/qms-api/src/routes/retention.rs#L421-L476)

#### response 结构

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `object_type` | 字符串 | 入参对象类型。 |
| `object_id` | 字符串 | 入参对象标识。 |
| `facts` | 对象 | 来自对象的分类、产品、主体、记录时间、货架期、法律保全与调查标记。 |
| `decision` | 对象 | 见下表。 |
| `holds` | 数组 | 所有 `released_at IS NULL` 的保留 hold。 |
| `disposals` | 数组 | 针对该对象的处置审批。 |

`decision` 字段：

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `retain_until` | 可选时间 | 最长保留截止日期。 |
| `disposable` | 布尔值 | 无任何 blocker 时为 true。 |
| `blockers` | 数组 | 每个条目含 `code` 与 `message`。 |
| `applied_rules` | 数组 | 每个条目含 `regulation_ref`、`version` 与产生的 `retain_until`。 |

#### curl 示例

```bash
curl "https://qms.example.com/api/v1/retention/objects/OBJECT_RECORD/<object_id>" \
  -H "Authorization: Bearer $TOKEN"

curl "https://qms.example.com/api/v1/retention/objects/SOURCE_RECORD/<object_id>" \
  -H "Authorization: Bearer $TOKEN"
```

**本节来源**
- [crates/qms-api/src/routes/retention.rs:104-217](file://crates/qms-api/src/routes/retention.rs#L104-L217)
- [crates/qms-api/src/routes/retention.rs:421-476](file://crates/qms-api/src/routes/retention.rs#L421-L476)

### 核心算法：evaluate

`evaluate(rules, facts, now)` 是纯计算模块，不含 I/O。其关键语义如下。

1. **按 scope 取最新版**  
   scope 是 `(record_category, product_ref, entity_ref, regulation_ref)`。同一 scope 内，`latest` 集合中保留版本号更高的 rule，因此旧版本不会影响最终保留期。

2. **仅考虑适用于当前分类的规则**  
   若规则指定了 `product_ref` 或 `entity_ref`，则事实中的对应字段必须相等；否则该规则不适用。

3. **所有适用规则都必须满足**  
   每个适用的规则都可能产生 `applied_rules` 条目。若有规则既不声明 `months_after_shelf_life` 也不声明 `minimum_years`，就会增加 `RuleInvalid` blocker，但该 rule 不会产生有效 deadline。

4. **取最长 retain_until**  
   - `months_after_shelf_life` 用 `shift(shelf_life_end, months)` 按月推进。
   - `minimum_years` 用 `shift(recorded_at, years * 12)` 计算，并与已有 deadline 取较晚者。
   - 所有 deadlines 中最长者成为 `retain_until`。

5. **按月推进与月末语义**  
   例如 1 月 31 日加一个月，不应落到 2 月的第 31 日，而应回退到 2 月最后一天。这是通过“下一月第一天减一天”推导当月最大日期实现的。

6. **未知保留条件失败关闭**  
   - `record_category` 未知：返回 `RecordCategoryUnknown`。
   - 某规则使用 shelf life 但 `shelf_life_end` 为空：返回 `ShelfLifeUnknown { regulation_ref }`。
   - 无任何适用规则：返回 `NoApplicableRule`。
   - 没有 blockers 但 `now < retain_until`：返回 `RetentionNotElapsed { retain_until }`。

7. **保全与调查直接阻断**  
   若 `legal_hold` 为真，追加 `LegalHold`；若 `investigation_open` 为真，追加 `InvestigationOpen`。任一 blocker 都会使 `disposable=false`。

```mermaid
flowchart TD
    Start(["开始 evaluate"]) --> Category{"record_category 是否存在"}
    Category -->|否| UnknownCat["blockers += RecordCategoryUnknown"]
    Category -->|是| Filter["过滤 applies_to 的规则"]
    Filter --> Scope{"每个 scope 是否只保留最高 version"}
    Scope --> Empty{"是否有可用规则"}
    Empty -->|否| NoRule["blockers += NoApplicableRule"]
    Empty -->|是| PerRule{"规则是否声明有效需求"}
    PerRule -->|否| RuleInvalid["blockers += RuleInvalid"]
    PerRule -->|是| Deadline["按 shelf life 或 recorded_at 计算 deadline"]
    Deadline --> MaxDeadline["取所有 deadline 的最大值"]
    MaxDeadline --> Hold{"legal_hold ?"}
    Hold -->|是| LegalBlock["blockers += LegalHold"]
    Hold -->|否| Investigate{"investigation_open ?"}
    Investigate -->|是| InvestigationBlock["blockers += InvestigationOpen"]
    Investigate -->|否| Elapsed{"无 blocker 且 now >= retain_until ?"}
    Elapsed -->|否| NotElapsed["blockers += RetentionNotElapsed"]
    Elapsed -->|是| Done(["disposable=true"])
    UnknownCat --> Done
    NoRule --> Done
    RuleInvalid --> Done
    LegalBlock --> Done
    InvestigationBlock --> Done
    NotElapsed --> Done
```

**图表来源**
- [crates/qms-kernel/src/retention.rs:20-75](file://crates/qms-kernel/src/retention.rs#L20-L75)
- [crates/qms-kernel/src/retention.rs:197-270](file://crates/qms-kernel/src/retention.rs#L197-L270)

**本节来源**
- [crates/qms-kernel/src/retention.rs:20-75](file://crates/qms-kernel/src/retention.rs#L20-L75)
- [crates/qms-kernel/src/retention.rs:197-270](file://crates/qms-kernel/src/retention.rs#L197-L270)

## 依赖关系分析

API 层依赖以下组件：

- 鉴权器：`AuthorizeExt` 与 `Action`。
- 请求工具：`parse_body`、`req_str`、`opt_str`、`opt_i64`、`parse_uuid`、`LimitQuery`、`dry_run`。
- 事务：`begin_tenant`、`append_audit`、`Tx`。
- 内核：`evaluate`、`RecordFacts`、`RetentionRule`、`RetentionBlocker`、`RetentionDecision`。
- 持久化：`retention_rules`、`retention_holds`、`retention_disposals`。

内核自身不依赖数据库；它只接收规则切片、事实快照与当前时间，返回确定性评估结果。这种边界使得评估逻辑可以被单元测试、API 测试与未来的离线批处理共同复用。

```mermaid
graph LR
    Route["retention.rs 路由"] --> Auth["Action 鉴权"]
    Route --> Schema["req_str/opt_str/req_i64/dry_run"]
    Route --> Tx["begin_tenant/append_audit"]
    Route --> Kernel["crate qms_kernel::retention"]
    Kernel --> Rules["retention_rules"]
    Kernel --> Holds["retention_holds"]
    Kernel --> Disposals["retention_disposals"]
```

**图表来源**
- [crates/qms-api/src/routes/retention.rs:1-50](file://crates/qms-api/src/routes/retention.rs#L1-L50)
- [crates/qms-kernel/src/retention.rs:1-20](file://crates/qms-kernel/src/retention.rs#L1-L20)
- [migrations/20261205000008_retention.sql:12-87](file://migrations/20261205000008_retention.sql#L12-L87)

**本节来源**
- [crates/qms-api/src/routes/retention.rs:1-50](file://crates/qms-api/src/routes/retention.rs#L1-L50)
- [crates/qms-kernel/src/retention.rs:1-75](file://crates/qms-kernel/src/retention.rs#L1-L75)

## 性能考量

- 规则列表查询使用 `ORDER BY created_at DESC LIMIT N`，默认排序已具备索引友好顺序；limit 上限 500 防止一次性返回过多规则。
- `load_rules` 每次评估都会加载租户内全部规则；在规则数量较少时开销较低。若未来规则规模增长，应考虑按 `record_category` 或 scope 预分片加载。
- `load_facts` 针对 `SOURCE_RECORD` 使用两个子查询分别获取最新版本载荷与首版发生时间，属于单条源记录内的局部聚合，成本可控。
- legal_hold 与 investigation_open 均使用 `EXISTS` 子查询，一旦找到匹配即短路，适合大多数对象不存在 active hold 的场景。
- 评估本身是 O(n) 遍历适用规则并按 scope 去重，时间复杂度随适用规则数量线性增长。

## 故障排查指南

### 常见错误码

| 错误码 | 状态码 | 触发场景 | 修复建议 |
| --- | --- | --- | --- |
| `AGENT_G3_REJECTED` | 403 | 非人类代理试图配置保留规则 | 改用获得保留配置权限的人类账户。 |
| `RETENTION_RULE_INVALID` | 422 | `record_category`、`regulation_ref`、`version` 缺失，`version < 1`，或缺少非负的保留要求 | 确保至少存在一个非负的 `months_after_shelf_life` 或 `minimum_years`，并把 version 设为 ≥ 1。 |
| `RETENTION_RULE_VERSION_EXISTS` | 409 | 同一 scope 和 version 已注册 | 升级 `version` 或调整 `product_ref`/`entity_ref`/`regulation_ref`。 |
| `RETENTION_OBJECT_TYPE_UNSUPPORTED` | 404 | `object_type` 不是 `OBJECT_RECORD` 或 `SOURCE_RECORD` | 使用支持的类型。 |
| `RETENTION_OBJECT_NOT_FOUND` | 404 | 对象不在本租户，或 source record 没有版本 | 确认租户、对象 id 与版本数据已同步。 |
| `RETENTION_DISPOSAL_BLOCKED` | 409 | 处置前 `disposable=false` | 检查 `blockers` 中 `RETENTION_NOT_ELAPSED`、`RETENTION_LEGAL_HOLD`、`RETENTION_INVESTIGATION_OPEN`、`RETENTION_NO_APPLICABLE_RULE` 或 `RETENTION_SHELF_LIFE_UNKNOWN`。 |

### 与调查 hold 的关键联动

保留保全是 CAPA 或召回事件进入调查阶段时的典型副作用。`hold_kind = 'INVESTIGATION'` 的行只要在 `retention_holds` 中处于 `released_at IS NULL` 状态，`evaluate` 就会设置 `investigation_open=true`，最终产生 `RetentionBlocker::InvestigationOpen`，使 `decision.disposable=false`。

这意味着：即便所有适用规则的保留期都已到期，只要调查尚未释放，对象仍不可处置。只有释放 hold 后，下次评估才可能得到 `disposable=true`，随后才能发起保留处置审批。

```mermaid
stateDiagram-v2
    [*] --> 等待保留期
    等待保留期 --> 保留期届满 : "now >= retain_until"
    保留期届满 --> 调查锁定 : "hold_kind = INVESTIGATION 且 released_at IS NULL"
    保留期届满 --> 可处置 : "无 blocker"
    调查锁定 --> 等待保留期 : "调查已关闭"
    等待保留期 --> 评估失败 : "shlef_life 未知或无适用规则"
    评估失败 --> 等待保留期 : "补全数据或补充规则"
```

**本节来源**
- [crates/qms-api/src/routes/retention.rs:104-217](file://crates/qms-api/src/routes/retention.rs#L104-L217)
- [crates/qms-api/src/routes/retention.rs:330-420](file://crates/qms-api/src/routes/retention.rs#L330-L420)
- [crates/qms-api/src/routes/retention.rs:421-476](file://crates/qms-api/src/routes/retention.rs#L421-L476)
- [crates/qms-kernel/src/retention.rs:110-160](file://crates/qms-kernel/src/retention.rs#L110-L160)
- [crates/qms-kernel/src/retention.rs:197-270](file://crates/qms-kernel/src/retention.rs#L197-L270)
- [crates/qms-api/tests/retention.rs:1-200](file://crates/qms-api/tests/retention.rs#L1-L200)

## 结论

保留 API 把“法规版本”“记录范围”和“事实来源”明确分离：规则注册只做范围与期限建模，对象评估则从真实对象数据读取事实，再通过纯函数式内核得出保守、可审计的保留决策。`MONTHS_AFTER_SHELF_LIFE` 的月末语义、`COALESCE` 空串映射、`CREATE UNIQUE INDEX` 的范围版本约束，以及对 legal hold 与 investigation open 的双重阻断，共同保证这条链路始终偏向数据保护而非提前处置。

对于使用者，最实用的三条经验是：

1. 永远为每条规则提供至少一个非负的保留要求，并把版本从 1 开始递增。
2. 评估 `SOURCE_RECORD` 时必须保证最新版本载荷和首版发生时间都已存在。
3. 出现 `disposable=false` 时优先检查 `blockers`，尤其是 `RETENTION_INVESTIGATION_OPEN`；调查未释放时，即使保留期已过也不允许处置。