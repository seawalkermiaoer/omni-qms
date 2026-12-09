# 回收量快照与 Lot 分配平衡校验 API

<cite>
**本文档引用的文件 **
- [quality.rs](file://crates/qms-api/src/routes/quality.rs)
- [recall.rs](file://crates/qms-kernel/src/recall.rs)
- [lib.rs](file://crates/qms-api/src/lib.rs)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构定位](#项目结构定位)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [端点与请求体](#端点与请求体)
6. [校验与迁移规则](#校验与迁移规则)
7. [数据库写入与响应模型](#数据库写入与响应模型)
8. [Dry Run 语义](#dry-run-语义)
9. [完整调用流程](#完整调用流程)
10. [依赖关系分析](#依赖关系分析)
11. [性能考量](#性能考量)
12. [故障排查指南](#故障排查指南)
13. [结论](#结论)

## 简介
本 API 用于在质量管理系统中记录一次召回数量快照，并把每个批次（Lot）按五类互斥数量分类进行重新归属；同时通过“受影响总量 = 各分类汇总 + 未解释差额”的数学等式完成平衡校验。若未完全平衡，则必须用带责任人名的说明项补齐差额。该能力由 API 层路由实现，具体状态迁移、总量汇总、错误类型和消息均收敛在 `qms-kernel::recall` 内核模块中。

该功能覆盖以下设计目标：
- 每批只能在五个类别之间按合法迁移图转移，且数量不得变更。
- 五个类别的分配总量必须等于调用方声明的 `affected_quantity`。
- 余额差额必须用 `explanations[]` 明确解释并命名责任人。
- 成功调用会追加审计日志，并通过 Outbox 投递领域事件。
- `dry_run` 可预览完整结果而不上锁写库。

**本节未直接分析源码文件。**

## 项目结构定位
相关实现集中在两个位置：

| 层次 | 文件 | 职责 |
|---|---|---|
| HTTP 路由与资源授权 | [quality.rs:1430-1659](file://crates/qms-api/src/routes/quality.rs#L1430-L1659) | 解析请求、鉴权、加载现有分配、触发内核校验、构造快照、写入 SQL、追加审计与 Outbox |
| 内核校验逻辑 | [recall.rs:1-347](file://crates/qms-kernel/src/recall.rs#L1-L347) | `QuantityCategory`、`RecallError`、`allowed_transition`、`category_totals`、`check_balance`、`validate_lot_transition` |
| 路由注册 | [lib.rs:130-140](file://crates/qms-api/src/lib.rs#L130-L140) | 将 `/api/v1/recalls/{id}/quantities` 指向 `recall_quantities` |

```mermaid
graph TB
    subgraph "API 层"
        Router["Axum 路由<br/>/recalls/{id}/quantities"]
        Handler["quality::recall_quantities"]
    end

    subgraph "内核层"
        Kernel["qms_kernel::recall"]
        Allowed["allowed_transition"]
        Totals["category_totals"]
        Balance["check_balance"]
        Transition["validate_lot_transition"]
    end

    Router --> Handler
    Handler --> Kernel
    Handler --> Allowed
    Handler --> Totals
    Handler --> Balance
    Handler --> Transition
```

**图表来源**
- [lib.rs:130-140](file://crates/qms-api/src/lib.rs#L130-L140)
- [quality.rs:1430-1659](file://crates/qms-api/src/routes/quality.rs#L1430-L1659)
- [recall.rs:190-347](file://crates/qms-kernel/src/recall.rs#L190-L347)

**章节来源**
- [lib.rs:130-140](file://crates/qms-api/src/lib.rs#L130-L140)
- [quality.rs:1430-1659](file://crates/qms-api/src/routes/quality.rs#L1430-L1659)
- [recall.rs:1-347](file://crates/qms-kernel/src/recall.rs#L1-L347)

## 核心组件

### 数据与枚举
| 名称 | 类型定义路径 | 作用 |
|---|---|---|
| `QuantityCategory` | [recall.rs:18-47](file://crates/qms-kernel/src/recall.rs#L18-L47) | 五个互斥召回数量类别，支持字符串解析与大写蛇形序列化 |
| `AllocationInput` | [quality.rs:1430-1434](file://crates/qms-api/src/routes/quality.rs#L1430-L1434) | HTTP 输入中的单条批次分配 |
| `ExplanationInput` | [quality.rs:1436-1440](file://crates/qms-api/src/routes/quality.rs#L1436-L1440) | HTTP 输入中的差额说明项 |
| `LotAllocation` | [recall.rs:50-58](file://crates/qms-kernel/src/recall.rs#L50-L58) | 已解析的批次分配，含类别、数量、单位与批次引用 |
| `Explanation` | [recall.rs:61-65](file://crates/qms-kernel/src/recall.rs#L61-L65) | 已解析的差额说明 |
| `QuantityBalance` | [recall.rs:68-73](file://crates/qms-kernel/src/recall.rs#L68-L73) | 平衡检查返回的结构化结果 |
| `LotTransition` | [recall.rs:76-80](file://crates/qms-kernel/src/recall.rs#L76-L80) | 经校验的批次迁移结果 |

### 错误与错误码
`RecallError` 集中映射所有业务失败场景，并在代码中提供稳定错误码与人类可读消息。

| 错误字段或变体 | 错误码 | 语义 |
|---|---|---|
| `EmptyAllocations` | `RECALL_NO_ALLOCATIONS` | 未提供任何批次分配 |
| `DuplicateLot { .. }` | `RECALL_DUPLICATE_LOT` | 同一批次出现在多个类别 |
| `UnitMismatch { .. }` | `RECALL_UNIT_MISMATCH` | 分配单位与召回单位不一致 |
| `NegativeQuantity { .. }` | `RECALL_NEGATIVE_QUANTITY` | 数量小于零，包括 `affected_quantity < 0` |
| `BalanceNotMet { .. }` | `RECALL_BALANCE_NOT_MET` | 分配总和未平衡差额且无解释 |
| `ExplanationMismatch { .. }` | `RECALL_EXPLANATION_MISMATCH` | 解释总和与差额不等 |
| `EmptyExplanationReason` | `RECALL_EXPLANATION_REASON_REQUIRED` | 某条说明缺少原因 |
| `EmptyExplanationOwner` | `RECALL_EXPLANATION_OWNER_REQUIRED` | 某条说明缺少责任人 |
| `LotQuantityMismatch { .. }` | `RECALL_LOT_QUANTITY_MISMATCH` | 迁移时批次数量发生变更 |
| `IllegalCategoryTransition { .. }` | `RECALL_ILLEGAL_CATEGORY_TRANSITION` | 类别迁移不在允许迁移图中 |
| `UnknownLot { .. }` | `RECALL_UNKNOWN_LOT` | 提交的批次不在当前召回中 |

错误统一映射为未处理请求类型的 API 错误，便于前端以 422 系列错误呈现。

**章节来源**
- [recall.rs:18-80](file://crates/qms-kernel/src/recall.rs#L18-L80)
- [recall.rs:83-188](file://crates/qms-kernel/src/recall.rs#L83-L188)
- [quality.rs:1560-1576](file://crates/qms-api/src/routes/quality.rs#L1560-L1576)

## 架构总览

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Router as "Axum 路由"
    participant Handler as "recall_quantities"
    participant Tx as "租户事务"
    participant Kernel as "qms_kernel::recall"
    participant DB as "PostgreSQL"

    Client->>Router: "POST /api/v1/recalls/{id}/quantities"
    Router->>Handler: "携带 JSON 请求体"
    Handler->>Tx: "begin_tenant(tenant_id)"
    Handler->>Tx: "SELECT recall WHERE tenant_id & id"
    Handler->>Tx: "SELECT recall_lot_allocations"
    Handler->>Kernel: "validate_lot_transition(existing, proposed)"
    Kernel-->>Handler: "LotTransition 或 RecallError"
    Handler->>Kernel: "check_balance(affected, unit, allocations, explanations)"
    Kernel-->>Handler: "QuantityBalance"
    alt dry_run 已启用
        Handler->>Tx: "rollback()"
        Handler-->>Client: "200 OK 加 dry_run:true"
    else dry_run 关闭
        Handler->>DB: "INSERT recall_quantity_snapshots"
        loop 逐 allocation
            Handler->>DB: "INSERT ... ON CONFLICT DO UPDATE recall_lot_allocations"
        end
        Handler->>Tx: "append_audit(RECALL_QUANTITIES_RECORDED)"
        Handler->>Tx: "insert_outbox(qms.recall.quantities_recorded)"
        Handler->>Tx: "commit()"
        Handler-->>Client: "201 CREATED"
    end
```

**图表来源**
- [quality.rs:1444-1659](file://crates/qms-api/src/routes/quality.rs#L1444-L1659)
- [recall.rs:198-347](file://crates/qms-kernel/src/recall.rs#L198-L347)

## 端点与请求体

### 端点签名
| 项目 | 值 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/recalls/:id/quantities` |
| URL 参数 | `id`: UUID，召回对象标识 |
| 权限 | `Action::WriteRecord` + RECALL 资源级授权 |
| 请求主体 | JSON |
| 成功响应 | `201 Created`，或 `dry_run` 时 `200 OK` |
| 普通校验失败 | 422 Unprocessable Entity |
| 资源不存在 | 404 Not Found |

路径注册位于模块路由表中：

| 注册方式 | 目标 |
|---|---|
| `.route("/recalls/{id}/quantities", post(quality::recall_quantities))` | [lib.rs:135](file://crates/qms-api/src/lib.rs#L135) |

**章节来源**
- [lib.rs:130-140](file://crates/qms-api/src/lib.rs#L130-L140)
- [quality.rs:1444-1456](file://crates/qms-api/src/routes/quality.rs#L1444-L1456)

### 请求字段

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `as_of` | UTC datetime | 是 | 快照业务时间戳 |
| `affected_quantity` | i64 | 是 | 本次待平衡的数量 |
| `unit` | string | 是 | 本次计量单位 |
| `allocations[]` | array | 是 | 批次重新分配列表 |
| `explanations[]` | array | 条件必填 | 当分配余额不为零时需要 |
| `dry_run` | boolean | 否 | 为真时仅预览、不写库 |

#### `AllocationInput`

| 字段 | 类型 | 说明 |
|---|---|---|
| `lot_ref` | string | 批次引用 |
| `quantity` | i64 | 该批次在该类别中的数量 |
| `unit` | string | 该分配使用的单位 |
| `category` | string | 大写蛇形类别名，必须在 `QuantityCategory` 之内 |

#### `ExplanationInput`

| 字段 | 类型 | 说明 |
|---|---|---|
| `difference` | i64 | 该条说明所解释的数量差额 |
| `reason` | string | 差额原因，不能为空 |
| `named_owner` | string | 责任方，不能为空 |

`category` 若无法被 `QuantityCategory::parse` 识别，会在解析阶段即返回 validation 错误。

**章节来源**
- [quality.rs:1430-1478](file://crates/qms-api/src/routes/quality.rs#L1430-L1478)
- [recall.rs:18-47](file://crates/qms-kernel/src/recall.rs#L18-L47)

## 校验与迁移规则

### 校验顺序
处理器按以下顺序执行验证：

```mermaid
flowchart TD
    Start(["进入 recall_quantities"]) --> Load["加载召回行"]
    Load --> ReadAllocs["读取 recall_lot_allocations"]
    ReadAllocs --> PerLot["逐条目 validate_lot_transition"]
    PerLot --> ParseErr{"迁移校验是否通过？"}
    ParseErr -->|否| ReturnErr["抛出 RecallError"]
    ParseErr -->|是| Balance["check_balance"]
    Balance --> EmptyCheck{"allocations 是否为空？"}
    EmptyCheck -->|是| NoAlloc["RECALL_NO_ALLOCATIONS"]
    EmptyCheck -->|否| NegativeCheck{"affected 是否为负数？"}
    NegativeCheck -->|是| NegErr["RECALL_NEGATIVE_QUANTITY"]
    NegativeCheck -->|否| UnitCheck{"每个 allocation.unit 是否等于 recall.unit？"}
    UnitCheck -->|否| UnitErr["RECALL_UNIT_MISMATCH"]
    UnitCheck -->|是| Totals["计算 category_totals"]
    Totals --> Diff["差额的 difference = affected - allocated"]
    Diff --> ZeroDiff{"difference == 0？"}
    ZeroDiff -->|是| Success["返回 QuantityBalance"]
    ZeroDiff -->|否| ExpEmpty{"explanations 是否为空？"}
    ExpEmpty -->|是| BalanceErr["RECALL_BALANCE_NOT_MET"]
    ExpEmpty -->|否| ValidateExp["逐个校验 reason 与 named_owner 非空白"]
    ValidateExp --> SumCheck{"sum(explanation.difference) == difference？"}
    SumCheck -->|否| ExplErr["RECALL_EXPLANATION_MISMATCH"]
    SumCheck -->|是| Success
```

**图表来源**
- [quality.rs:1496-1528](file://crates/qms-api/src/routes/quality.rs#L1496-L1528)
- [recall.rs:198-347](file://crates/qms-kernel/src/recall.rs#L198-L347)

### 批量分配检查
`category_totals` 负责：
1. 为五类初始化全部为零的 `BTreeMap`，因此响应中的 `categories` 永远包含五个键。
2. 检测重复批次引用，返回 `RECALL_DUPLICATE_LOT`。
3. 检测分配数量为负数，返回 `RECALL_NEGATIVE_QUANTITY`。
4. 累加每个类别的总数。

### 平衡检查
`check_balance` 的逻辑要点：

| 校验阶段 | 失败情况 |
|---|---|
| 判空 | 无分配时返回 `RECALL_NO_ALLOCATIONS` |
| 判负 | `affected < 0` 时返回 `RECALL_NEGATIVE_QUANTITY` |
| 单位匹配 | 任一分配的 `unit != recall.unit` 时返回 `RECALL_UNIT_MISMATCH` |
| 汇总 | 得到 `allocated` 与 `difference = affected - allocated` |
| 直接平衡 | `difference == 0` 时立即返回成功 |
| 说明检查 | 未平衡且 explanations 为空时返回 `RECALL_BALANCE_NOT_MET` |
| 说明内容 | reason 或 named_owner 空白时分别返回对应错误 |
| 说明总和 | `sum(explanation.difference)` 不等于 `difference` 时返回 `RECLAIM_EXPLANATION_MISMATCH` |

注意：文档描述中使用的是 `RECALL_EXPLANATION_MISMATCH`；实际错误码由 `RecallError::code` 给出。

**章节来源**
- [recall.rs:198-286](file://crates/qms-kernel/src/recall.rs#L198-L286)
- [recall.rs:289-347](file://crates/qms-kernel/src/recall.rs#L289-L347)
- [quality.rs:1496-1528](file://crates/qms-api/src/routes/quality.rs#L1496-L1528)

### 允许的状态迁移图

```mermaid
stateDiagram-v2
    [*] --> InventoryHeld
    [*] --> InTransitControlled
    [*] --> Unrecovered
    [*] --> RecoveredPendingDisposal
    [*] --> Disposed

    InventoryHeld --> RecoveredPendingDisposal : "允许"
    InventoryHeld --> Disposed : "允许"
    InventoryHeld --> InventoryHeld : "同态恒允许"

    InTransitControlled --> InventoryHeld : "允许"
    InTransitControlled --> RecoveredPendingDisposal : "允许"
    InTransitControlled --> InTransitControlled : "同态恒允许"

    Unrecovered --> InventoryHeld : "允许"
    Unrecovered --> RecoveredPendingDisposal : "允许"
    Unrecovered --> InTransitControlled : "允许"
    Unrecovered --> Unrecovered : "同态恒允许"

    RecoveredPendingDisposal --> Disposed : "允许"
    RecoveredPendingDisposal --> RecoveredPendingDisposal : "同态恒允许"

    Disposed --> Disposed : "终态不允许迁出"
```

**图表来源**
- [recall.rs:198-218](file://crates/qms-kernel/src/recall.rs#L198-L218)

### 迁移决策表
`from == to` 恒允许；`Disposed` 作为终态不允许迁出任何非自身目标。

| from \ to | InventoryHeld | RecoveredPendingDisposal | Disposed | InTransitControlled | Unrecovered |
|---|---|---|---|---|---|
| `InventoryHeld` | 允许 | 允许 | 允许 | 不允许 | 不允许 |
| `InTransitControlled` | 允许 | 允许 | 不允许 | 允许 | 不允许 |
| `Unrecovered` | 允许 | 允许 | 不允许 | 允许 | 允许 |
| `RecoveredPendingDisposal` | 不允许 | 允许 | 允许 | 不允许 | 不允许 |
| `Disposed` | 不允许 | 不允许 | 允许 | 不允许 | 不允许 |

此外，`validate_lot_transition` 还要求批次引用必须存在，且迁移过程中 `existing.quantity` 与 `proposed.quantity` 必须相等；否则分别返回 `UnknownLot` 与 `LotQuantityMismatch`。

**章节来源**
- [recall.rs:198-218](file://crates/qms-kernel/src/recall.rs#L198-L218)
- [recall.rs:330-347](file://crates/qms-kernel/src/recall.rs#L330-L347)
- [quality.rs:1502-1519](file://crates/qms-api/src/routes/quality.rs#L1502-L1519)

## 数据库写入与响应模型

### SQL 写入策略
成功路径在同一租户事务内完成两步写入：

| 步骤 | 行为 |
|---|---|
| 插入快照 | `INSERT INTO recall_quantity_snapshots(...)`，包含 `id`、`tenant_id`、`recall_id`、`as_of`、`affected_quantity`、`unit`、`difference`、`balanced`、`categories`、`allocations`、`explanations`、`created_by_actor` |
| 落盘分配 | 对每条 allocation 执行 `INSERT INTO recall_lot_allocations(...) ON CONFLICT (tenant_id, recall_id, lot_ref) DO UPDATE SET quantity, unit, category, snapshot_id, updated_at` |
| 标记平衡 | `balanced` 等于 `balance.difference == 0` |

由于分配使用冲突更新而非删除重建，重复提交同一 `lot_ref` 不会因幂等需求而丢失，但上层仍会通过内存中的 `seen` 与 `validate_lot_transition` 防止重复类别、非法迁移与数量变更。

**章节来源**
- [quality.rs:1582-1627](file://crates/qms-api/src/routes/quality.rs#L1582-L1627)

### 响应字段
| 字段 | 类型 | 说明 |
|---|---|---|
| `id` | UUID | 新创建的快照 ID |
| `recall_id` | UUID | 所属召回 ID |
| `as_of` | datetime | 请求中的业务时间 |
| `affected_quantity` | integer | 已通过的 `affected` |
| `unit` | string | 已通过的单位 |
| `difference` | integer | `affected_quantity - allocated` |
| `balanced` | boolean | 是否已平衡 |
| `categories` | object | `BTreeMap<QuantityCategory, i64>` 转 JSON，始终包含五个类别 |
| `allocations` | array | 已解析的 `allocation[]` 投影 |
| `explanations` | array | 原样透传的 `explanation[]` |
| `explanations_count` | integer | `explanations.length` |
| `dry_run` | boolean | 是否为干跑模式 |

**章节来源**
- [quality.rs:1540-1580](file://crates/qms-api/src/routes/quality.rs#L1540-L1580)

## Dry Run 语义
| 行为 | dry_run=false | dry_run=true |
|---|---|---|
| 鉴权与解析 | 执行 | 执行 |
| 读取当前分配 | 执行 | 执行 |
| 批次迁移校验 | 执行 | 执行 |
| 平衡校验 | 执行 | 执行 |
| 构造响应 | 最终写入后构造 | 提前构造并渲染 |
| 事务操作 | commit | rollback |
| 快照写入 | 是 | 否 |
| 分配落盘 | 是 | 否 |
| 审计日志 | `RECALL_QUANTITIES_RECORDED` | 无 |
| Outbox | `qms.recall.quantities_recorded` | 无 |
| HTTP 状态码 | `201 Created` | `200 OK` |
| `dry_run` 字段 | `false` | `true` |

dry_run 的关键价值在于：即使校验失败也能返回结构化错误；即使校验成功也可在不影响数据的前提下查看差异、类别总额与平衡结果。

**章节来源**
- [quality.rs:1581-1659](file://crates/qms-api/src/routes/quality.rs#L1581-L1659)

## 完整调用流程

```mermaid
flowchart TD
    A["解析 as_of、affected_quantity、unit、allocations[]、explanations[]、dry_run"] --> B["Authorize WriteRecord RECALL"]
    B --> C["begin_tenant()"]
    C --> D["SELECT * FROM recalls"]
    D --> E["SELECT * FROM recall_lot_allocations"]
    E --> F["parse category 并构建 LotAllocation"]
    F --> G["validate_lot_transition(current, proposed)"]
    G --> H["check_balance(affected_quantity, unit, allocations, explanations)"]
    H --> I["构造 JSON 响应"]
    I --> J{"is_dry_run ?"}
    J -->|是| K["rollback 并返回 200 + dry_run:true"]
    J -->|否| L["INSERT recall_quantity_snapshots"]
    L --> M["循环 INSERT recall_lot_allocations ON CONFLICT DO UPDATE"]
    M --> N["append_audit RECALL_QUANTITIES_RECORDED"]
    N --> O["insert_outbox qms.recall.quantities_recorded"]
    O --> P["commit 并返回 201 Created"]
```

**图表来源**
- [quality.rs:1444-1659](file://crates/qms-api/src/routes/quality.rs#L1444-L1659)
- [recall.rs:198-347](file://crates/qms-kernel/src/recall.rs#L198-L347)

## 依赖关系分析

```mermaid
graph LR
    Route["routes/quality.rs<br/>recall_quantities"] --> Kernel["kernel/recall.rs"]
    Kernel --> Category["QuantityCategory"]
    Kernel --> BalanceFn["check_balance"]
    Kernel --> TotalFn["category_totals"]
    Kernel --> TransitionFn["validate_lot_transition"]
    Route --> DBWrite["SQL: snapshots / allocations"]
    Route --> Audit["append_audit"]
    Route --> Outbox["insert_outbox"]
```

**图表来源**
- [quality.rs:1444-1659](file://crates/qms-api/src/routes/quality.rs#L1444-L1659)
- [recall.rs:1-347](file://crates/qms-kernel/src/recall.rs#L1-L347)

耦合特点：
- API 层只负责路由、鉴权、序列化、事务编排、SQL 写入及副作用。
- 内核层封装业务不变量，不感知 HTTP。
- 审计链与 Outbox 通过 `db::append_audit` 与 `db::insert_outbox` 接入，属于成功路径的终端副作用。

**章节来源**
- [quality.rs:1444-1659](file://crates/qms-api/src/routes/quality.rs#L1444-L1659)

## 性能考量
| 关注点 | 分析 |
|---|---|
| 全量表扫描 | 处理器会读取当前召回的全部 `recall_lot_allocations`，随批次增长呈线性成本 |
| 迁移校验 | 对每条 proposed allocation 做一次线性查找，整体近似二次，但 `lot_ref` 通常稀疏 |
| 类别汇总 | 单次遍历 allocations，O(n) |
| 冲突更新 | 数据库利用 `(tenant_id, recall_id, lot_ref)` 索引做 upsert，避免额外删除语句 |
| 批量代价 | 每次请求可能写入一条快照 + 多条分配更新；应把分配合并为最小必要变更 |
| 建议优化方向 | 考虑按 `lot_ref` 建立快速映射、减少重复查询、必要时对 allocations 数组大小做上限保护 |

[本节为通用性能讨论，未直接分析特定源码行号段。]

## 故障排查指南

### 常见错误速查

| HTTP 语义 | 错误码 | 典型原因 | 排查方向 |
|---|---|---|---|
| 422 | `RECALL_NO_ALLOCATIONS` | `allocations` 为空或解析失败 | 至少提交一个分配 |
| 422 | `RECALL_DUPLICATE_LOT` | 同批次出现在多个类别 | 去重并确保类别互斥 |
| 422 | `RECALL_UNIT_MISMATCH` | allocation.unit 与请求 unit 不一致 | 统一单位 |
| 422 | `RECALL_NEGATIVE_QUANTITY` | `affected_quantity < 0` 或分配数量为负 | 检查非负性 |
| 422 | `RECALL_BALANCE_NOT_MET` | 余额非零但未提供 explanations | 补充说明或使用完整分配 |
| 422 | `RECALL_EXPLANATION_MISMATCH` | explanation 总和 ≠ difference | 修正 `explanations[].difference` |
| 422 | `RECALL_EXPLANATION_REASON_REQUIRED` | reason 为空或仅含空白 | 填写原因 |
| 422 | `RECALL_EXPLANATION_OWNER_REQUIRED` | named_owner 为空或仅含空白 | 填写责任方 |
| 422 | `RECALL_LOT_QUANTITY_MISMATCH` | 迁移时数量从 existing 变为不同值 | 保持数量不变 |
| 422 | `RECALL_ILLEGAL_CATEGORY_TRANSITION` | 迁移图不允许该移动 | 对照迁移决策表 |
| 422 | `RECALL_UNKNOWN_LOT` | lot_ref 不在当前召回中 | 核对召回分配集合 |
| 404 | `RECALL_NOT_FOUND` | 召回不存在 | 确认 `id` 与 `tenant_id` |
| 422 | `*` | `category` 字符串无法识别 | 使用 `INVENTORY_HELD`、`RECOVERED_PENDING_DISPOSAL`、`DISPOSED`、`IN_TRANSIT_CONTROLLED`、`UNRECOVERED` |

### 与审计链及 Outbox 的关系
- 正常提交成功后，审计链追加 `RECALL_QUANTITIES_RECORDED`，包含 `recall_id`、`as_of`、`affected_quantity`、`unit`、`difference`、`balanced`、`categories`、`explanations_count`。
- 成功提交后，Outbox 投递消息 `qms.recall.quantities_recorded`，主题载体包含 `recall_id`、`snapshot_id`、`difference`、`balanced`。
- Dry run 路径不产生审计日志也不投递 Outbox。

这些契约由 `append_audit` 与 `insert_outbox` 在同一个租户事务内发起，最终由 `tx.commit()` 保证原子性。

**章节来源**
- [quality.rs:1560-1576](file://crates/qms-api/src/routes/quality.rs#L1560-L1576)
- [quality.rs:1628-1659](file://crates/qms-api/src/routes/quality.rs#L1628-L1659)

## curl 示例

### 1. 全额平衡
请求 `allocations[]` 之和等于 `affected_quantity`，且不传 `explanations`。成功时返回 `difference=0` 与 `balanced=true`，HTTP 状态码 `201`。

### 2. 差额用 explanation 补齐
设 `affected_quantity` 大于分配总和，则 `explanations[]` 的 `difference` 之和必须严格等于 `difference`，且 `reason`、`named_owner` 不可为空。

### 3. 非法迁移被拒
从 `IN_TRANSIT_CONTROLLED` 迁移到 `UNRECOVERED`、从 `DISPOSED` 迁出、或在迁移时改变 `quantity`，都应返回对应 `RECALL_*` 错误。

### 4. Dry Run 预览
加入 `"dry_run": true` 后可提前获得 `difference`、`categories`、`balanced` 与 `dry_run:true`，数据库无任何写入，也不会产生审计或 Outbox 消息。

**本节仅展示调用形态，不涉及内部代码片段。**

## 结论
该 API 以“先迁移校验、再总量平衡”的顺序保障召回数量的合法性与一致性：类别迁移遵循有限状态机，分配类别保持互斥，总数差必须由显式说明补齐。成功路径将快照持久化，并通过审计链与 Outbox 向外发出可观测事件；dry run 模式则为前置校验与预期效果提供零风险预览。

[本节为总结性内容，未直接分析特定文件。]