# 交付包与批次 Genealogy 追溯 API

<cite>
**本文引用的文件**   
- [delivery.rs（路由）](file://crates/qms-api/src/routes/delivery.rs)
- [delivery.rs（内核）](file://crates/qms-kernel/src/delivery.rs)
- [genealogy.rs（路由）](file://crates/qms-api/src/routes/genealogy.rs)
- [genealogy.rs（内核）](file://crates/qms-kernel/src/genealogy.rs)
- [20261205000010_genealogy.sql](file://migrations/20261205000010_genealogy.sql)
</cite>

## 目录

1. [概述](#概述)
2. [交付包数据模型](#交付包数据模型)
3. [交付包评估机制](#交付包评估机制)
4. [交付包 API 端点](#交付包-api-端点)
5. [批次 Genealogy 数据模型](#批次-genealogy-数据模型)
6. [Genealogy 追溯算法](#genealogy-追溯算法)
7. [Genealogy API 端点](#genealogy-api-端点)
8. [数据存储与索引](#数据存储与索引)
9. [错误处理与审计](#错误处理与审计)
10. [性能与实现建议](#性能与实现建议)
11. [故障排查](#故障排查)
12. [结论](#结论)

## 概述

本文件描述两个相互独立、但共享相同质量理念的子系统：

- **交付包（Delivery Package）**：按租户实际持有的数据，组装六个正式交付物，并由内核的 `assess()` 决定哪些交付物真正可以移交。它关注的是“可审计的证据是否完整”。
- **批次 Genealogy（Batch Genealogy）**：以 `(site_id, source_system, lot_key)` 三元组作为批次的唯一身份，记录批次之间的消费、拆分和混合关系，并支持反向与正向追溯。它关注的是“这批物料从哪来、到哪去”。

两者共同遵循一个约束：**追溯结果从不等于安全声明**。`trace_json` 始终返回 `all_safe_claim_permitted = false`，即使 `complete = true`。这是故意设计的安全语义，而不是技术限制。

[无源文件引用需求，因为本节为整体概念说明]

## 交付包数据模型

### 核心枚举与主结构

| 类型 | 位置 | 含义 |
|---|---|---|
| `Deliverable` | [delivery.rs（内核）:32-60](file://crates/qms-kernel/src/delivery.rs#L32-L60) | 六种交付物的稳定标识，内部值为 `SOURCE_MAPPING`、`TEST_EVIDENCE`、`RECONCILIATION_REPORT`、`RUN_SOP`、`ALERT_OWNERS`、`DATA_EXIT` |
| `DeliveryFacts` | [delivery.rs（内核）:132-145](file://crates/qms-kernel/src/delivery.rs#L132-L145) | 所有由平台持有的事实集合，是 `assess()` 的唯一输入 |
| `DeliveryAssessment` | [delivery.rs（内核）:258-264](file://crates/qms-kernel/src/delivery.rs#L258-L264) | `deliverables`、`blockers`、`complete` |
| `DeliverableStatus` | [delivery.rs（内核）:246-249](file://crates/qms-kernel/src/delivery.rs#L246-L249) | 单个交付物是否“存在”，即该交付物是否未产生任何阻断器 |

`known_sources` 并非来源于映射表，而是直接读取租户持有的来源数据：

```mermaid
flowchart TD
    Start(["GET /api/v1/delivery/package"]) --> QueryRecords["查询 source_records"]
    QueryRecords --> QuerySyncRuns["查询 source_sync_runs"]
    QuerySyncRuns --> DistinctUnion["对 tenant_id 去重并 UNION"]
    DistinctUnion --> Sources["得到 known_sources"]
    Sources --> LoadMapping["加载责任人与合约"]
    LoadMapping --> Evidence["加载 acceptance_rounds"]
    Evidence --> Defects["加载未关闭缺陷"]
    Defects --> Reconcile["加载 reconciliation_report"]
    Reconcile --> Health["计算 unhealthy_sources 与 alert_owners"]
    Health --> Sop["读取 GO_LIVE_SIGNOFF 运行 SOP"]
    Sop --> Exports["汇总 data_exit"]
    Exports --> Assess["调用 assess()"]
    Assess --> Response["生成响应与 DELIVERY_PACKAGE_ISSUED 审计行"]
```

**图示来源**   
- [delivery.rs（路由）:46-61](file://crates/qms-api/src/routes/delivery.rs#L46-L61)
- [delivery.rs（路由）:253-343](file://crates/qms-api/src/routes/delivery.rs#L253-L343)

### 逐字段定义

#### SourceMappingEntry

| 字段 | 类型 | 数据来源 | 说明 |
|---|---|---|---|
| `source_system` | `String` | 责任人配置 | 承担数据责任的系统标识 |
| `dataset` | `String` | 责任人配置 | 数据集中名称 |
| `master_system` | `String` | 责任人配置 | 主数据所属系统 |
| `business_owner` | `String` | 责任人配置 | 业务负责人；为空时产生 `SourceMappingIncomplete` |
| `interface_owner` | `String` | 责任人配置 | 接口负责人；为空时产生 `SourceMappingIncomplete` |
| `access_scope` | `String` | 责任人配置 | 访问范围 |
| `quality_purpose` | `String` | 责任人配置 | 质量用途 |
| `retention_requirement` | `String` | 责任人配置 | 保留要求 |
| `risk_level` | `String` | 责任人配置 | 风险等级，来自责任人结构的字符串表示 |
| `mapped_fields` | `Vec<String>` | 数据契约 | 平台已映射的字段路径 |
| `required_fields` | `Vec<String>` | 数据契约 | 必须出现的字段路径列表 |
| `denominator` | `Option<String>` | 数据契约 | 基数，缺失时仍允许映射存在 |
| `minimum_completeness_bps` | `Option<i64>` | 数据契约 | 最小完整性阈值 |
| `max_age_seconds` | `Option<i64>` | 数据契约 | 最大允许延迟 |
| `history_from` | `Option<DateTime<Utc>>` | 数据契约 | 历史起始时间 |
| `history_to` | `Option<DateTime<Utc>>` | 数据契约 | 历史结束时间 |

`mappings` 会遍历 `known_sources`；若某来源没有责任人配置，则跳过该行。因此，**缺少映射不仅表现为缺失值检查，也可能表现为整行缺失**。

#### TestEvidenceEntry

| 字段 | 类型 | 说明 |
|---|---|---|
| `gate` | `String` | 验收门禁标识 |
| `round_no` | `i64` | 轮次序号 |
| `version_text` | `String` | 版本文本 |
| `environment` | `String` | 环境 |
| `sample_ref` | `String` | 样本引用 |
| `owner_name` | `String` | 所有者姓名 |
| `passed` | `bool` | 本轮是否通过 |
| `evidence_count` | `i64` | 当 `evidence` 列的 JSONB 类型为数组时取长度，否则为 0 |

测试证据从 `acceptance_rounds` 取出，并按 `gate ASC`、`round_no ASC` 排序。注意 `evidence_count` 是通过 SQL 条件计算的运行时字段，不是简单列拷贝。

#### OpenDefect

| 字段 | 类型 | 说明 |
|---|---|---|
| `gate` | `String` | 关联门禁 |
| `defect_ref` | `String` | 缺陷引用 |
| `severity` | `String` | 严重性；仅 `HIGH` 会产生阻断 |
| `owner_name` | `String` | 所有者姓名 |
| `waived` | `bool` | 是否被豁免 |

代码注释明确指出：高风险缺陷不能通过商业豁免消除，因此无论 `waived` 是否为真，`severity == "HIGH"` 都会报告阻断。

#### ReconciliationEntry

| 字段 | 类型 | 说明 |
|---|---|---|
| `id` | `String` | 同步运行记录 ID |
| `source_system` | `String` | 声明来源系统 |
| `sync_run_id` | `String` | 上游声明中的同步运行标识 |
| `run_kind` | `String` | 运行种类 |
| `declared_record_count` | `i64` | 声明记录数 |
| `ingested_record_count` | `i64` | 入库记录数 |
| `difference` | `i64` | 记录维度差异 |
| `declared_quantity` | `i64` | 声明数量 |
| `ingested_quantity` | `i64` | 入库数量 |
| `quantity_difference` | `i64` | 数量维度差异 |
| `status` | `String` | 同步状态 |
| `reconciled` | `bool` | 基于 `is_reconciled()` 的判定结果 |
| `explanations` | `Vec<ExplanationEntry>` | 每个差异维度的命名解释 |

#### ExplanationEntry

| 字段 | 类型 | 说明 |
|---|---|---|
| `dimension` | `String` | 差异所在维度 |
| `difference` | `i64` | 该维度的差值 |
| `reason` | `String` | 原因文本 |
| `named_owner` | `String` | 明确指定的负责人 |

#### AlertOwnerEntry

| 字段 | 类型 | 说明 |
|---|---|---|
| `source_system` | `String` | 告警应送达的来源系统 |
| `risk_level` | `String` | 责任人风险级别 |
| `business_owner` | `String` | 业务负责人 |
| `interface_owner` | `String` | 接口负责人 |
| `reasons` | `Vec<String>` | 进入该告警的原因字符串列表 |

健康检查阶段会把来源标记为“不健康”，再通过责任人的升级策略生成 `alert_owners`。

#### RunSop

| 字段 | 类型 | 说明 |
|---|---|---|
| `approved` | `bool` | 是否在 `GO_LIVE_SIGNOFF` 中批准 |
| `statement` | `Option<String>` | 运行 SOP 声明 |
| `approved_at` | `Option<DateTime<Utc>>` | 批准时间 |

#### DataExit

| 字段 | 类型 | 说明 |
|---|---|---|
| `object_types` | `Vec<String>` | 可导出的对象类型；空集合会导致 `DataExitIncomplete` |
| `human_only` | `bool` | 是否仅限人工使用 |
| `audited` | `bool` | 导出是否带审计 |

**章节来源**   
- [delivery.rs（内核）:62-145](file://crates/qms-kernel/src/delivery.rs#L62-L145)
- [delivery.rs（路由）:63-197](file://crates/qms-api/src/routes/delivery.rs#L63-L197)

## 交付包评估机制

`assess(facts)` 是唯一的判断入口。它的输入是 `DeliveryFacts`，输出是 `DeliveryAssessment`。

### 阻断逻辑总览

```mermaid
flowchart TD
    Entry(["assess(facts)"]) --> Normalize["规范化 known_sources"]
    Normalize --> MapLoop{"遍历每个已知来源"}
    MapLoop --> NoMap["无映射：SourceMappingMissing"]
    MapLoop --> HasMap["有映射：检查 business_owner / interface_owner / mapped_fields"]
    HasMap --> Incomplete["缺必填项：SourceMappingIncomplete"]
    NoMap --> CheckRecon
    Incomplete --> CheckRecon["是否有该来源的重算运行？"]
    CheckRecon --> ReconMissing["无：ReconciliationMissing"]
    CheckRecon --> LoopRuns{"遍历每条 reconciliation 运行"}
    LoopRuns --> NotReconciled["reconciled=false：ReconciliationUnexplained"]
    NotReconciled --> Gates["遍历全部 GateId"]
    Gates --> GateMissing["Gate 无证据：TestEvidenceMissing"]
    GateMissing --> HighRisk["遍历 open_defects，severity=HIGH：HighRiskDefectOpen"]
    HighRisk --> SopCheck["RunSop 未批准：RunSopNotApproved"]
    SopCheck --> Unhealthy{"遍历 unhealthy_sources"}
    Unhealthy --> OwnerMissing["无人负责：AlertOwnerMissing"]
    OwnerMissing --> DataExitCheck["检查 object_types / human_only / audited"]
    DataExitCheck --> DataExitIncomplete["缺失任意一项：DataExitIncomplete"]
    DataExitIncomplete --> Status["生成 deliverables + complete"]
```

**图示来源**   
- [delivery.rs（内核）:266-424](file://crates/qms-kernel/src/delivery.rs#L266-L424)

### DeliveryBlocker 变体

| 变体 | code | payload | 归属交付物 |
|---|---|---|---|
| `SourceMappingMissing` | `DELIVERY_SOURCE_MAPPING_MISSING` | `source_system` | `SOURCE_MAPPING` |
| `SourceMappingIncomplete` | `DELIVERY_SOURCE_MAPPING_INCOMPLETE` | `source_system`、`missing` | `SOURCE_MAPPING` |
| `TestEvidenceMissing` | `DELIVERY_TEST_EVIDENCE_MISSING` | `gate` | `TEST_EVIDENCE` |
| `HighRiskDefectOpen` | `DELIVERY_HIGH_RISK_DEFECT_OPEN` | `gate`、`defect_ref` | `TEST_EVIDENCE` |
| `ReconciliationMissing` | `DELIVERY_RECONCILIATION_MISSING` | `source_system` | `RECONCILIATION_REPORT` |
| `ReconciliationUnexplained` | `DELIVERY_RECONCILIATION_UNEXPLAINED` | `source_system`、`sync_run_id`、`status` | `RECONCILIATION_REPORT` |
| `RunSopNotApproved` | `DELIVERY_RUN_SOP_NOT_APPROVED` | 无业务字段 | `RUN_SOP` |
| `AlertOwnerMissing` | `DELIVERY_ALERT_OWNER_MISSING` | `source_system` | `ALERT_OWNERS` |
| `DataExitIncomplete` | `DELIVERY_DATA_EXIT_INCOMPLETE` | `missing` | `DATA_EXIT` |

### blocked deliverables 列表如何生成

`deliverables` 先取 `Deliverable::all()` 的全部六项，再逐项检查是否存在对应的阻断器：

1. `deliverable()` 把每个 `DeliveryBlocker` 映射回它所代表的交付物。
2. 对每个 `Deliverable`，只要 `blockers` 中存在相同的 `deliverable()` 值，就把 `present` 设为 `false`。
3. 只有没有任何对应阻断器的交付物才认为“可用提交”。

因此 `complete` 只是 `blockers.is_empty()`，而 `deliverables` 提供的是每类交付物级别的细粒度可用性。

### message 与 deliverable 的关系

`code()` 生成稳定的大写编码，`deliverable()` 将阻断归入六大交付物之一，`message()` 给出面向使用者的自然语言解释。API 层的 `blocker_json()` 会把这三者合并进响应块，同时附带 `deliverable` 字段，便于客户端分类展示。

**章节来源**   
- [delivery.rs（内核）:200-264](file://crates/qms-kernel/src/delivery.rs#L200-L264)
- [delivery.rs（内核）:266-424](file://crates/qms-kernel/src/delivery.rs#L266-L424)
- [delivery.rs（路由）:217-251](file://crates/qms-api/src/routes/delivery.rs#L217-L251)

## 交付包 API 端点

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 路径 | `/api/v1/delivery/package` |
| 权限 | `Action::Read`，资源名 `DELIVERY_PACKAGE` |
| 返回码 | `200 OK` |
| 主要响应字段 | `issued_at`、`complete`、`deliverables`、`blockers`、`source_mapping`、`test_evidence`、`open_defects`、`reconciliation_report`、`run_sop`、`alert_owners`、`data_exit` |

请求流程如下：

```mermaid
sequenceDiagram
    participant Client as "调用方"
    participant Route as "delivery_package()"
    participant DB as "租户事务"
    participant Kernel as "assess()"
    participant Audit as "append_audit()"

    Client->>Route: GET /api/v1/delivery/package
    Route->>Route: authorize(READ, DELIVERY_PACKAGE)
    Route->>DB: known_sources
    Route->>DB: mappings
    Route->>DB: test_evidence
    Route->>DB: open_defects
    Route->>DB: reconciliation
    Route->>DB: alert_owners
    Route->>DB: run_sop
    Route->>DB: data_exit
    Route->>Kernel: assess(DeliveryFacts)
    Kernel-->>Route: DeliveryAssessment
    Route->>Audit: DELIVERY_PACKAGE_ISSUED
    Route-->>Client: JSON 包
```

**图示来源**   
- [delivery.rs（路由）:253-343](file://crates/qms-api/src/routes/delivery.rs#L253-L343)

响应中的 `blockers` 每项都包含：

- `code`：稳定的大写错误码。
- `message`：人类可读说明。
- `deliverable`：所属分类交付物。
- 各变体的附加字段，如 `source_system`、`gate`、`missing`、`sync_run_id`、`status` 等。

**章节来源**   
- [delivery.rs（路由）:253-343](file://crates/qms-api/src/routes/delivery.rs#L253-L343)

## 批次 Genealogy 数据模型

### Lot 的身份语义

Lot 身份三元组是：

| 字段 | 角色 | 是否参与身份 |
|---|---|---|
| `site_id` | 工厂或站点 | 是 |
| `source_system` | 拥有该批次的系统 | 是 |
| `lot_key` | 该系统自己的批次主键 | 是 |
| `lot_ref` | 生产现场打印的批次标签 | 否，仅是标签 |

这种设计的目的是防止同一批次号在同一平台的不同物理批次之间被静默合并。

### 批次种类与边种类

| 枚举 | 取值 | 含义 |
|---|---|---|
| `LotKind` | `RAW`、`INTERMEDIATE`、`FINISHED` | 批次类别 |
| `EdgeKind` | `CONSUMPTION`、`SPLIT`、`MIX` | 一条边表示被消耗、拆分或混合 |

### NodeKey 与 NodeRef

- `NodeKey`：仅含 `site_id`、`source_system`、`lot_key`。
- `NodeRef`：在 `NodeKey` 基础上携带可选的 `lot_ref`。

`NodeRef::label()` 用于失败消息中的节点提示：

- 若登记了 `lot_ref`，文案形如“lot {ref} (key {lot_key}) at {site} in {source_system}”。
- 若没有登记批次号，则显示“unregistered lot key {lot_key} at {site} in {source_system}”。

这意味着**未注册节点会在提示语中显式暴露“unregistered”**，而不是假装是一个已有编号的正常批次。

### Lot 的结构

| 字段 | 类型 | 语义 |
|---|---|---|
| `key` | `NodeKey` | 批次联合主键 |
| `lot_ref` | `String` | 标签，不参与唯一性 |
| `kind` | `LotKind` | `RAW` / `INTERMEDIATE` / `FINISHED` |
| `material_ref` | `String` | 物料标识 |
| `material_version` | `String` | 物料版本 |
| `supplier_lot_ref` | `Option<String>` | 采购来源批次号 |
| `expiry_at` | `Option<DateTime<Utc>>` | 过期时间 |

#### is_declared_source()

```mermaid
flowchart TD
    Self(["is_declared_source(self)"]) --> CheckRaw{"kind 是否为 RAW？"}
    CheckRaw -->|否| Unknown["返回 false：未知上游"]
    CheckRaw -->|是| CheckSupplier{"supplier_lot_ref 是否存在？"}
    CheckSupplier -->|否| Unknown
    CheckSupplier -->|是| Declared["返回 true：视为已知上游"]
```

**图示来源**   
- [genealogy.rs（内核）:114-128](file://crates/qms-kernel/src/genealogy.rs#L114-L128)

只有 `LOT_KIND == RAW` 且存在 `supplier_lot_ref` 时，回溯才会把该节点视为“已知来源”。其余情况属于追溯链条的自然断点。

#### material_version 策略

| 情形 | 触发阻断 | 阻断器 |
|---|---|---|
| `material_ref` 与 `material_version` 都为空串 | 是 | `MaterialVersionMissing` |
| 同 `material_ref` 两侧 `material_version` 不同 | 是 | `MaterialVersionMismatch{other, material_ref, material_version, other_material_version}` |
| `material_ref` 非空，`material_version` 为空串 | 是 | `MaterialVersionMissing` |

代码采用 `.trim().is_empty()` 检查，说明**空白字符也不能替代真实版本号**。

### GenealogyBlocker 完整清单

| 变体 | code | 额外字段 | 含义 |
|---|---|---|---|
| `RootUnknown` | `GENEALOGY_ROOT_UNKNOWN` | `node` | 查询根节点未在 genealogy_lots 中登记 |
| `LotUnknown` | `GENEALOGY_LOT_UNKNOWN` | `node` | 边中引用但未登记 |
| `SourceMissing` | `GENEALOGY_SOURCE_MISSING` | `node` | 回溯到无已知上游的非 `RAW+supplier_lot_ref` 节点 |
| `ExpiredInput` | `GENEALOGY_EXPIRED_INPUT` | `node`、`expiry_at`、`consumed_at` | 输入在消费后过期 |
| `UnitUnknown` | `GENEALOGY_UNIT_UNKNOWN` | `node`、`unit` | 边的单位不在质量或体积表中 |
| `UnitIncompatible` | `GENEALOGY_UNIT_INCOMPATIBLE` | `node`、`unit`、`other_unit` | 同一节点的输入输出无法用基础单位统一 |
| `MaterialVersionMissing` | `GENEALOGY_MATERIAL_VERSION_MISSING` | `node` | 批次未同时声明物料与版本 |
| `MaterialVersionMismatch` | `GENEALOGY_MATERIAL_VERSION_MISMATCH` | `node`、`other`、`material_ref`、`material_version`、`other_material_version` | 同一物料的两种版本被合并 |
| `QuantityNotConserved` | `GENEALOGY_QUANTITY_NOT_CONSERVED` | `node`、`base_unit`、`charged_in`、`charged_out` | 出库大于入库 |
| `DownstreamUnknown` | `GENEALOGY_DOWNSTREAM_UNKNOWN` | `node` | 非 `FINISHED` 批次没有下游边 |

**章节来源**   
- [genealogy.rs（内核）:80-198](file://crates/qms-kernel/src/genealogy.rs#L80-L198)
- [genealogy.rs（内核）:200-297](file://crates/qms-kernel/src/genealogy.rs#L200-L297)

## Genealogy 追溯算法

### 基本流程

```mermaid
flowchart TD
    Entry(["trace_back / trace_forward(lots, edges, root)"]) --> FindRoot["查找 root 是否登记"]
    FindRoot --> Missing["未登记：返回 RootUnknown"]
    FindRoot --> Found["登记：开始 walk()"]
    Found --> Init["初始化 nodes / edges / blockers / inputs / outputs / seen"]
    Init --> Queue["root 进入队列"]
    Queue --> Pop["弹出当前 key"]
    Pop --> RecordNode["记录 NodeRef"]
    RecordNode --> InspectLot{"Lot 存在且声明 material_ref 与 material_version？"}
    InspectLot -->|否| BlockMissing["MaterialVersionMissing"]
    InspectLot -->|是| Neighbors["收集 incoming / outgoing 边"]
    BlockMissing --> Neighbors
    Neighbors --> Direction{"forward ?"}
    Direction -->|是| DownCheck["无下游边：DownstreamUnknown"]
    Direction -->|否| UpCheck["无上游边：SourceMissing"]
    DownCheck --> EdgeCheck["check_edge()"]
    UpCheck --> EdgeCheck
    EdgeCheck --> Flow["normalized_flow() 与 check_conservation()"]
    Flow --> Extend["扩展 queue"]
    Extend --> More{"队列为空？"}
    More -->|否| Pop
    More -->|是| Dedupe["去重 blockers"]
    Dedupe --> Ambiguous["ambiguous_refs()"]
    Ambiguous --> Result["生成 TraceResult"]
```

**图示来源**   
- [genealogy.rs（内核）:535-648](file://crates/qms-kernel/src/genealogy.rs#L535-L648)

### TraceResult

| 字段 | 类型 | 说明 |
|---|---|---|
| `root` | `NodeKey` | 追溯起点 |
| `nodes` | `Vec<NodeKey>` | 可达节点 |
| `edges` | `Vec<Edge>` | 已遍历边 |
| `inputs` | `Vec<NormalizedFlow>` | 输入方向流 |
| `outputs` | `Vec<NormalizedFlow>` | 输出方向流 |
| `blockers` | `Vec<GenealogyBlocker>` | 追溯中断因素 |
| `ambiguous_lot_refs` | `Vec<String>` | 同一标签对应多个物理批次 |
| `complete` | `bool` | 是否无任何阻断器 |

### convert_units 与单位换算

单位分为两组：

| 维度 | 单位 | 基值 |
|---|---|---|
| 质量 | `mg`、`g`、`kg`、`t` | `g` |
| 体积 | `mL`、`L`、`m3` | `mL` |

转换规则是：

1. 解析原始单位和目标单位各自的换算因子及基础单位。
2. 若基础单位不同，返回 `None`。
3. 否则按 `value × from_factor / to_factor` 转换。
4. 跨维度转换不被允许，调用方必须在失败时“保守拒绝”。

写入口会在落库前执行 `convert_units(1.0, &unit, &unit)`；若单位不可识别，就拒绝写入，而不是把未知单位存入并让后续比较静默降级。

### 守恒校验

`check_conservation()` 只在输入流与输出流都可正常归一化时才执行：

1. 若输入基础单位与输出基础单位不同，产生 `UnitIncompatible`。
2. 否则以 `1e-9 × max(|input|, 1)` 作为容差。
3. 当 `out > in` 超出容差时产生 `QuantityNotConserved`。
4. 只要任一侧不可归一化，就不报告数量守恒问题，而由其他检查单独处理。

### all_safe_claim_permitted 为何永远为 false

`trace_json` 中硬编码：

```text
"all_safe_claim_permitted": false
```

理由是：

- 追溯只能证明覆盖范围。
- 覆盖完整不等于物料安全。
- 即便 `complete = true`，也必须拒绝“一切安全”的安全声明。
- `coverage` 字段反映 `complete`，但它是纯粹的覆盖度描述。

这是一个有意为之的**安全性默认值**，不是实现疏漏。

### ambiguous_lot_refs

当同一个 `lot_ref` 映射到多个 `NodeKey`，且其中至少一个处于当前追溯结果内时，该批次标签会被放入 `ambiguous_lot_refs`。这使得“只按批次号建报告”的请求不会静默合并不同物理批次。

**章节来源**   
- [genealogy.rs（内核）:298-648](file://crates/qms-kernel/src/genealogy.rs#L298-L648)
- [genealogy.rs（路由）:65-200](file://crates/qms-api/src/routes/genealogy.rs#L65-L200)

## Genealogy API 端点

### POST /api/v1/genealogy/lots

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/genealogy/lots` |
| 权限 | `Action::RecordSourceFact`，资源 `GENEALOGY_LOT` |
| 成功响应码 | `201 CREATED` |
| Dry-run 成功响应码 | `200 OK` |
| 必填字段 | `site_id`、`source_system`、`lot_key`、`lot_ref`、`lot_kind`、`material_ref`、`material_version` |
| 可选字段 | `supplier_lot_ref`、`expiry_at` |
| 查询参数 | `dry_run` |

批量导入场景下的语义要点：

- `lot_exists()` 对 `tenant_id + site_id + source_system + lot_key` 做冲突检查。
- 重复注册返回 `GENEALOGY_LOT_EXISTS`。
- 所有写操作都会生成 `GENEALOGY_LOT_REGISTERED` 审计事件。
- 日志中会写入完整请求视图，包括 `dry_run` 标志。
- 建议在外部驱动侧以较小 batch size 分批提交，并避免并发重复重试导致大量 `GENEALOGY_LOT_EXISTS` 竞争。

### POST /api/v1/genealogy/edges

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| 路径 | `/api/v1/genealogy/edges` |
| 权限 | `Action::RecordSourceFact`，资源 `GENEALOGY_EDGE` |
| 成功响应码 | `201 CREATED` |
| Dry-run 成功响应码 | `200 OK` |
| 必填字段 | `from_site_id`、`from_source_system`、`from_lot_key`、`to_site_id`、`to_source_system`、`to_lot_key`、`edge_kind`、`quantity`、`unit`、`occurred_at`、`source_system` |
| 约束 | `quantity` 必须是正有限数；单位必须可识别 |

入库校验顺序是：

1. 解析并校验边界类型。
2. 验证 `edge_kind`。
3. 验证 `quantity` 为正有限数。
4. 用 `convert_units` 验证 `unit` 为已知质量或体积单位。
5. 解析带时区的 `occurred_at`。
6. 检查 `from` 与 `to` 都已登记，否则返回 `GENEALOGY_LOT_NOT_REGISTERED`。
7. 写入 `genealogy_edges`。
8. 追加 `GENEALOGY_EDGE_RECORDED` 审计事件。

注意：**守恒校验发生在溯源层面，而不是单条边的插入校验**。写入口保证数据合法，但 `QuantityNotConserved` 由追溯过程综合输入与输出流得出。

### GET /genealogy/trace-back 与 GET /genealogy/trace-forward

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| 根定位方式 | 查询三元组 `site_id`、`source_system`、`lot_key` |
| 方向选择 | `trace-back` 表示 BACKWARD，`trace-forward` 表示 FORWARD |
| 权限 | `Action::Read`，资源 `GENEALOGY_LOT` |
| 找不到根节点时 | `404`，错误码 `GENEALOGY_LOT_NOT_FOUND`，详情含三元组 |

响应结构为统一的 `trace_json` 形状，包含 `direction`、`root`、`complete`、`coverage`、`all_safe_claim_permitted`、`nodes`、`edges`、`inputs`、`outputs`、`blockers`、`ambiguous_lot_refs`。

```mermaid
sequenceDiagram
    participant Client as "调用方"
    participant Route as "trace()"
    participant Auth as "authorize(GENEALOGY_LOT)"
    participant DB as "genealogy_lots / genealogy_edges"
    participant Kernel as "trace_back / trace_forward"

    Client->>Route: GET /genealogy/trace-back?site_id=&source_system=&lot_key=
    Route->>Auth: READ GENEALOGY_LOT
    Route->>DB: lot_exists(root)
    alt 根未登记
        Route-->>Client: 404 GENEALOGY_LOT_NOT_FOUND
    else 根已登记
        Route->>DB: load_lots()
        Route->>DB: load_edges()
        Route->>Kernel: 追溯
        Kernel-->>Route: TraceResult
        Route-->>Client: 200 TraceResult
    end
```

**图示来源**   
- [genealogy.rs（路由）:292-390](file://crates/qms-api/src/routes/genealogy.rs#L292-L390)
- [genealogy.rs（内核）:535-648](file://crates/qms-kernel/src/genealogy.rs#L535-L648)

### 响应字段对照

#### TraceResult 顶层

| 字段 | 类型 | 说明 |
|---|---|---|
| `direction` | `String` | `BACKWARD` 或 `FORWARD` |
| `root` | 对象 | `site_id`、`source_system`、`lot_key`、`lot_ref` |
| `complete` | `bool` | 是否没有任何 blocker |
| `coverage` | `String` | `complete` 时为 `COMPLETE`，否则 `INCOMPLETE` |
| `all_safe_claim_permitted` | `bool` | 始终为 `false` |
| `nodes` | 数组 | 每个节点含 `site_id`、`source_system`、`lot_key`、`lot_ref` |
| `edges` | 数组 | 每条边含 `from`、`to`、`edge_kind`、`quantity`、`unit`、`occurred_at` |
| `inputs` | 数组 | `node`、`base_unit`、`quantity`、`edge_count` |
| `outputs` | 数组 | `node`、`base_unit`、`quantity`、`edge_count` |
| `blockers` | 数组 | 每个 blocker 含 `code`、`message` 及自身字段 |
| `ambiguous_lot_refs` | `Array<String>` | 当前轨迹范围内重复的批次标签 |

#### NormalizedFlow

| 字段 | 类型 | 说明 |
|---|---|---|
| `node` | `NodeRef` | 流入或流出该节点的方向 |
| `base_unit` | `String` | 归一化后的基础单位 |
| `quantity` | `f64` | 换算后的累计数量 |
| `edge_count` | `usize` | 该方向的边数 |

**章节来源**   
- [genealogy.rs（路由）:65-200](file://crates/qms-api/src/routes/genealogy.rs#L65-L200)
- [genealogy.rs（路由）:292-676](file://crates/qms-api/src/routes/genealogy.rs#L292-L676)

## 数据存储与索引

### genealogy_lots

| 列 | 类型 | 约束 |
|---|---|---|
| `id` | `uuid` | 主键 |
| `tenant_id` | `uuid` | 外键至 `tenants` |
| `site_id` | `text` | 非空 |
| `lot_ref` | `text` | 非空 |
| `lot_kind` | `text` | 限定 `RAW`、`INTERMEDIATE`、`FINISHED` |
| `supplier_lot_ref` | `text` | 可为空 |
| `expiry_at` | `timestamptz` | 可为空 |
| `source_system` | `text` | 非空 |
| `recorded_by_actor_id` | `uuid` | 非空 |
| `created_at` | `timestamptz` | 默认 `now()` |

迁移只定义了 `(tenant_id, site_id, lot_ref)` 上的唯一索引。路由层则额外在 `(tenant_id, site_id, source_system, lot_key)` 上完成业务唯一性检查。

| 索引 | 作用 |
|---|---|
| `genealogy_lots_identity_idx` | `(tenant_id, site_id, lot_ref)` 唯一索引 |
| 路由层 `lot_exists()` | 根据 `tenant_id + site_id + source_system + lot_key` 精确查找 |
| `load_edges()` 使用的 `(from_site_id, from_lot_ref)`、`(to_site_id, to_lot_ref)` | 由路由层通过 SQL 全表扫描加载，然后内存构建图 |

需要特别注意的是：**查询用的身份三键与存储的唯一索引不完全一致**。路由查询依赖 `(site_id, source_system, lot_key)`，而持久化唯一约束落在 `(tenant_id, site_id, lot_ref)`。这在文档实现中被明确强调，意味着大规模 `trace-*` 查询应优先通过 `site_id/source_system/lot_key` 定位节点，并把批量导入拆成小事务以避免锁竞争。

### genealogy_edges

| 列 | 类型 | 约束 |
|---|---|---|
| `id` | `uuid` | 主键 |
| `tenant_id` | `uuid` | 外键至 `tenants` |
| `from_site_id` | `text` | 非空 |
| `from_lot_ref` | `text` | 非空 |
| `to_site_id` | `text` | 非空 |
| `to_lot_ref` | `text` | 非空 |
| `edge_kind` | `text` | 限定 `CONSUMPTION`、`SPLIT`、`MIX` |
| `quantity` | `double precision` | 必须大于 0 |
| `unit` | `text` | 非空 |
| `occurred_at` | `timestamptz` | 非空 |
| `source_system` | `text` | 非空 |
| `recorded_by_actor_id` | `uuid` | 非空 |
| `created_at` | `timestamptz` | 默认 `now()` |

| 索引 | 作用 |
|---|---|
| `genealogy_edges_from_idx` | `(tenant_id, from_site_id, from_lot_ref)` |
| `genealogy_edges_to_idx` | `(tenant_id, to_site_id, to_lot_ref)` |

### RLS 隔离

两张表均启用行级安全策略，策略表达式为 `tenant_id = qms_current_tenant()`，并用 `qms_app` 授予读写权限。这保证了租户间数据隔离由数据库而非应用层单独承担。

```mermaid
erDiagram
    TENANTS ||--o{ GENEALOGY_LOTS : "owns lots"
    TENANTS ||--o{ GENEALOGY_EDGES : "records edges"
    GENEALOGY_LOTS {
        uuid id PK
        uuid tenant_id FK
        text site_id
        text lot_ref
        text lot_kind
        text supplier_lot_ref
        timestamptz expiry_at
        text source_system
        uuid recorded_by_actor_id
        timestamptz created_at
    }
    GENEALOGY_EDGES {
        uuid id PK
        uuid tenant_id FK
        text from_site_id
        text from_lot_ref
        text to_site_id
        text to_lot_ref
        text edge_kind
        double precision quantity
        text unit
        timestamptz occurred_at
        text source_system
        uuid recorded_by_actor_id
        timestamptz created_at
    }
```

**图示来源**   
- [20261205000010_genealogy.sql:6-52](file://migrations/20261205000010_genealogy.sql#L6-L52)

**章节来源**   
- [20261205000010_genealogy.sql:1-60](file://migrations/20261205000010_genealogy.sql#L1-L60)
- [genealogy.rs（路由）:203-290](file://crates/qms-api/src/routes/genealogy.rs#L203-L290)

## 错误处理与审计

### 交付包相关错误

| 场景 | 行为 |
|---|---|
| 权限不足 | 由 `authorize` 返回授权失败 |
| 评估失败 | 不会抛出异常，而是返回带 `blockers` 的 `200` 响应 |
| 审计失败 | `append_audit` 错误会向上传播，阻止提交 |
| 事务 | 读取完成后显式 `commit` |

每次成功请求都会产生 `DELIVERY_PACKAGE_ISSUED` 审计事件，其附件包含 `complete` 和全部 `blockers.code()`。

### Genealogy 相关错误

| 错误码 | 触发位置 | 含义 |
|---|---|---|
| `GENEALOGY_TIMEZONE_REQUIRED` | 参数解析 | 时间戳缺少显式时区偏移 |
| `GENEALOGY_LOT_KIND_UNKNOWN` | 注册批次 | `lot_kind` 不是 `RAW`、`INTERMEDIATE`、`FINISHED` |
| `GENEALOGY_LOT_EXISTS` | 注册批次 | 同一 `tenant/site/source_system/lot_key` 已存在 |
| `GENEALOGY_LOT_NOT_FOUND` | 追溯前校验 | 根批次未登记 |
| `GENEALOGY_EDGE_KIND_UNKNOWN` | 记录边 | `edge_kind` 无效 |
| `GENEALOGY_QUANTITY_INVALID` | 记录边 | `quantity` 无效或小于等于零 |
| `GENEALOGY_UNIT_UNKNOWN` | 记录边与追溯 | 单位不在质量或体积表中 |
| `GENEALOGY_LOT_NOT_REGISTERED` | 记录边 | 连接了未登记批次 |

### 关键审计事件

| 事件 | 触发时机 |
|---|---|
| `DELIVERY_PACKAGE_ISSUED` | 交付包生成成功 |
| `GENEALOGY_LOT_REGISTERED` | 批次写入成功 |
| `GENEALOGY_EDGE_RECORDED` | 边写入成功 |

`GENEALOGY_LOT_REGISTERED` 和 `GENEALOGY_EDGE_RECORDED` 都使用 `object(...)` 携带对象标识，并接入请求追踪上下文。

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Authorized : "authorize 通过"
    Authorized --> Resolved : "参数解析"
    Resolved --> DryRun : "dry_run=true"
    Resolved --> Validated : "干跑=false"
    DryRun --> Done
    Validated --> Persisted : "写入租户事务"
    Persisted --> Audited : "append_audit"
    Audited --> Done : "提交"
    Resolved --> Failed : "校验失败"
    Validated --> Failed : "约束失败"
    Fail
    Done --> Idle
```

**图示来源**   
- [delivery.rs（路由）:253-343](file://crates/qms-api/src/routes/delivery.rs#L253-L343)
- [genealogy.rs（路由）:391-676](file://crates/qms-api/src/routes/genealogy.rs#L391-L676)

**章节来源**   
- [delivery.rs（路由）:253-343](file://crates/qms-api/src/routes/delivery.rs#L253-L343)
- [genealogy.rs（路由）:256-676](file://crates/qms-api/src/routes/genealogy.rs#L256-L676)

## 性能与实现建议

### 复杂度特征

- `find_lot()` 使用线性查找，时间复杂度为 `O(L)`，其中 `L` 为批次数量。
- `incoming()` 与 `outgoing()` 同样为 `O(E)`，其中 `E` 为边数量。
- `walk()` 是图的宽度优先搜索，最坏为 `O(N + E)`，但每一层都会复用线性扫描。
- 对于大图谱，建议调用方在应用层减少单次追溯涉及的节点规模，或在路由层将 `lots` 预索引为哈希表，使 `find_lot()` 降为 `O(1)`。

### 批量导入建议

- 使用中等大小的事务批次，例如每批几十到数百条 `genealogy_edges`。
- 避免跨批次并发写入同一 `from` / `to` 组合。
- 遇到 `GENEALOGY_LOT_EXISTS` 时采用幂等重试，而不是无限退避。
- 在导入结束后主动调用 `trace-back`，确认 `complete` 与 `ambiguous_lot_refs`，不要在 `complete = false` 的情况下发布可交付声明。

### 追溯结果的使用限制

| 字段 | 能否代表安全 | 建议用法 |
|---|---|---|
| `complete` | 否 | 只代表“追溯未发现阻断器” |
| `coverage` | 否 | 描述覆盖完整性 |
| `all_safe_claim_permitted` | 是 | 当前实现始终为 `false` |
| `blockers` | 是 | 具体失败原因 |
| `ambiguous_lot_refs` | 是 | 防止仅按批次号生成报表 |

**章节来源**   
- [genealogy.rs（内核）:535-648](file://crates/qms-kernel/src/genealogy.rs#L535-L648)
- [genealogy.rs（路由）:65-200](file://crates/qms-api/src/routes/genealogy.rs#L65-L200)

## 故障排查

### 交付包常见问题

| 现象 | 可能原因 | 排查方向 |
|---|---|---|
| `SOURCE_MAPPING` 不可用 | `known_sources` 存在但没有责任人 | 检查该来源的责任人配置与 `source_sync_runs` 记录 |
| `RECONCILIATION_REPORT` 不可用 | 来源没有同步声明 | 检查 `reconciliation_report` 中该 `source_system` 是否存在 |
| `ALERT_OWNERS` 不可用 | 来源不健康且无人负责 | 检查 `freshness`、`unreconciled_runs` 和责任升级 |
| `DATA_EXIT` 不可用 | 导出模型缺少类型或不符合人审审计策略 | 检查 `exports::data_exit()` 返回的 `object_types`、`human_only`、`audited` |
| 阻塞仍显示高风缺陷 | 高风险缺陷不因豁免消失 | 修复缺陷或降低严重性 |

### Genealogy 常见问题

| 现象 | 可能原因 | 排查方向 |
|---|---|---|
| 追溯返回 `RootUnknown` | 根节点不在 `genealogy_lots` | 先注册批次，再追溯 |
| 边写入选中未登记的批次 | 边连接目标未注册 | 先把 `from` 与 `to` 注册完 |
| 出现 `UnitUnknown` | `unit` 不在质量或体积表 | 使用 `mg`、`g`、`kg`、`t`、`mL`、`L`、`m3` |
| 出现 `UnitIncompatible` | 同一节点混入不同维度单位 | 统一输入、输出或内部边单位 |
| 出现 `QuantityNotConserved` | 出库超过入库且超容差 | 检查 `charge_in` 与 `charge_out` |
| 出现 `ExpiredInput` | `expiry_at < occurred_at` | 调整消费时间或批次有效期 |
| 出现 `MaterialVersionMissing` | `material_ref` 或 `material_version` 为空 | 填写两个字段，不允许空格 |
| 出现 `MaterialVersionMismatch` | 同一物料两个版本被混合 | 禁止合并不同版本 |
| `TraceResult.complete = true` 仍拒绝安全声明 | `all_safe_claim_permitted` 固定为 `false` | 这是预期语义 |
| `ambiguous_lot_refs` 非空 | 同一 `lot_ref` 对应多个 `NodeKey` | 改用 `(site_id, source_system, lot_key)` 定位批次 |

**章节来源**   
- [delivery.rs（内核）:266-424](file://crates/qms-kernel/src/delivery.rs#L266-L424)
- [genealogy.rs（内核）:200-648](file://crates/qms-kernel/src/genealogy.rs#L200-L648)
- [genealogy.rs（路由）:65-200](file://crates/qms-api/src/routes/genealogy.rs#L65-L200)

## 结论

交付包与批次 Genealogy 分别解决了质量体系中的两类证据问题：

- 交付包把租户实际持有的来源映射、测试证据、重算报告、运行 SOP、告警责任人、数据导出策略组合成一个可审计的报告，并通过 `assess()` 判断每一项是否可以移交。
- Genealogy 用 `(site_id, source_system, lot_key)` 固化批次物理身份，阻止批次号静默合并，再用 `trace-back` 与 `trace-forward` 说明追溯范围，而不是安全声明。

两者的共同原则是**保守透明**：

- 未解释的差异不得被静默忽略。
- 无人负责的告警来源不得被当作已闭环。
- 追溯完整不代表一切安全。
- 未注册、未知单位、未声明版本、数量不守恒等问题必须通过明确阻断器暴露，而不能被丢弃或隐式降级。

理解这些语义后，调用方可可靠地区分“数据不完整”“追溯不完整”与“安全声明”，并在审计、召回、交付和合规场景中做出正确决策。