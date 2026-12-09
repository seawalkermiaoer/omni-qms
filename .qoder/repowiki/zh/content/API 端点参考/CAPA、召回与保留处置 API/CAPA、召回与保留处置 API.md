# CAPA、召回与保留处置 API

<cite>
**本文引用的文件**   
- [quality.rs](file://crates/qms-api/src/routes/quality.rs)
- [retention.rs](file://crates/qms-api/src/routes/retention.rs)
- [capa.rs](file://crates/qms-kernel/src/capa.rs)
- [recall.rs](file://crates/qms-kernel/src/recall.rs)
- [recall_clocks.rs](file://crates/qms-kernel/src/recall_clocks.rs)
- [retention.rs](file://crates/qms-kernel/src/retention.rs)
- [20261205000006_recall_statutory.sql](file://migrations/20261205000006_recall_statutory.sql)
- [20261205000008_retention.sql](file://migrations/20261205000008_retention.sql)
- [mod.rs](file://crates/qms-api/src/routes/mod.rs)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细端点分析](#详细端点分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能注意事项](#性能注意事项)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介

本文面向质量系统后端提供的三类质量决策 API：

- **CAPA**：创建纠正预防计划，并在观察窗口结束后进行有效性评估。
- **召回**：创建召回案例、列出召回、提交批次回收量快照，以及计算法定里程碑与公告要求。
- **保留处置**：管理法规版本化的保留规则，评估记录对象，放置或释放法律保留，并批准保留期已满的记录处置。

所有请求都通过统一认证上下文和授权辅助函数处理，使用 tenant 隔离事务，并对拒绝、审计和事件投递做一致处理。这些 API 并不直接修改业务数据以外的系统状态；它们验证输入、执行领域规则、写入记录表，并通过 outbox 投递领域事件，再由外部 worker 持久化到下游系统。

## 项目结构

这三类接口主要位于两条链路中：

| 职责 | 主要实现位置 |
|---|---|
| HTTP 路由、鉴权、错误封装、tenant 事务 | `crates/qms-api/src/routes/quality.rs`、`crates/qms-api/src/routes/retention.rs`、`crates/qms-api/src/routes/mod.rs` |
| 领域校验、状态机、召回时钟、保留评估 | `crates/qms-kernel/src/capa.rs`、`crates/qms-kernel/src/recall.rs`、`crates/qms-kernel/src/recall_clocks.rs`、`crates/qms-kernel/src/retention.rs` |
| 数据库表与行级安全策略 | `migrations/20261205000006_recall_statutory.sql`、`migrations/20261205000008_retention.sql` |

API handler 负责解析 JSON、检查权限、执行领域函数，并在成功时插入或更新记录表、追加审计日志、投递 outbox 事件。Kernel 只负责纯领域逻辑，因此 CAPA 计划、召回数量平衡、召回时钟和保留决策都可以被测试单独验证。

```mermaid
flowchart TB
    Client["调用方"] --> Api["HTTP 路由层<br/>quality.rs / retention.rs"]
    Api --> Gate["认证与授权"]
    Gate --> KernelCapa["CAPA 领域规则"]
    Gate --> KernelRecall["召回数量与统计规则"]
    Gate --> KernelRetention["保留规则、hold 与处置"]
    Api --> Tx["tenant 事务"]
    Tx --> Db[("PostgreSQL")]
    Api --> Outbox["Outbox 领域事件"]
```

无图表来源说明；该图为整体调用关系概念图。

**节来源**
- [quality.rs:899-1647](file://crates/qms-api/src/routes/quality.rs#L899-L1647)
- [retention.rs:200-712](file://crates/qms-api/src/routes/retention.rs#L200-L712)
- [capa.rs:1-269](file://crates/qms-kernel/src/capa.rs#L1-L269)
- [recall.rs:1-200](file://crates/qms-kernel/src/recall.rs#L1-L200)
- [recall_clocks.rs:1-297](file://crates/qms-kernel/src/recall_clocks.rs#L1-L297)
- [retention.rs:1-270](file://crates/qms-kernel/src/retention.rs#L1-L270)

## 核心组件

### CAPA 计划与有效性

CAPA 使用以下生命周期状态：

- `OPEN`
- `IN_PROGRESS`
- `EFFECTIVENESS_REVIEW`
- `EFFECTIVE`
- `INEFFECTIVE`
- `REOPENED`
- `CLOSED`

创建计划时需要有效性准则、量化指标、根本原因、根因证据、独立审阅者、观察窗口以及到期日。审阅者不能等于负责人；观察窗口结束必须晚于开始时间。有效性评估只能在 `IN_PROGRESS` 或 `EFFECTIVENESS_REVIEW` 状态下进行，并且必须引用证据、在观察窗口结束后审阅。如果判定为无效，CAPA 进入 `REOPENED` 并触发重新打开与升级。只有处于有效状态的 CAPA 才能关闭。

### 召回数量平衡

召回数量由五个互斥类别构成：

- `INVENTORY_HELD`
- `RECOVERED_PENDING_DISPOSAL`
- `DISPOSED`
- `IN_TRANSIT_CONTROLLED`
- `UNRECOVERED`

受影响总量必须等于各类别之和。若存在差额，调用方必须逐条提供差额原因和负责人员。同一个批次只能出现在一个类别中；类别迁移必须符合物理含义。

### 召回法定时钟

法定时钟是纯函数，不会自动决定跳过法定步骤。它根据召回级别、已记录的里程碑和评估时间生成发现项：

| 级别 | 启动时限（小时） | 完成时限（天） | 进度报告间隔（天） |
|---|---|---|---|
| LEVEL_1 | 24 | 10 | 1 |
| LEVEL_2 | 36 | 20 | 5 |
| LEVEL_3 | 48 | 30 | 10 |

完成时限的截止时间可经监管机构批准延长，但只有在数据库中记录监管批准参考后，延期才被视为有效。汇总报告必须在召回完成后 5 天内提交。

### 保留规则与 hold

保留规则按记录类别、产品、实体和法规版本定义。同一 scope 下的最新规则版本生效。每条规则的生效期限来自“保质期结束后若干个月”或“最少保存年数”，其中任意一个非负字段表示该规则产生有效约束。

对记录对象的保留评估会从对象本身加载类别、产品和实体，而不是由调用方指定，从而避免调用方选择更短的保留期。持有 hold 或开放调查会阻止处置，即使最长保留期也已届满。

## 架构总览

```mermaid
graph TB
    subgraph "API 层"
        CapaRoute["POST /api/v1/capas"]
        EffectRoute["POST /api/v1/capas/{id}/effectiveness"]
        RecallCreateRoute["POST /api/v1/recalls"]
        RecallListRoute["GET /api/v1/recalls"]
        QuantitiesRoute["POST /api/v1/recalls/{id}/quantities"]
        StatutoryRoute["POST /api/v1/recalls/{id}/statutory"]
        RuleCreateRoute["POST /api/v1/retention/rules"]
        RuleListRoute["GET /api/v1/retention/rules"]
        EvaluateRoute["GET /api/v1/retention/objects/{object_type}/{object_id}"]
        HoldRoute["POST /api/v1/retention/holds"]
        ReleaseRoute["POST /api/v1/retention/holds/{id}/release"]
        DisposalRoute["POST /api/v1/retention/disposals"]
    end

    subgraph "领域内核"
        CapaDomain["CAPA 状态与有效性"]
        RecallDomain["召回类别与数量平衡"]
        ClockDomain["召回法定时钟"]
        RetentionDomain["保留评估、hold 与处置"]
    end

    subgraph "数据与集成"
        Db[("PostgreSQL")]
        Events["outbox 事件"]
    end

    CapaRoute --> CapaDomain
    EffectRoute --> CapaDomain
    RecallCreateRoute --> RecallDomain
    RecallListRoute --> Db
    QuantitiesRoute --> RecallDomain
    StatutoryRoute --> ClockDomain
    RuleCreateRoute --> RetentionDomain
    RuleListRoute --> Db
    EvaluateRoute --> RetentionDomain
    HoldRoute --> RetentionDomain
    ReleaseRoute --> RetentionDomain
    DisposalRoute --> RetentionDomain
    CapaDomain --> Events
    RecallDomain --> Events
    ClockDomain --> Db
    RetentionDomain --> Db
```

图表来源
- [quality.rs:899-1647](file://crates/qms-api/src/routes/quality.rs#L899-L1647)
- [retention.rs:200-712](file://crates/qms-api/src/routes/retention.rs#L200-L712)
- [capa.rs:1-269](file://crates/qms-kernel/src/capa.rs#L1-L269)
- [recall.rs:1-200](file://crates/qms-kernel/src/recall.rs#L1-L200)
- [recall_clocks.rs:1-297](file://crates/qms-kernel/src/recall_clocks.rs#L1-L297)
- [retention.rs:1-270](file://crates/qms-kernel/src/retention.rs#L1-L270)

## 详细端点分析

### CAPA：创建计划

#### 端点

`POST /api/v1/capas`

#### 请求体

| 字段 | 类型 | 是否必填 | 说明 |
|---|---|---|---|
| `event_id` | UUID | 是 | 关联的质量事件 ID，建立 CAPA 与事件的因果关联 |
| `root_cause` | string | 是 | 根本原因文本 |
| `root_cause_evidence` | array | 是 | 根因证据引用数组 |
| `criteria` | string | 是 | 有效性判定准则 |
| `metric` | string | 是 | 用于量化有效性结果的指标 |
| `observation_window_start` | datetime | 是 | 观察窗口起始时间 |
| `observation_window_end` | datetime | 是 | 观察窗口结束时间 |
| `owner_actor_id` | UUID | 是 | CAPA 负责人 |
| `reviewer_actor_id` | UUID | 是 | 独立审阅者，不得与负责人相同 |
| `due_date` | datetime | 是 | 到期日 |

#### 响应字段

- `id`：新建 CAPA 的内部 UUID。
- `status`：初始状态通常为 `IN_PROGRESS`。
- `plan`：返回完整计划信息，包括准则、指标、观察窗口、负责人与审阅者。
- `related_event_id`：回写的事件关联 ID。

#### 错误码

| 错误码 | HTTP 语义 | 触发条件 |
|---|---|---|
| `CAPA_PLAN_INVALID` | 422 或 409 | 缺失准则、指标、根本原因、证据、审阅者，或观察窗口非法、审阅者与负责人重复 |
| `NOT_FOUND` | 404 | CAPA 不存在或不在当前 tenant |
| `CONFLICT` | 409 | CAPA 已关闭或其他不允许的转换 |
| `FORBIDDEN` | 403 | 无 CAPA 创建权限 |

#### curl 示例

```bash
curl --request POST \
  --header "Authorization: Bearer ${TOKEN}" \
  --header "Content-Type: application/json" \
  --data '{"event_id":"11111111-1111-1111-1111-111111111111","root_cause":"...","root_cause_evidence":[],"criteria":"...","metric":"...","observation_window_start":"2026-01-01T00:00:00Z","observation_window_end":"2026-06-30T00:00:00Z","owner_actor_id":"22222222-2222-2222-2222-222222222222","reviewer_actor_id":"33333333-3333-3333-3333-333333333333","due_date":"2026-06-15T00:00:00Z"}' \
  'https://example.com/api/v1/capas'
```

#### 与 CAPA 事件的关联

handler 使用 `event_id` 建立 CAPA 与质量事件的连接。创建成功后，它会追加审计记录并向 outbox 投递名为 `qms.capa.created` 的事件，事件中包含 CAPA ID、事件 ID 和新状态。下游消费者可据此从事件侧追溯到 CAPA。

#### 与 transition / esign 的协同顺序

典型顺序为：

1. 先确认质量事件存在并有权限向该事件创建 CAPA。
2. 通过 `POST /api/v1/capas` 创建计划。
3. 如需关闭或推进状态，再调用对象工作流的状态切换端点。
4. 若需要电子签名，先确保目标状态允许签署，再由有权限的审阅者执行 e-signature。
5. 最终关闭前保证 CAPA 已进入有效状态；否则过渡会被领域规则拒绝。

**节来源**
- [quality.rs:899-1037](file://crates/qms-api/src/routes/quality.rs#L899-L1037)
- [capa.rs:1-160](file://crates/qms-kernel/src/capa.rs#L1-L160)

### CAPA：有效性评估

#### 端点

`POST /api/v1/capas/{id}/effectiveness`

#### 请求体

| 字段 | 类型 | 是否必填 | 说明 |
|---|---|---|---|
| `outcome` | enum | 是 | `EFFECTIVE` 或 `INEFFECTIVE` |
| `evidence` | array | 是 | 有效性证据引用 |
| `reviewer_actor_id` | UUID | 是 | 执行有效性评估的审阅者 |
| `reviewed_at` | datetime | 是 | 必须不早于观察窗口结束时间 |
| `metric_result` | string | 是 | 指标实际结果 |

#### 响应字段

- `id`：CAPA 内部 ID。
- `resulting_state`：`EFFECTIVE` 或 `REOPENED`。
- `reopen`：仅当结果为无效时为 true。
- `escalate`：仅当结果为无效时为 true，表示应升级处理。

#### 错误码

| 错误码 | HTTP 语义 | 触发条件 |
|---|---|---|
| `CAPA_EFFECTIVENESS_INVALID` | 422 或 409 | 不在可审阅状态、缺少有效性证据、审阅时间早于观察窗口结束 |
| `CAPA_INVALID_TRANSITION` | 409 | 有效性结果导致不允许的状态转换 |

#### curl 示例

```bash
curl --request POST \
  --header "Authorization: Bearer ${TOKEN}" \
  --header "Content-Type: application/json" \
  --data '{"outcome":"EFFECTIVE","evidence":[],"reviewer_actor_id":"33333333-3333-3333-3333-333333333333","reviewed_at":"2026-07-15T10:00:00Z","metric_result":"缺陷率降至 0.1%"}' \
  'https://example.com/api/v1/capas/aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa/effectiveness'
```

有效性评估会更新 CAPA 状态并再次投递 `qms.capa.effectiveness_reviewed` 事件，事件中包含 CAPA ID、新状态以及是否重新打开、是否需要升级的字段。

```mermaid
stateDiagram-v2
    [*] --> OPEN
    OPEN --> IN_PROGRESS : "创建 CAPA 计划"
    IN_PROGRESS --> EFFECTIVENESS_REVIEW : "准备评估"
    EFFECTIVENESS_REVIEW --> EFFECTIVE : "评估有效"
    EFFECTIVENESS_REVIEW --> REOPENED : "评估无效"
    REOPENED --> IN_PROGRESS : "重新执行纠正措施"
    EFFECTIVE --> CLOSED : "关闭有效 CAPA"
```

图表来源
- [capa.rs:12-58](file://crates/qms-kernel/src/capa.rs#L12-L58)
- [capa.rs:200-269](file://crates/qms-kernel/src/capa.rs#L200-L269)

**节来源**
- [quality.rs:1038-1204](file://crates/qms-api/src/routes/quality.rs#L1038-L1204)
- [capa.rs:160-269](file://crates/qms-kernel/src/capa.rs#L160-L269)

### 召回：创建召回案例

#### 端点

`POST /api/v1/recalls`

#### 请求体

| 字段 | 类型 | 是否必填 | 说明 |
|---|---|---|---|
| `recall_level` | enum | 是 | `LEVEL_1`、`LEVEL_2` 或 `LEVEL_3` |
| `scope` | object | 是 | 召回范围描述 |
| `risk_known_at` | datetime | 否 | 风险已知时间，作为启动时钟起点 |
| `subject` | object | 否 | 召回主题与责任人信息 |

#### 响应字段

- `id`：召回内部 UUID。
- `recall_no`：由业务编号规则生成的对外召回编号。
- `recall_level`：法定召回级别。
- `started_at`：创建时间，也常作为法定启动时刻。
- `scope`：召回范围。
- `status`：初始召回状态。

#### 错误码

| 错误码 | HTTP 语义 | 触发条件 |
|---|---|---|
| `RECALL_NOT_FOUND` | 404 | 不存在或 tenant 不匹配 |
| `FORBIDDEN` | 403 | 无召回创建或写入权限 |

#### curl 示例

```bash
curl --request POST \
  --header "Authorization: Bearer ${TOKEN}" \
  --header "Content-Type: application/json" \
  --data '{"recall_level":"LEVEL_2","scope":{"product_line":"AB","batch_range":"2026-A"},"risk_known_at":"2026-05-01T08:00:00Z","subject":{"reason":"...","owner":"..."}}' \
  'https://example.com/api/v1/recalls'
```

创建后 handler 追加审计记录并投递 `qms.recall.started` 事件，事件中包含召回 ID、召回编号和召回级别。

**节来源**
- [quality.rs:1207-1296](file://crates/qms-api/src/routes/quality.rs#L1207-L1296)

### 召回：列出召回

#### 端点

`GET /api/v1/recalls?limit=200`

#### 查询参数

| 参数 | 类型 | 默认值 | 说明 |
|---|---|---|---|
| `limit` | integer | 100 | 最多返回条目数 |

#### 响应字段

返回对象数组，每个对象包含：

- `id`
- `recall_no`
- `recall_level`
- `started_at`
- `completed_at`
- `summary_reported_at`
- `status`
- `scope`
- `subject`
- `created_at`

#### 错误码

| 错误码 | HTTP 语义 | 触发条件 |
|---|---|---|
| `FORBIDDEN` | 403 | 无读取召回权限 |

#### curl 示例

```bash
curl --request GET \
  --header "Authorization: Bearer ${TOKEN}" \
  --url 'https://example.com/api/v1/recalls?limit=200'
```

**节来源**
- [quality.rs:1297-1319](file://crates/qms-api/src/routes/quality.rs#L1297-L1319)

### 召回：回收量快照

#### 端点

`POST /api/v1/recalls/{id}/quantities`

#### 请求体

| 字段 | 类型 | 是否必填 | 说明 |
|---|---|---|---|
| `as_of` | datetime | 是 | 快照统计时间点 |
| `affected_quantity` | number | 是 | 受影响总量 |
| `unit` | string | 是 | 数量单位 |
| `allocations` | array | 是 | 每个批次的类别分配 |
| `explanations` | array | 可选 | 未解释差额的明细 |

`allocations[i]`：

| 字段 | 类型 | 说明 |
|---|---|---|
| `lot_ref` | string | 唯一批次引用 |
| `quantity` | integer | 大于或等于零的数量 |
| `unit` | string | 必须与 recall 的 unit 一致 |
| `category` | enum | 五类之一 |

`explanations[i]`：

| 字段 | 类型 | 说明 |
|---|---|---|
| `difference` | integer | 需要解释的差额数量 |
| `reason` | string | 原因文本 |
| `named_owner` | string | 责任人员名称 |

#### 响应字段

- `recall_id`
- `as_of`
- `affected_quantity`
- `unit`
- `difference`
- `balanced`
- `categories`
- `snapshot_id`

#### 错误码

| 错误码 | 含义 |
|---|---|
| `RECALL_NO_ALLOCATIONS` | 未提供任何批次分配 |
| `RECALL_DUPLICATE_LOT` | 同一批次出现在多个类别 |
| `RECALL_UNIT_MISMATCH` | 分配单位与召回单位不一致 |
| `RECALL_NEGATIVE_QUANTITY` | 批次数量为负 |
| `RECALL_BALANCE_NOT_MET` | 受影响数量不等于已分配数量之和 |
| `RECALL_EXPLANATION_MISMATCH` | 差额解释项总数与差额不符 |
| `RECALL_EXPLANATION_REASON_REQUIRED` | 缺少原因 |
| `RECALL_EXPLANATION_OWNER_REQUIRED` | 缺少负责人 |
| `RECALL_UNKNOWN_LOT` | 批次不属于当前召回 |
| `RECALL_ILLEGAL_CATEGORY_TRANSITION` | 批次类别迁移不符合物理规则 |

#### curl 示例

```bash
curl --request POST \
  --header "Authorization: Bearer ${TOKEN}" \
  --header "Content-Type: application/json" \
  --data '{
    "as_of":"2026-06-01T12:00:00Z",
    "affected_quantity":1000,
    "unit":"UNIT",
    "allocations":[
      {"lot_ref":"LOT-A","quantity":400,"unit":"UNIT","category":"INVENTORY_HELD"},
      {"lot_ref":"LOT-B","quantity":300,"unit":"UNIT","category":"RECOVERED_PENDING_DISPOSAL"},
      {"lot_ref":"LOT-C","quantity":200,"unit":"UNIT","category":"DISPOSED"},
      {"lot_ref":"LOT-D","quantity":50,"unit":"UNIT","category":"IN_TRANSIT_CONTROLLED"},
      {"lot_ref":"LOT-E","quantity":50,"unit":"UNIT","category":"UNRECOVERED"}
    ],
    "explanations":[{"difference":0,"reason":"总量已完全归集","named_owner":"召回经理"}]
  }' \
  'https://example.com/api/v1/recalls/aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa/quantities'
```

#### 批量提交与审计

该端点会读取当前 recall 已有分配，对新旧批次做迁移校验，检查总量平衡与解释项一致性，随后写入新的快照行和批次分配行。成功路径也会追加审计记录，并投递 `qms.recall.quantities_recorded` 事件。

**节来源**
- [quality.rs:1444-1647](file://crates/qms-api/src/routes/quality.rs#L1444-L1647)
- [recall.rs:1-200](file://crates/qms-kernel/src/recall.rs#L1-L200)

### 召回：法定公告与时钟

#### 端点

`POST /api/v1/recalls/{id}/statutory`

#### 请求体

| 字段 | 类型 | 是否必填 | 说明 |
|---|---|---|---|
| `level` | enum | 是 | 召回级别 |
| `milestones` | object | 是 | 已收集的法定里程碑事实 |

`milestones` 字段：

| 字段 | 类型 | 说明 |
|---|---|---|
| `risk_known_at` | datetime | 风险已知时间 |
| `started_at` | datetime | 启动法定步骤完成时间 |
| `plan_reported_at` | datetime | 召回计划报告时间 |
| `completed_at` | datetime | 召回完成时间 |
| `summary_reported_at` | datetime | 汇总报告提交时间 |
| `last_progress_report_at` | datetime | 最近一次进度报告时间 |
| `progress_report_exempt` | boolean | 是否申请豁免进度报告 |
| `extension_regulator_ref` | string | 监管机构批准的延期参考 |
| `extension_until` | datetime | 监管机构延期的截止时间 |
| `sold_to_consumers` | boolean | 是否销售给消费者 |
| `notification_sufficient` | boolean | 通知是否充分 |
| `notification_failed_at` | datetime | 通知失败时间 |

#### 响应字段

- `clock_assessment`
  - `findings`：发现项数组，每项包含 `code`、`message`、`deadline`、`overdue`。
  - `public_notice_required`：布尔值，指示是否仍需发布公开通知。

#### 常见发现代码

| 代码 | 含义 |
|---|---|
| `START_OVERDUE` | 启动步骤超过法定窗口 |
| `START_PENDING` | 启动步骤仍未完成 |
| `COMPLETION_OVERDUE` | 完成超过法定截止日 |
| `COMPLETION_PENDING` | 仍在完成窗口内 |
| `SUMMARY_REPORT_OVERDUE` | 汇总报告逾期或未按时提交 |
| `SUMMARY_REPORT_PENDING` | 汇总报告仍开放 |
| `PROGRESS_EXEMPTION_NOT_ALLOWED` | LEVEL_1 不可豁免进度报告 |
| `PROGRESS_REPORT_MISSING` | 尚未记录任何进度报告 |
| `PROGRESS_REPORT_OVERDUE` | 下一次进度报告逾期 |
| `NOTIFICATION_FAILED` | 通知尝试失败 |
| `PUBLIC_NOTICE_REQUIRED` | 仍需发布公开通知 |

#### curl 示例

```bash
curl --request POST \
  --header "Authorization: Bearer ${TOKEN}" \
  --header "Content-Type: application/json" \
  --data '{
    "level":"LEVEL_2",
    "milestones":{
      "risk_known_at":"2026-05-01T08:00:00Z",
      "started_at":"2026-05-01T20:00:00Z",
      "plan_reported_at":"2026-05-02T09:00:00Z",
      "completed_at":"2026-05-15T17:00:00Z",
      "last_progress_report_at":"2026-05-07T12:00:00Z",
      "summary_reported_at":"2026-05-20T10:00:00Z",
      "progress_report_exempt":false,
      "extension_regulator_ref":"REG-2026-8888",
      "extension_until":"2026-05-25T00:00:00Z",
      "sold_to_consumers":true,
      "notification_sufficient":false,
      "notification_failed_at":null
    }
  }' \
  'https://example.com/api/v1/recalls/aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa/statutory'
```

#### 计算规则

启动时钟以 `risk_known_at` 为起点，加上级别对应的小时数得到启动截止日。完成时钟以 `plan_reported_at` 为起点，加上级别对应的天数得到完成截止日；如果记录了监管机构批准的延期，则可使用延期截止日替代原截止日期。汇总报告必须在 `completed_at` 后的 5 天内提交。若无进度报告豁免，则上次进度报告之后必须每隔相应天数上报一次。只有当既没有售给消费者、又确认通知充分且没有通知失败记录时，才可免除公开通知。

```mermaid
flowchart TD
    Start(["输入召回级别与里程碑"]) --> StartCheck["检查 START 窗口"]
    StartCheck --> PlanCheck["检查 PLAN 报告与完成窗口"]
    PlanCheck --> SummaryCheck["检查 SUMMARY REPORT"]
    SummaryCheck --> ProgressCheck["检查 PROGRESS REPORT 或豁免"]
    ProgressCheck --> NotificationCheck["检查 NOTIFICATION 与 PUBLIC NOTICE"]
    NotificationCheck --> Findings(["输出 CLOCK findings 与 public_notice_required"])
```

图表来源
- [recall_clocks.rs:1-120](file://crates/qms-kernel/src/recall_clocks.rs#L1-L120)
- [recall_clocks.rs:200-297](file://crates/qms-kernel/src/recall_clocks.rs#L200-L297)

**节来源**
- [quality.rs:1321-1443](file://crates/qms-api/src/routes/quality.rs#L1321-L1443)
- [recall_clocks.rs:1-297](file://crates/qms-kernel/src/recall_clocks.rs#L1-L297)
- [20261205000006_recall_statutory.sql:1-12](file://migrations/20261205000006_recall_statutory.sql#L1-L12)

### 保留：创建规则

#### 端点

`POST /api/v1/retention/rules`

#### 请求体

| 字段 | 类型 | 是否必填 | 说明 |
|---|---|---|---|
| `record_category` | string | 是 | 记录类别 |
| `regulation_ref` | string | 是 | 法规引用 |
| `version` | integer | 是 | 版本号，至少为 1 |
| `product_ref` | string | 否 | 按产品缩小范围 |
| `entity_ref` | string | 否 | 按实体缩小范围 |
| `months_after_shelf_life` | integer | 可选 | 自保质期结束的月份数，需非负 |
| `minimum_years` | integer | 可选 | 最少保存年数，需非负 |

#### 响应字段

- `id`
- `tenant_id`
- `record_category`
- `product_ref`
- `entity_ref`
- `regulation_ref`
- `version`
- `months_after_shelf_life`
- `minimum_years`
- `created_by_actor_id`
- `created_at`

#### 错误码

| 错误码 | 含义 |
|---|---|
| `RETENTION_RULE_VERSION_EXISTS` | 同一 scope 下同一法规版本已存在 |
| `UNPROCESSABLE` | version 小于 1，或缺少非负的保留要求 |
| `FORBIDDEN` | 无配置保留规则权限 |

#### curl 示例

```bash
curl --request POST \
  --header "Authorization: Bearer ${TOKEN}" \
  --header "Content-Type: application/json" \
  --data '{"record_category":"OBJECT_RECORD","regulation_ref":"FDA-GUIDE-2026","version":1,"product_ref":"IVBAG-X","entity_ref":"SITE-A","minimum_years":10}' \
  'https://example.com/api/v1/retention/rules'
```

**节来源**
- [retention.rs:313-421](file://crates/qms-api/src/routes/retention.rs#L313-L421)
- [retention.rs:1-120](file://crates/qms-kernel/src/retention.rs#L1-L120)
- [20261205000008_retention.sql:1-45](file://migrations/20261205000008_retention.sql#L1-L45)

### 保留：列出规则

#### 端点

`GET /api/v1/retention/rules?limit=500`

#### 响应字段

- `items`：保留规则数组，字段与创建响应一致。

#### 错误码

| 错误码 | 含义 |
|---|---|
| `FORBIDDEN` | 无读取保留规则权限 |

#### curl 示例

```bash
curl --request GET \
  --header "Authorization: Bearer ${TOKEN}" \
  --url 'https://example.com/api/v1/retention/rules?limit=500'
```

**节来源**
- [retention.rs:422-465](file://crates/qms-api/src/routes/retention.rs#L422-L465)

### 保留：评估对象

#### 端点

`GET /api/v1/retention/objects/{object_type}/{object_id}`

#### 路径参数

| 参数 | 类型 | 说明 |
|---|---|---|
| `object_type` | string | 必须是 `OBJECT_RECORD` 或 `SOURCE_RECORD` |
| `object_id` | UUID | 待评估记录标识 |

#### 响应字段

- `object_type`
- `object_id`
- `facts`
  - `record_category`
  - `product_ref`
  - `entity_ref`
  - `recorded_at`
  - `shelf_life_end`
  - `legal_hold`
  - `investigation_open`
- `decision`
  - `retain_until`
  - `disposable`
  - `blockers`
  - `applied_rules`
- `holds`：当前未释放的 hold 列表
- `disposals`：历史处置审批记录

#### 常见阻断码

| 代码 | 含义 |
|---|---|
| `RETENTION_NO_APPLICABLE_RULE` | 没有找到适用规则，禁止处置 |
| `RETENTION_RECORD_CATEGORY_UNKNOWN` | 记录类别未知 |
| `RETENTION_RULE_INVALID` | 规则声明了无效的保留要求 |
| `RETENTION_SHELF_LIFE_UNKNOWN` | 规则依赖保质期结束日期，但该日期未知 |
| `RETENTION_LEGAL_HOLD` | 记录受法律 hold 保护 |
| `RETENTION_INVESTIGATION_OPEN` | 仍有开放调查 |
| `RETENTION_NOT_ELAPSED` | 保留期未满，返回最早保留截止日期 |

#### curl 示例

```bash
curl --request GET \
  --header "Authorization: Bearer ${TOKEN}" \
  --url 'https://example.com/api/v1/retention/objects/OBJECT_RECORD/aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa'
```

#### 保留评估流程

```mermaid
flowchart TD
    Load["加载对象事实"] --> Category{"record_category 是否存在"}
    Category -->|否| NoRule["记录类别未知"]
    Category -->|是| MatchRules["匹配适用的最新版本规则"]
    MatchRules --> Validate["验证 rule 与 shelf life"]
    Validate --> Holds["检查 LEGAL_HOLD 与 INVESTIGATION"]
    Holds --> Eligible{"是否可处置"}
    Eligible -->|否| Blockers["输出 blockers"]
    Eligible -->|是| Deadline["取最长 retain_until"]
    Deadline --> Decision["返回 retained_until 与 applied_rules"]
```

图表来源
- [retention.rs:1-200](file://crates/qms-kernel/src/retention.rs#L1-L200)
- [retention.rs:200-312](file://crates/qms-api/src/routes/retention.rs#L200-L312)

**节来源**
- [retention.rs:466-527](file://crates/qms-api/src/routes/retention.rs#L466-L527)
- [retention.rs:1-270](file://crates/qms-kernel/src/retention.rs#L1-L270)

### 保留：放置 hold

#### 端点

`POST /api/v1/retention/holds`

#### 请求体

| 字段 | 类型 | 是否必填 | 说明 |
|---|---|---|---|
| `object_type` | string | 是 | `OBJECT_RECORD` 或 `SOURCE_RECORD` |
| `object_id` | UUID | 是 | 要 hold 的对象 |
| `hold_kind` | enum | 是 | `LEGAL_HOLD` 或 `INVESTIGATION` |
| `reason` | string | 是 | 持有理由 |

#### 响应字段

- `id`
- `object_type`
- `object_id`
- `hold_kind`
- `reason`
- `placed_by_actor_id`
- `placed_at`
- `released_at`
- `released_by_actor_id`
- `release_reason`

#### 错误码

| 错误码 | 含义 |
|---|---|
| `VALIDATION` | `hold_kind` 不是 `LEGAL_HOLD` 或 `INVESTIGATION` |
| `NOT_FOUND` | 对象在当前 tenant 中不存在 |
| `FORBIDDEN` | 无配置保留权限 |

#### curl 示例

```bash
curl --request POST \
  --header "Authorization: Bearer ${TOKEN}" \
  --header "Content-Type: application/json" \
  --data '{"object_type":"OBJECT_RECORD","object_id":"aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa","hold_kind":"LEGAL_HOLD","reason":"外部合规检查"}' \
  'https://example.com/api/v1/retention/holds'
```

#### 评估时触发 hold 的规则

评估对象时会查询该对象是否有未释放的 `LEGAL_HOLD` 或 `INVESTIGATION` hold。只要任一 hold 未释放，`RecordFacts` 中的 `legal_hold` 或 `investigation_open` 就为 true，`RetentionDecision` 会将其放入 blockers 并设置 `disposable = false`。即使最长保留期已过，只要 hold 未释放，也不能批准处置。

**节来源**
- [retention.rs:528-623](file://crates/qms-api/src/routes/retention.rs#L528-L623)
- [retention.rs:120-200](file://crates/qms-kernel/src/retention.rs#L120-L200)

### 保留：释放 hold

#### 端点

`POST /api/v1/retention/holds/{id}/release`

#### 请求体

| 字段 | 类型 | 是否必填 | 说明 |
|---|---|---|---|
| `reason` | string | 是 | 释放理由 |

#### 响应字段

与 hold 对象字段一致，`released_at`、`released_by_actor_id`、`release_reason` 将在成功时填写。

#### 错误码

| 错误码 | 含义 |
|---|---|
| `NOT_FOUND` | hold 不存在或在当前 tenant 中不存在 |
| `CONFLICT` | `RETENTION_HOLD_ALREADY_RELEASED`，已释放的 hold 不能再次释放 |
| `FORBIDDEN` | 无配置保留权限 |

#### curl 示例

```bash
curl --request POST \
  --header "Authorization: Bearer ${TOKEN}" \
  --header "Content-Type: application/json" \
  --data '{"reason":"外部检查已完成"}' \
  'https://example.com/api/v1/retention/holds/bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb/release'
```

#### hold 释放流程

```mermaid
flowchart TD
    Begin(["请求 release"]) --> LoadHold["按 hold_id 查询并锁定行"]
    LoadHold --> Found{"hold 是否存在"}
    Found -->|否| NotFound["返回 RETENTION_HOLD_NOT_FOUND"]
    Found -->|是| Already{"是否已 released"}
    Already -->|是| Conflict["返回 RETENTION_HOLD_ALREADY_RELEASED"]
    Already -->|否| Update["写入 released_at、释放人、释放理由"]
    Update --> Audit["追加 RELEASED 审计记录"]
    Audit --> Commit(["提交事务并返回 hold"])
```

图表来源
- [retention.rs:624-700](file://crates/qms-api/src/routes/retention.rs#L624-L700)

**节来源**
- [retention.rs:624-700](file://crates/qms-api/src/routes/retention.rs#L624-L700)

### 保留：批准处置

#### 端点

`POST /api/v1/retention/disposals`

#### 请求体

| 字段 | 类型 | 是否必填 | 说明 |
|---|---|---|---|
| `object_type` | string | 是 | `OBJECT_RECORD` 或 `SOURCE_RECORD` |
| `object_id` | UUID | 是 | 被处置对象 |
| `reason` | string | 是 | 处置理由 |

#### 响应字段

- `id`
- `object_type`
- `object_id`
- `reason`
- `retain_until`
- `applied_rules`
- `approved_by_actor_id`
- `approved_at`

#### 错误码

| 错误码 | 含义 |
|---|---|
| `RETENTION_DISPOSAL_BLOCKED` | 保留尚未满足，响应 detail 中包含全部 blockers |
| `FORBIDDEN` | 无 `ApproveDisposal` 权限 |

#### curl 示例

```bash
curl --request POST \
  --header "Authorization: Bearer ${TOKEN}" \
  --header "Content-Type: application/json" \
  --data '{"object_type":"OBJECT_RECORD","object_id":"aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa","reason":"合规保留期已届满，批准归档后销毁"}' \
  'https://example.com/api/v1/retention/disposals'
```

#### 审批流程与 no-delete 语义

审批处置前，handler 会执行一次完整的保留评估，读取对象事实、最新适用规则、active holds 和调查状态，再判断 `disposable` 是否为 true。如果不可处置，请求会被拒绝并携带 `blockers` 详情。

批准后，handler 把处置审批写入 `retention_disposals`，同时记录 `retain_until` 和 `applied_rules`。实现注释明确指出：**批准处置不会删除任何证据**。对象记录、source 版本、签名记录和审计轨迹均保留，以便后续审计追溯。

```mermaid
sequenceDiagram
    participant Client as "调用方"
    participant Api as "retention.handler"
    participant Kernel as "Retain evaluation"
    participant DB as "PostgreSQL"

    Client->>Api: POST /retention/disposals
    Api->>Db: begin tenant transaction
    Api->>Kernel: evaluate(object_type, object_id, now)
    Kernel->>DB: 加载 record facts
    Kernel->>DB: 加载 latest rules per scope
    Kernel-->>Api: RetentionDecision
    Api->>Api: 检查 disposable 与 blockers
    alt 可处置
        Api->>DB: INSERT retention_disposals
        Api->>DB: append audit
        Api->>DB: commit
        Api-->>Client: approval result
    else 不可处置
        Api->>DB: rollback
        Api-->>Client: RETENTION_DISPOSAL_BLOCKED with blockers
    end
```

图表来源
- [retention.rs:701-712](file://crates/qms-api/src/routes/retention.rs#L701-L712)
- [retention.rs:1-270](file://crates/qms-kernel/src/retention.rs#L1-L270)

**节来源**
- [retention.rs:701-712](file://crates/qms-api/src/routes/retention.rs#L701-L712)
- [retention.rs:120-270](file://crates/qms-kernel/src/retention.rs#L120-L270)

## 依赖关系分析

三类接口的依赖层次如下：

- **路由层**：解析请求、检查认证、调用 `ReqCtx.authorize` 或具体 `Action`。
- **领域层**：`CapaPlan`、`CapaState`、`EffectivenessInput`、`QuantityCategory`、`ClockAssessment`、`RetentionRule`、`RetentionDecision`。
- **数据层**：`capas`、`recalls`、`recall_lot_allocations`、`recall_quantity_snapshots`、`retention_rules`、`retention_holds`、`retention_disposals`。
- **事件层**：outbox 投递 `qms.capa.*` 与 `qms.recall.*` 事件。

```mermaid
graph LR
    QualityRoutes["quality.rs"] --> KernelCapa["kernel capa.rs"]
    QualityRoutes --> KernelRecall["kernel recall.rs"]
    QualityRoutes --> KernelClock["kernel recall_clocks.rs"]
    RetentionRoutes["retention.rs"] --> KernelRetention["kernel retention.rs"]
    KernelCapa --> EventCapa["outbox qms.capa.*"]
    KernelRecall --> EventRecall["outbox qms.recall.*"]
    KernelClock --> StatutoryColumns["recalls 法定列"]
    KernelRetention --> RetentionTables["retention_* 表族"]
```

图表来源
- [quality.rs:899-1647](file://crates/qms-api/src/routes/quality.rs#L899-L1647)
- [retention.rs:200-712](file://crates/qms-api/src/routes/retention.rs#L200-L712)
- [20261205000006_recall_statutory.sql:1-12](file://migrations/20261205000006_recall_statutory.sql#L1-L12)
- [20261205000008_retention.sql:1-87](file://migrations/20261205000008_retention.sql#L1-L87)

**节来源**
- [quality.rs:899-1647](file://crates/qms-api/src/routes/quality.rs#L899-L1647)
- [retention.rs:200-712](file://crates/qms-api/src/routes/retention.rs#L200-L712)
- [20261205000006_recall_statutory.sql:1-12](file://migrations/20261205000006_recall_statutory.sql#L1-L12)
- [20261205000008_retention.sql:1-87](file://migrations/20261205000008_retention.sql#L1-L87)

## 性能注意事项

- **召回统计**：`/recalls/{id}/quantities` 会读取当前批次分配、校验既有状态迁移并插入快照。大批量 allocations 时应分页提交或通过批量客户端减少往返。
- **保留评估**：`/retention/objects/{type}/{id}` 会为对象加载事实、规则、active holds 和历史处置。如果一次性评估大量对象，建议服务端缓存最新规则或限制单次查询的 limit。
- **召回时钟**：法定时钟是纯函数，没有外部 I/O。它适合在服务端定时任务或每次查询召回时快速复用，不应重复实现不同版本的截止计算。
- **保留规则版本**：规则按 scope 取最新版本，因此新增规则不会影响已有评估结果的确定性；但频繁重建最新规则列表会增加查询负载。
- **幂等性**：多处 handler 支持 dry_run 预览。幂等性键应由调用方在创建 CAPA、召回或快照时通过统一的 idempotency 机制传入。

[本节为通用指导，不直接分析具体源文件，因此无节来源]

## 故障排查指南

### CAPA 创建失败

常见问题包括：

- 缺少 `criteria`、`metric`、`root_cause`、`root_cause_evidence` 或 `reviewer_actor_id`。
- 观察窗口结束时间早于或等于开始时间。
- `reviewer_actor_id` 与 `owner_actor_id` 相同。
- 关联事件不存在或当前用户无权操作该事件。

解决方式是先检查 `CAPA_PLAN_INVALID` 消息，再确认计划字段和观察者窗口，然后重试。

### CAPA 有效性评估失败

- 如果 CAPA 不是 `IN_PROGRESS` 或 `EFFECTIVENESS_REVIEW`，会返回 `CAPA_EFFECTIVENESS_INVALID`。
- 如果 `reviewed_at` 早于 `observation_window_end`，评估同样被拒绝。
- 如果结果为无效，预期流程是重新打开并继续整改。

### 召回数量不平衡

- 若 `affected_quantity` 不等于所有 `allocation.quantity` 之和，会返回 `RECALL_BALANCE_NOT_MET`。
- 若差额大于零且未提供足够数量的解释项，会返回 `RECALL_EXPLANATION_MISMATCH`。
- 若批次已存在于另一个类别，会返回 `RECALL_DUPLICATE_LOT`。
- 若批次类别迁移不符合物理规则，会返回 `RECALL_ILLEGAL_CATEGORY_TRANSITION`。

### 召回时钟异常

- 如果只填写 `started_at`，但未在法定启动窗口内，会返回 `START_OVERDUE`。
- 如果填写延期截止日但没有 `extension_regulator_ref`，会返回 `EXTENSION_NOT_APPROVED`。
- LEVEL_1 召回不能被豁免进度报告。
- 如果曾出现 `notification_failed_at`，即使其他条件满足，公开通知也无法豁免。

### 保留评估无法处置

当 `/retention/disposals` 返回 `RETENTION_DISPOSAL_BLOCKED` 时，应从响应的 `blockers` 中选择优先修复项：

| 阻断原因 | 处理方式 |
|---|---|
| 没有适用规则 | 创建或修正 `retention_rules`，使 `record_category` 能匹配记录 |
| 记录类别未知 | 在对象 payload 或 source 中正确填充 `record_category` |
| 保质期结束日期未知 | 在对象或 source 中填充 `shelf_life_end` |
| legal_hold | 调查完成并通过 `/retention/holds/{id}/release` 释放 |
| investigation open | 调查结案后释放 INVESTIGATION hold |
| 保留期未满 | 等待 `retain_until` 或确认规则是否正确 |

### hold 重复释放

释放已被释放的 hold 会返回 `RETENTION_HOLD_ALREADY_RELEASED`。请通过 `/retention/objects/{type}/{id}` 中的 `holds` 列表确认当前活跃 hold，并使用正确的 hold_id 发起释放。

**节来源**
- [capa.rs:100-160](file://crates/qms-kernel/src/capa.rs#L100-L160)
- [recall.rs:120-200](file://crates/qms-kernel/src/recall.rs#L120-L200)
- [recall_clocks.rs:120-297](file://crates/qms-kernel/src/recall_clocks.rs#L120-L297)
- [retention.rs:100-200](file://crates/qms-kernel/src/retention.rs#L100-L200)
- [retention.rs:624-712](file://crates/qms-api/src/routes/retention.rs#L624-L712)

## 结论

CAPA、召回与保留三类 API 分别解决了纠正预防措施、法定召回窗口和版本化保留规则的核心问题：

- CAPA 将质量事件扩展为带有效性目标和独立审阅的计划，无效结果会自动回到重新打开路径。
- 召回通过五类互斥数量、逐批解释和纯函数式法定时钟，使受影响总量始终可核算、法定步骤始终可见。
- 保留通过多版本规则、对象事实隔离、active hold 检查和 no-delete 审批记录，确保“能批不代表已删”。

这些接口还遵循统一的认证、授权、tenant 隔离、审计和 outbox 事件模式。对调用方的最佳实践是：

1. 先创建或加载对象与相关事件。
2. 使用 CAPA 或 recall 相关端点写入业务状态。
3. 用召回法定端点持续刷新 clock assessment。
4. 用保留评估端点确认 `retain_until` 与 `blockers`。
5. 只在 `retention_disposals` 审批后再安排离线销毁流程，并确保外部系统收到 outbox 投递的事件后再落盘。

[本节为总结性内容，不直接分析具体源文件，因此无节来源]