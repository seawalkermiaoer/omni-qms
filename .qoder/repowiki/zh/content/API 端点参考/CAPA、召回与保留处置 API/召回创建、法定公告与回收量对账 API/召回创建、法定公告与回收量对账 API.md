# 召回创建、法定公告与回收量对账 API

<cite>
**本文引用的文件**
- [crates/qms-api/src/routes/quality.rs](file://crates/qms-api/src/routes/quality.rs)
- [crates/qms-kernel/src/recall.rs](file://crates/qms-kernel/src/recall.rs)
- [crates/qms-kernel/src/recall_clocks.rs](file://crates/qms-kernel/src/recall_clocks.rs)
- [crates/qms-api/src/lib.rs](file://crates/qms-api/src/lib.rs)
- [migrations/20261205000006_recall_statutory.sql](file://migrations/20261205000006_recall_statutory.sql)
- [apps/web/e2e/recall-statutory.spec.ts](file://apps/web/e2e/recall-statutory.spec.ts)
</cite>

## 目录

1. [概述](#概述)
2. [项目结构与路由位置](#项目结构与路由位置)
3. [三类召回 API 总览](#三类召回 api 总览)
4. [POST /api/v1/recalls 创建召回](#post-apiv1recalls-创建召回)
5. [GET /api/v1/recalls 分页列表](#get-apiv1recalls-分页列表)
6. [POST /api/v1/recalls/{id}/statutory 法定里程碑](#post-apiv1recallsidstatutory-法定里程碑)
7. [POST /api/v1/recalls/{id}/quantities 回收量对账](#post-apiv1recallsidquantities-回收量对账)
8. [召回时钟计算](#召回时钟计算)
9. [数据结构：QuantityCategory、LotAllocation、Explanation](#数据结构quantitycategorylotallocationexplanation)
10. [错误码表](#错误码表)
11. [事件工作流与审计链](#事件工作流与审计链)
12. [curl 示例](#curl-示例)
13. [性能与并发特征](#性能与并发特征)
14. [常见问题排查](#常见问题排查)
15. [结论](#结论)

## 概述

召回 API 用于建立质量缺陷产品的撤回流程，并对法定监管时间边界、回收数量分类进行持久化记录。系统通过 `recall.rs` 中的纯校验逻辑保证类别互斥与总量平衡，通过 `recall_clocks.rs` 中的纯评估函数把已记录的里程碑变成带截止期和逾期标识的待办清单。所有状态变更都同时生成审计记录与 outbox 消息；干跑模式则只预览结果而不写库。

```mermaid
flowchart LR
    Client["客户端"] --> Create["创建召回"]
    Create --> Statutory["登记法定里程碑"]
    Create --> Quantities["登记回收量"]
    Statutory --> Clocks["根据里程碑计算时钟"]
    Quantities --> Balance["类别迁移与总量平衡"]
    Clocks --> Audit["审计链"]
    Balance --> Audit
    Create --> Events["outbox：qms.recall.started"]
    Statutory --> Events
    Quantities --> Events
```

**图表来源**
- [crates/qms-api/src/routes/quality.rs:1207-1295](file://crates/qms-api/src/routes/quality.rs#L1207-L1295)
- [crates/qms-api/src/routes/quality.rs:1331-1442](file://crates/qms-api/src/routes/quality.rs#L1331-L1442)
- [crates/qms-api/src/routes/quality.rs:1444-1659](file://crates/qms-api/src/routes/quality.rs#L1444-L1659)

## 项目结构与路由位置

API 路由统一由 `lib.rs` 组装，召回相关三个端点挂载在 `/recalls` 之下：

| HTTP 方法 | 路径 | 处理函数 | 业务职责 |
|---|---|---|---|
| POST | `/api/v1/recalls` | `create_recall` | 生成编号与初始 OPEN 状态，投递 `qms.recall.started` |
| GET | `/api/v1/recalls` | `list_recalls` | 按 `created_at DESC, id DESC` 分页列出召回 |
| POST | `/api/v1/recalls/{id}/statutory` | `record_statutory` | 增量更新法定里程碑并返回最新时钟评估 |
| POST | `/api/v1/recalls/{id}/quantities` | `recall_quantities` | 验证类别迁移、做总量平衡、写入快照与分配行 |

```mermaid
graph TB
    Router["HTTP 路由器<br/>lib.rs"] --> C["POST /recalls<br/>create_recall"]
    Router --> L["GET /recalls<br/>list_recalls"]
    Router --> S["POST /recalls/{id}/statutory<br/>record_statutory"]
    Router --> Q["POST /recalls/{id}/quantities<br/>recall_quantities"]
    C --> DB[("PostgreSQL")]
    L --> DB
    S --> DB
    Q --> DB
    C --> Kernel["Kernel 纯函数<br/>business_code、ClockAssessment、RecallError"]
    S --> Kernel
    Q --> Kernel
```

**图表来源**
- [crates/qms-api/src/lib.rs:89-170](file://crates/qms-api/src/lib.rs#L89-L170)
- [crates/qms-api/src/routes/quality.rs:1207-1295](file://crates/qms-api/src/routes/quality.rs#L1207-L1295)

**章节来源**
- [crates/qms-api/src/lib.rs:89-170](file://crates/qms-api/src/lib.rs#L89-L170)

## 三类召回 API 总览

三类接口分别承担生命周期入口、查询、监管合规数据和数量平衡四类职责。它们共享同一张 `recalls` 主表以及 `recall_lot_allocations` 分配表；统计里程碑和回收量都使用事务隔离，并通过 tenant_id 进行租户级 Row Level Security 保护。

| API | 主要请求体字段 | 初始状态或基准 | 返回状态码 | 典型 outbox 事件 |
|---|---|---|---|---|
| POST /api/v1/recalls | `recall_level`、`scope`、`started_at` | `recall_no=RC+编码`、`status=OPEN` | 201 | `qms.recall.started` |
| GET /api/v1/recalls | `limit` | 无 | 200 | 无 |
| POST /api/v1/recalls/{id}/statutory | 可选 `risk_known_at`、`plan_reported_at`、`completed_at`、`summary_reported_at`、`last_progress_report_at`、`extension_regulator_ref`、`extension_until`、`sold_to_consumers`、`notification_sufficient`、`notification_failed_at` | COALESCE 增量 | 200 | 无 |
| POST /api/v1/recalls/{id}/quantities | `as_of`、`affected_quantity`、`unit`、`allocations`、`explanations` | `balanced = (difference == 0)` | 201 | `qms.recall.quantities_recorded` |

**章节来源**
- [crates/qms-api/src/routes/quality.rs:1207-1295](file://crates/qms-api/src/routes/quality.rs#L1207-L1295)
- [crates/qms-api/src/routes/quality.rs:1297-1324](file://crates/qms-api/src/routes/quality.rs#L1297-L1324)
- [crates/qms-api/src/routes/quality.rs:1331-1442](file://crates/qms-api/src/routes/quality.rs#L1331-L1442)
- [crates/qms-api/src/routes/quality.rs:1444-1659](file://crates/qms-api/src/routes/quality.rs#L1444-L1659)

## POST /api/v1/recalls 创建召回

### 鉴权

调用方必须拥有 `Action::StartRecall` 权限。该动作针对对象类型 `RECALL` 且当前尚未存在具体资源 ID，因此是全局资源级授权。

### 请求字段

| 字段 | 类型 | 是否必填 | 说明 |
|---|---|---|---|
| `recall_level` | 字符串 | 必填 | 支持值：`LEVEL_1`、`LEVEL_2`、`LEVEL_3` |
| `scope` | 字符串 | 必填 | 召回范围描述 |
| `started_at` | ISO 时间戳 | 必填 | 开始处置的时间基准 |
| `dry_run` | 布尔值 | 可选 | 为真时不持久化，直接返回预测响应 |

### 业务流程

创建流程依次完成参数解析、权限检查、预览分支判断、编号生成、事务写入、审计追加、outbox 投递、读回渲染及提交。

```mermaid
sequenceDiagram
    participant Caller as "客户端"
    participant Route as "create_recall"
    participant Auth as "鉴权层"
    participant TX as "数据库事务"
    participant Audit as "审计记录"
    participant Outbox as "Outbox 投递"

    Caller->>Route: POST /api/v1/recalls
    Route->>Auth: Action::StartRecall，对象 RECALL
    Auth-->>Route: 通过或拒绝
    Route->>Route: 解析 recall_level、scope、started_at
    Route->>Route: 解析 dry_run
    alt dry_run 为真
        Route-->>Caller: 200 + id、recall_no、recall_level、scope、status=OPEN、started_at
    else 正常提交
        Route->>TX: begin_tenant(tenant_id)
        TX->>TX: 插入 recalls，status=OPEN
        TX->>Audit: append_audit(RECALL_STARTED)
        TX->>Outbox: insert_outbox(qms.recall.started)
        TX->>TX: 读取 recalls
        TX-->>Route: PgRow
        Route->>TX: commit
        TX-->>Caller: 201 + 完整召回条目
    end
```

**图表来源**
- [crates/qms-api/src/routes/quality.rs:1207-1295](file://crates/qms-api/src/routes/quality.rs#L1207-L1295)

### 编号策略

业务编号由 `business_code("RC")` 生成，前缀固定为 `RC`。这使召回编号具备人类可读的前缀约定，也便于后续导出报表中按前缀过滤。

### 响应字段

创建响应包含 `id`、`recall_no`、`recall_level`、`scope`、`status=OPEN`、`started_at`；干跑模式下额外包含 `dry_run=true`。成功提交后实际返回由 `load_recall` 与 `recall_json` 渲染的完整记录，其中自动附带 `clock_assessment`。

**章节来源**
- [crates/qms-api/src/routes/quality.rs:1207-1295](file://crates/qms-api/src/routes/quality.rs#L1207-L1295)

## GET /api/v1/recalls 分页列表

### 参数

`limit` 查询参数经 `LimitQuery::resolved(200, 1000)` 约束：默认值为 200，最大值为 1000。

### 排序与返回

后端使用单一查询：

```text
SELECT * FROM recalls
WHERE tenant_id = $1
ORDER BY created_at DESC, id DESC
LIMIT $2
```

返回值是一个 `{ items, total }` 包装对象：

| 字段 | 类型 | 含义 |
|---|---|---|
| `items` | 数组 | 每条为一次召回记录 |
| `total` | 整数 | 本次返回列表的实际条数，即 `items.len()` |

### 单条结构

| 字段 | 来源 | 含义 |
|---|---|---|
| `id` | `recalls.id` | 召回内部标识 |
| `tenant_id` | `recalls.tenant_id` | 所属租户 |
| `recall_no` | `recalls.recall_no` | RC 前缀业务编号 |
| `recall_level` | `recalls.recall_level` | LEVEL_1 / LEVEL_2 / LEVEL_3 |
| `scope` | `recalls.scope` | 召回范围 |
| `status` | `recalls.status` | 当前流程状态 |
| `started_at` | `recalls.started_at` | 开始时间 |
| `created_by_actor_id` | `recalls.created_by_actor_id` | 创建者 Actor |
| `created_at` | `recalls.created_at` | 创建时间 |
| `clock_assessment` | 实时计算 | 基于现存里程碑的时钟评估 |

**章节来源**
- [crates/qms-api/src/routes/quality.rs:1297-1324](file://crates/qms-api/src/routes/quality.rs#L1297-L1324)
- [crates/qms-api/src/routes/quality.rs:181-200](file://crates/qms-api/src/routes/quality.rs#L181-L200)

## POST /api/v1/recalls/{id}/statutory 法定里程碑

### 鉴权

此端点要求 `Action::StartRecall`，并且必须携带资源级 `recall_id` 授权。它允许持有启动召回权限的人对同一召回继续填写证据，而不是引入新的专用授权名。

### 字段与语义

所有日期字段都是可选的，即使传入 `null` 也不会覆盖数据库已有值。SQL 通过 `COALESCE($x, column_name)` 实现增量更新，因此重复调用是幂等的占位：只有显式提供的值才会覆盖原有记录。

| 字段 | 类型 | 语义 |
|---|---|---|
| `risk_known_at` | 时间戳 | 已知风险日，作为一级时钟偏移基准 |
| `plan_reported_at` | 时间戳 | 召回计划上报日 |
| `completed_at` | 时间戳 | 召回完成日 |
| `summary_reported_at` | 时间戳 | 总结报告完成日 |
| `last_progress_report_at` | 时间戳 | 最近进度报告日 |
| `progress_report_exempt` | 布尔 | 是否为免报进度 |
| `extension_regulator_ref` | 文本 | 监管延期批准引用 |
| `extension_until` | 时间戳 | 监管批准的延期截止 |
| `sold_to_consumers` | 布尔 | 确认产品已售出消费者 |
| `notification_sufficient` | 布尔 | 通知充分性 |
| `notification_failed_at` | 时间戳 | 通知失败时间 |

### 更新时序

```mermaid
flowchart TD
    Start(["进入 record_statutory"]) --> Auth{"Action::StartRecall 且<br/>resource_id=recall_id？"}
    Auth -->|否| Reject["返回鉴权错误"]
    Auth -->|是| Dry{"dry_run？"}
    Dry -->|是| Precompute["读取现有召回<br/>计算时钟评估"]
    Dry --> Preview["返回 200 + dry_run"]
    Dry -->|否| OpenTx["开启租户事务"]
    OpenTx --> Exists{"recall_id 是否存在？"}
    Exists -->|否| NotFound["RECALL_NOT_FOUND"]
    Exists -->|是| Update["COALESCE 增量更新里程碑"]
    Update --> Audit["写入 RECALL_STATUTORY_RECORDED"]
    Audit --> ReadBack["重新读取 recalls"]
    ReadBack --> Commit["提交事务"]
    Commit --> Response["返回 200 + clock_assessment"]
```

**图表来源**
- [crates/qms-api/src/routes/quality.rs:1331-1442](file://crates/qms-api/src/routes/quality.rs#L1331-L1442)

### 字段映射到存储

迁移语句将新增 11 个列。注意 `progress_report_exempt` 带有 NOT NULL DEFAULT false，而其余时间戳和布尔标记默认可为空。

**章节来源**
- [crates/qms-api/src/routes/quality.rs:1331-1442](file://crates/qms-api/src/routes/quality.rs#L1331-L1442)
- [migrations/20261205000006_recall_statutory.sql:1-12](file://migrations/20261205000006_recall_statutory.sql#L1-L12)

## POST /api/v1/recalls/{id}/quantities 回收量对账

### 鉴权

此端点使用 `Action::WriteRecord` 并绑定 `recall_id` 资源。相比 `StartRecall`，它更贴近“写入某条召回数量”的细粒度意图。

### 请求模型

| 字段 | 类型 | 说明 |
|---|---|---|
| `as_of` | 时间戳 | 批次快照时间 |
| `affected_quantity` | 整数 | 受影响总量 |
| `unit` | 字符串 | 计量单位 |
| `allocations[]` | 对象数组 | 每个批号的分项分类数量 |
| `explanations[]` | 对象数组 | 差额原因与负责人 |

每个 allocation 包含：

| 子字段 | 类型 | 说明 |
|---|---|---|
| `lot_ref` | 字符串 | 批号引用 |
| `quantity` | 整数 | 非负数量 |
| `unit` | 字符串 | 必须与请求 unit 一致 |
| `category` | 字符串 | 必须为允许的 QuantityCategory 枚举值 |

每个 explanation 包含：

| 子字段 | 类型 | 说明 |
|---|---|---|
| `difference` | 整数 | 参与解释差额的金额 |
| `reason` | 字符串 | 不能为空 |
| `named_owner` | 字符串 | 不能为空 |

### 验证顺序

系统在事务内先加载现有 batch 分配行，再逐个执行 `validate_lot_transition`，最后才执行 `check_balance`。这种顺序能够避免一批次在类别迁移的同时静默改变数量。

```mermaid
flowchart TD
    Entry(["进入 recall_quantities"]) --> Parse["解析 as_of、affected_quantity、unit"]
    Parse --> Categories["解析 allocations.category"]
    Categories --> Tx["开启租户事务"]
    Tx --> LoadExisting["查询 recall_lot_allocations"]
    LoadExisting --> ValidateEach["逐批号 validate_lot_transition"]
    ValidateEach --> Check["check_balance 总量与解释"]
    Check -->|失败| Error["RECALL_* 未正确处理错误"]
    Check -->|成功| Snapshot["计算 balanced=difference==0"]
    Snapshot --> Dry{"dry_run？"}
    Dry -->|是| Rollback["回滚事务并返回 200"]
    Dry -->|否| InsertSnapshot["插入 recall_quantity_snapshots"]
    InsertSnapshot --> UpsertAlloc["upsert recall_lot_allocations"]
    UpsertAlloc --> AppendAudit["记录 RECALL_QUANTITIES_RECORDED"]
    AppendAudit --> SendOutbox["投递 qms.recall.quantities_recorded"]
    SendOutbox --> Commit["提交并返回 201"]
```

**图表来源**
- [crates/qms-api/src/routes/quality.rs:1444-1659](file://crates/qms-api/src/routes/quality.rs#L1444-L1659)

### 核心校验规则

| 校验 | 触发条件 | 错误代码 |
|---|---|---|
| 空分配 | `allocations` 为空 | `RECALL_NO_ALLOCATIONS` |
| 批号重复 | 同一 `lot_ref` 出现多次 | `RECALL_DUPLICATE_LOT` |
| 单位不一致 | allocation unit ≠ 请求 unit | `RECALL_UNIT_MISMATCH` |
| 负数量 | allocation quantity < 0 | `RECALL_NEGATIVE_QUANTITY` |
| 不平衡 | `difference != 0` 且 no explanations | `RECALL_BALANCE_NOT_MET` |
| 解释缺失 | difference 非 0，但没有有效 explanation | `REBALANCING` 语义下对应差额错误 |
| 解释原因为空 | `reason` 为空 | `RECALL_EXPLANATION_REASON_REQUIRED` |
| 负责人为空 | `named_owner` 为空 | `RECALL_EXPLANATION_OWNER_REQUIRED` |
| 解释求和错误 | explanation.difference 之和 ≠ difference | `RECALL_EXPLANATION_MISMATCH` |
| 批号不存在 | 建议批号不在已有 allocation | `RECALL_UNKNOWN_LOT` |
| 非法类别迁移 | `allowed_transition(from,to)` 为假 | `RECALL_ILLEGAL_CATEGORY_TRANSITION` |
| 数量变化 | 已有 quantity 与提议不同 | `RECALL_LOT_QUANTITY_MISMATCH` |

### 类别迁移限制

可迁移方向如下：

| 起始类别 | 可迁移目标 |
|---|---|
| `INVENTORY_HELD` | `RECOVERED_PENDING_DISPOSAL`、`DISPOSED` |
| `IN_TRANSIT_CONTROLLED` | `INVENTORY_HELD`、`RECOVERED_PENDING_DISPOSAL` |
| `UNRECOVERED` | `INVENTORY_HELD`、`RECOVERED_PENDING_DISPOSAL`、`IN_TRANSIT_CONTROLLED` |
| `RECOVERED_PENDING_DISPOSAL` | `DISPOSED` |
| `DISPOSED` | 不允许迁移 |

### 存储写入

| 表 | 写入时机 | 用途 |
|---|---|---|
| `recall_quantity_snapshots` | 每次正常提交 | 保存批次快照、差异和分类 JSON |
| `recall_lot_allocations` | 每个 allocation | 以 `(tenant_id, recall_id, lot_ref)` 唯一键做 `ON CONFLICT DO UPDATE` |

快照记录包含 `balanced` 标志。当 `difference == 0` 时为 true，否则为 false。无论是否平衡，都会写入 `categories`、`allocations`、`explanations` 的 JSON，便于事后审计追踪。

**章节来源**
- [crates/qms-api/src/routes/quality.rs:1444-1659](file://crates/qms-api/src/routes/quality.rs#L1444-L1659)
- [crates/qms-kernel/src/recall.rs:201-347](file://crates/qms-kernel/src/recall.rs#L201-L347)

## 召回时钟计算

召回时钟不是静态配置，而是 `assess(level, StatutoryMilestones, now)` 的纯函数结果。输入是当前召回级别、已收集里程碑与评估时刻；输出为公开公告要求和发现清单。

### 级别与时限

| 级别 | 启动小时 | 完成天数 | 进度报告间隔（天） | 是否可能免报进度 |
|---|---|---|---|---|
| LEVEL_1 | 24 | 10 | 1 | 否 |
| LEVEL_2 | 36 | 20 | 5 | 是 |
| LEVEL_3 | 48 | 30 | 10 | 是 |

### 已知级别未知时的行为

当 `risk_known_at` 为空时，无法推算任何起始窗口。系统不会主动报错，而是让时钟评估保持空白 findings。此时 `public_notice_required` 仍由 `may_claim_no_public_notice` 决定：只有在已明确产品未售出消费者、通知充分且未记录通知失败时才可能豁免公开公告。因此默认状态下系统倾向于保留公开公告要求，而不是假定可以免除。

### 主要发现

| 发现代码 | 含义 | 截止期 |
|---|---|---|
| `START_OVERDUE` | 已完成的启动步骤迟于监管窗口，或缺少启动步骤且窗口已过期 | 有风险已知日 + `start_hours` |
| `START_PENDING` | 启动步骤仍未完成，但仍在窗口内 | 同 `START_OVERDUE` |
| `EXTENSION_NOT_APPROVED` | 提交了延期截止时间，但未提供监管批准引用 | 无 |
| `COMPLETION_OVERDUE` | 实际完成超过有效截止时间 | 有效截止或批准延期截止 |

### 延期机制

延期只在 `extension_regulator_ref` 非空时成立。若提供了 `extension_until` 但没有有效批准引用，会立即产出 `EXTENSION_NOT_APPROVED`。有效截止时间取批准后的延期时间与原始截止日期中较晚者，从而实现“经批准后可延后”的规则。

```mermaid
stateDiagram-v2
    [*] --> 风险未知
    风险未知 --> 启动等待 : "风险已知日到达"
    风险未知 --> 公开公告默认保留 : "未明确无需公告"
    启动等待 --> 启动逾期 : "超过 start_hours"
    启动等待 --> 计划上报 : "在窗口内完成启动"
    计划上报 --> 超期 : "超过 completion_days"
    计划上报 --> 批准延期 : "提供 extension_regulator_ref"
    批准延期 --> 完成 : "在延期截止前"
    计划上报 --> 完成 : "在原始截止前"
    完成 --> 总结报告 : "SUMMARY_REPORT_DAYS"
    完成 --> 进度报告循环 : "按 progress_report_days"
    进度报告循环 --> 完成
```

**图表来源**
- [crates/qms-kernel/src/recall_clocks.rs:20-90](file://crates/qms-kernel/src/recall_clocks.rs#L20-L90)
- [crates/qms-kernel/src/recall_clocks.rs:90-200](file://crates/qms-kernel/src/recall_clocks.rs#L90-L200)

**章节来源**
- [crates/qms-kernel/src/recall_clocks.rs:1-200](file://crates/qms-kernel/src/recall_clocks.rs#L1-L200)
- [crates/qms-kernel/src/recall_clocks.rs:200-297](file://crates/qms-kernel/src/recall_clocks.rs#L200-L297)

## 数据结构：QuantityCategory、LotAllocation、Explanation

### QuantityCategory 枚举

该枚举表示五个互斥的召回数量类别，并通过 `SCREAMING_SNAKE_CASE` 序列化为大写下划线名称：

- `INVENTORY_HELD`
- `RECOVERED_PENDING_DISPOSAL`
- `DISPOSED`
- `IN_TRANSIT_CONTROLLED`
- `UNRECOVERED`

`as_str()` 提供稳定字符串键；`parse()` 从字符串反向匹配 `ALL` 常量数组，因此新增枚举时必须同步扩展该数组，否则前端或外部系统传入的新值会被拒绝。`ALL` 的存在使得总量聚合可以保证所有类别都有条目，包括值为 0 的类别。

### LotAllocation

`LotAllocation` 代表“某个批号在某个类别下的数量与单位”。它是批量校验的基本单元，也是 `recall_lot_allocations` 表的映射对象。

### Explanation

`Explanation` 只承担一个角色：对不能归入五类分配的数量差额给出可审计的原因。它必须同时具有非空的 `reason` 和 `named_owner`；其 `difference` 总和必须精确等于 `check_balance` 得到的 `difference`。

### 结构关系

```mermaid
classDiagram
    class QuantityCategory {
        +ALL
        +as_str() string
        +parse(value) QuantityCategory
    }
    class LotAllocation {
        +string lot_ref
        +i64 quantity
        +string unit
        +QuantityCategory category
    }
    class Explanation {
        +i64 difference
        +string reason
        +string named_owner
    }
    class QuantityBalance {
        +i64 affected
        +string unit
        +BTreeMap categories
        +i64 difference
    }
    class LotTransition {
        +QuantityCategory from
        +QuantityCategory to
        +i64 quantity
    }
    class RecallError {
        +code() string
        +message() string
    }
    QuantityCategory --> LotAllocation : "属于"
    LotAllocation --> LotTransition : "被转换"
    LotAllocation --> RecallError : "违反规则时返回"
    Explanation --> QuantityBalance : "解释余额差额"
```

**图表来源**
- [crates/qms-kernel/src/recall.rs:24-115](file://crates/qms-kernel/src/recall.rs#L24-L115)
- [crates/qms-kernel/src/recall.rs:115-200](file://crates/qms-kernel/src/recall.rs#L115-L200)

**章节来源**
- [crates/qms-kernel/src/recall.rs:24-200](file://crates/qms-kernel/src/recall.rs#L24-L200)

## 错误码表

所有 `RecallError` 最终通过 `ApiError::unprocessable` 返回给客户端。下表汇总了各变体的稳定错误码。

| 错误变体 | 错误码 | 典型含义 |
|---|---|---|
| `EmptyAllocations` | `RECALL_NO_ALLOCATIONS` | 至少需要一个批次分配 |
| `DuplicateLot` | `RECALL_DUPLICATE_LOT` | 同一批号出现在多个类别 |
| `UnitMismatch` | `RECALL_UNIT_MISMATCH` | 批次单位与召回单位不一致 |
| `NegativeQuantity` | `RECALL_NEGATIVE_QUANTITY` | 数量为负数 |
| `BalanceNotMet` | `RECALL_BALANCE_NOT_MET` | 受影响总量不等于已分配总数 |
| `ExplanationMismatch` | `RECALL_EXPLANATION_MISMATCH` | 解释差额的合计不等于差异 |
| `EmptyExplanationReason` | `RECALL_EXPLANATION_REASON_REQUIRED` | 缺少原因 |
| `EmptyExplanationOwner` | `RECALL_EXPLANATION_OWNER_REQUIRED` | 缺少负责人 |
| `LotQuantityMismatch` | `RECALL_LOT_QUANTITY_MISMATCH` | 批次迁移期间数量发生变化 |
| `IllegalCategoryTransition` | `RECALL_ILLEGAL_CATEGORY_TRANSITION` | 类别迁移非法 |
| `UnknownLot` | `RECALL_UNKNOWN_LOT` | 批号不属于本召回 |

另外还存在两个与对象查找相关的错误：

| 场景 | 错误码 |
|---|---|
| 找不到召回 | `RECALL_NOT_FOUND` |
| 创建或记录过程中其他 API 错误 | 由各业务模块的错误转换器决定 |

**章节来源**
- [crates/qms-kernel/src/recall.rs:115-200](file://crates/qms-kernel/src/recall.rs#L115-L200)
- [crates/qms-api/src/routes/quality.rs:181-200](file://crates/qms-api/src/routes/quality.rs#L181-L200)
- [crates/qms-api/src/routes/quality.rs:276-290](file://crates/qms-api/src/routes/quality.rs#L276-L290)

## 事件工作流与审计链

召回案例与质量事件解耦，二者不共享同一个实体表，但共享 actor 鉴权模型和审计链基础设施。召回通过 `insert_outbox` 发出 outbox 事件；外部 worker 负责投递，业务系统可以通过 `/api/v1/outbox` 查询投递状态，也可通过 `/api/v1/outbox/{id}/replay` 手动重放。

| 操作 | 审计事件 | outbox 事件 | 资源标识 |
|---|---|---|---|
| 创建召回 | `RECALL_STARTED` | `qms.recall.started` | `RECALL.{id}` |
| 记录法定里程碑 | `RECALL_STATUTORY_RECORDED` | 无 | `RECALL.{id}` |
| 记录回收量 | `RECALL_QUANTITIES_RECORDED` | `qms.recall.quantities_recorded` | `RECALL.{id}` |

`qms.recall.started` 携带 `recall_id`、`recall_no`、`level`；`qms.recall.quantities_recorded` 携带 `recall_id`、`snapshot_id`、`difference`、`balanced`。后者便于下游流程在回收量达成平衡后再推进公告、销毁或分销决策。

```mermaid
sequenceDiagram
    participant Call as "调用方"
    participant Api as "quality route"
    participant Db as "数据库事务"
    participant Ob as "Outbox"
    participant Worker as "Outbox Worker"
    participant Down as "下游消费方"

    Call->>Api: POST recalls/statutory or quantities
    Api->>Db: UPDATE 或 INSERT
    Db->>Ob: 写入 outbox 表
    Api-->>Call: 成功响应
    Worker->>Ob: 拉取待投递
    Worker->>Down: 投递 cloud event
    Down-->>Worker: 投递结果
    Worker->>Ob: 更新投递尝试
```

**图表来源**
- [crates/qms-api/src/routes/quality.rs:1260-1295](file://crates/qms-api/src/routes/quality.rs#L1260-L1295)
- [crates/qms-api/src/routes/quality.rs:1410-1442](file://crates/qms-api/src/routes/quality.rs#L1410-L1442)
- [crates/qms-api/src/routes/quality.rs:1626-1659](file://crates/qms-api/src/routes/quality.rs#L1626-L1659)

**章节来源**
- [crates/qms-api/src/routes/quality.rs:1260-1295](file://crates/qms-api/src/routes/quality.rs#L1260-L1295)
- [crates/qms-api/src/routes/quality.rs:1410-1442](file://crates/qms-api/src/routes/quality.rs#L1410-L1442)
- [crates/qms-api/src/routes/quality.rs:1626-1659](file://crates/qms-api/src/routes/quality.rs#L1626-L1659)

## curl 示例

以下示例假设基础 URL 为服务器根地址，并由平台 login handler 签发 token。

### 创建召回

```bash
curl -X POST "${BASE}/api/v1/recalls" \
  -H "Authorization: Bearer ${TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{
    "recall_level": "LEVEL_2",
    "scope": "LOT-2026-IVBAG-SAMPLE",
    "started_at": "'$(date --iso-8601=seconds)'",
    "dry_run": false
  }'
```

### 预览创建

```bash
curl -X POST "${BASE}/api/v1/recalls" \
  -H "Authorization: Bearer ${TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{
    "recall_level": "LEVEL_1",
    "scope": "DRY-RUN-SCOPE",
    "started_at": "'$(date --iso-8601=seconds)'"
  }'
```

### 获取召回列表

```bash
curl "${BASE}/api/v1/recalls?limit=50" \
  -H "Authorization: Bearer ${TOKEN}"
```

### 记录法定里程碑

```bash
curl -X POST "${BASE}/api/v1/recalls/${RECALL_ID}/statutory" \
  -H "Authorization: Bearer ${TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{
    "risk_known_at": "2026-11-01T10:00:00Z",
    "plan_reported_at": "2026-11-01T12:00:00Z",
    "extension_regulator_ref": "REG-2026-EXT-001",
    "extension_until": "2026-12-01T00:00:00Z"
  }'
```

### 记录回收量

```bash
curl -X POST "${BASE}/api/v1/recalls/${RECALL_ID}/quantities" \
  -H "Authorization: Bearer ${TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{
    "as_of": "2026-12-01T09:00:00Z",
    "affected_quantity": 1000,
    "unit": "PCS",
    "allocations": [
      {"lot_ref": "L1", "quantity": 400, "unit": "PCS", "category": "INVENTORY_HELD"},
      {"lot_ref": "L2", "quantity": 300, "unit": "PCS", "category": "RECOVERED_PENDING_DISPOSAL"},
      {"lot_ref": "L3", "quantity": 300, "unit": "PCS", "category": "UNRECOVERED"}
    ]
  }'
```

E2E 测试中还演示了动态时间构造、`dry_run: false` 强制提交，以及对 `clock_assessment.findings[].code` 的断言。这些用例可作为真实调用的参考契约。

**章节来源**
- [apps/web/e2e/recall-statutory.spec.ts:1-60](file://apps/web/e2e/recall-statutory.spec.ts#L1-L60)

## 性能与并发特征

| 维度 | 行为 |
|---|---|
| 列表查询 | 单条 `SELECT`，依赖 `tenant_id` 与 `created_at, id` 倒序，分页上限 1000 |
| 创建写入 | 单个事务内完成插入、审计、outbox 插入与读回，提交后返回 201 |
| 法定里程碑 | 全部使用 `COALESCE`，适合高频小改动，避免客户端维护上次写入值 |
| 回收量写入 | 每个 allocation 一条带冲突更新的 upsert，适用于增量修正 |
| 快照历史 | `recall_quantity_snapshots` 保存每次提交的分类、分配与解释 JSON |
| 并发安全 | 所有变更在同一 `begin_tenant` 事务中执行；DDL 与 outbox worker 另起独立通道 |
| 超时控制 | `completion_days`、`progress_report_days`、`summa ry_reported_at` 等由时钟函数判定，而非后台定时任务强制修改状态 |

`recall_lot_allocations` 的冲突键为 `(tenant_id, recall_id, lot_ref)`，因此同租户户同一召回的同一批号不会创建重复行；新提交只会覆盖数量和分类并刷新快照与更新时间。

**章节来源**
- [crates/qms-api/src/routes/quality.rs:1297-1324](file://crates/qms-api/src/routes/quality.rs#L1297-L1324)
- [crates/qms-api/src/routes/quality.rs:1553-1620](file://crates/qms-api/src/routes/quality.rs#L1553-L1620)

## 常见问题排查

| 现象 | 可能原因 | 处理方法 |
|---|---|---|
| 返回 `RECALL_NO_ALLOCATIONS` | `allocations` 为空 | 至少提供一个批次分配 |
| 返回 `RECALL_DUPLICATE_LOT` | `lot_ref` 在多个类别中出现 | 将同一批号只放在一个类别 |
| 返回 `RECALL_UNIT_MISMATCH` | allocation.unit 与请求 unit 不同 | 统一为 `unit` 字段指定的单位 |
| 返回 `RECALL_ILLEGAL_CATEGORY_TRANSITION` | 从 `DISPOSED` 移出，或回到不合法旧类别 | 只能向定义的方向迁移 |
| 返回 `RECALL_LOT_QUANTITY_MISMATCH` | 提交时批号数量发生变化 | 保持与上一版本的 quantity 相同 |
| 返回 `RECALL_BALANCE_NOT_MET` | 影响数量不等于分类总和，也未提供任何解释 | 补充 `explanations` 使其 `difference` 之和精确匹配 |
| 返回 `RECALL_EXPLANATION_MISMATCH` | 解释差额的求和不等于余额差 | 调整每个 explanation 的 `difference` |
| 返回 `RECALL_UNKNOWN_LOT` | 建议在已有 batch 之外新建批号 | 先用正确 batch 引用或先补充既有数据 |
| 法定评估显示 `START_OVERDUE` | `started_at` 晚于 `risk_known_at + start_hours`，或缺少启动步骤 | 修正时间顺序或补交 `started_at` |
| 法定评估显示 `EXTENSION_NOT_APPROVED` | 有 `extension_until` 但没有非空 `extension_regulator_ref` | 先记录监管批准引用 |
| 列表 `total` 与实际数组长度不符合预期 | `total` 是本页实际记录数，不是全表总数 | 用 `limit` 分页遍历 |
| 事件迟迟未出现 | outbox 尚未投递或投递失败 | 查看 `/api/v1/outbox` 并手工 replay |

**章节来源**
- [crates/qms-kernel/src/recall.rs:115-200](file://crates/qms-kernel/src/recall.rs#L115-L200)
- [crates/qms-kernel/src/recall.rs:201-347](file://crates/qms-kernel/src/recall.rs#L201-L347)
- [crates/qms-api/src/routes/quality.rs:1520-1620](file://crates/qms-api/src/routes/quality.rs#L1520-L1620)

## 结论

召回 API 的设计把三类关注点清晰分开：创建接口负责编号生成、初始状态、审计和启动事件；统计接口负责不可缺省的法定里程碑增量更新；回收量接口负责严格的类别迁移与总量平衡。两者都不存储临时时钟结果，而是在每次读取或提交时以 `assess` 纯函数重新计算，从而保证时钟始终反映真实里程碑。回收量则通过 `snapshots` 与 `on conflict update` 兼顾追溯性与幂等修正能力。

生产集成时建议先使用 `dry_run` 走一遍完整流程，再切换到真正提交；对外部消费者优先订阅 `qms.recall.started` 和 `qms.recall.quantities_recorded`，并根据 `balanced` 标志决定是否进入公告、销毁或继续跟踪流程。