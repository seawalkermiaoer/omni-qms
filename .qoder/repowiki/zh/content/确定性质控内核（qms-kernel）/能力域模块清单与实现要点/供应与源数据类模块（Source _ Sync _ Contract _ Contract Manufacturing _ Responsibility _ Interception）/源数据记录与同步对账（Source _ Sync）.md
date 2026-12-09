# 源数据记录与同步对账（Source / Sync）

<cite>
**本文档引用的文件**
- [source.rs](file://crates/qms-kernel/src/source.rs)
- [sync.rs](file://crates/qms-kernel/src/sync.rs)
- [canonical.rs](file://crates/qms-kernel/src/canonical.rs)
- [change_identification.rs](file://crates/qms-kernel/src/change_identification.rs)
- [source.rs](file://crates/qms-api/src/routes/source.rs)
- [sync.rs](file://crates/qms-api/src/routes/sync.rs)
- [platform_core.sql](file://migrations/20261205000001_platform_core.sql)
- [object_records.sql](file://migrations/20261205000003_object_records.sql)
- [sync_runs.sql](file://migrations/20261206000014_sync_runs.sql)
- [source_responsibilities.sql](file://migrations/20261206000015_source_responsibilities.sql)
- [sync_business_quantity.sql](file://migrations/20261206000016_sync_business_quantity.sql)
- [sync_import_checkpoint.sql](file://migrations/20261206000017_sync_import_checkpoint.sql)
- [source_deletions_and_ingest_failures.sql](file://migrations/20261206000020_source_deletions_and_ingest_failures.sql)
- [versionless_source_change_identification.sql](file://migrations/20261206000025_versionless_source_change_identification.sql)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心数据结构](#核心数据结构)
4. [系统架构](#系统架构)
5. [关键组件分析](#关键组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考虑](#性能考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 引言

本专题文档聚焦于 QMS Kernel 能力域中的源数据记录与同步对账模块。该模块的核心职责是：将外部源系统的数据以不可变、可审计的方式写入 QMS，支持数据的更正与删除语义；同时通过声明式同步运行和数量级对账，确保平台实际接收到的数据与源系统声称的交付范围完全一致。

与传统“接口返回 200 即完成”的设计不同，本模块要求每个同步运行必须由源系统声明其预期交付量，并由平台计数实际摄入量，任何差异都必须由明确的所有者提供逐项解释。这种设计使数据质量边界变得可度量、可追责。

对于没有自身版本机制的源系统，模块实现了“版本无关的源变更标识”语义：通过 canonical JSON 化与 SM3 摘要生成稳定变更指纹，从而支持增量同步和幂等重放，而不会伪造版本信息。

## 项目结构

该特性跨越两层：内核层定义核心领域模型与算法，API 层实现 HTTP 端点并负责事务编排。

```mermaid
graph TB
    subgraph "前端界面"
        UI_SYNC["同步运行界面"]
        UI_FRESHNESS["源数据新鲜度"]
        UI_RESPONSIBILITY["源责任矩阵"]
    end

    subgraph "API 路由层"
        ROUTE_SOURCE["源数据路由"]
        ROUTE_SYNC["同步路由"]
    end

    subgraph "QMS 内核层"
        MODEL_SOURCE["源事实与校验"]
        MODEL_SYNC["同步对账模型"]
        CANONICAL["规范化和摘要"]
        CHANGE_ID["变更标识"]
    end

    subgraph "数据存储层"
        DB_SOURCE_RECORDS["源记录表"]
        DB_RUNS["同步运行表"]
        DB_CHECKPOINTS["导入断点表"]
        DB_RESPONSIBILITIES["责任表"]
        DB_OBJECTS["对象记录表"]
    end

    UI_SYNC --> ROUTE_SYNC
    UI_FRESHNESS --> ROUTE_SYNC
    UI_RESPONSIBILITY --> ROUTE_SOURCE

    ROUTE_SOURCE --> MODEL_SOURCE
    ROUTE_SYNC --> MODEL_SYNC

    MODEL_SOURCE --> CANONICAL
    MODEL_SOURCE --> CHANGE_ID
    MODEL_SYNC --> CANONICAL

    ROUTE_SOURCE --> DB_SOURCE_RECORDS
    ROUTE_SYNC --> DB_RUNS
    ROUTE_SYNC --> DB_CHECKPOINTS
    ROUTE_SOURCE --> DB_RESPONSIBILITIES
    ROUTE_SOURCE --> DB_OBJECTS
```

**图表来源**
- [source.rs:1-60](file://crates/qms-kernel/src/source.rs#L1-L60)
- [sync.rs:1-60](file://crates/qms-kernel/src/sync.rs#L1-L60)
- [source.rs:120-180](file://crates/qms-api/src/routes/source.rs#L120-L180)
- [sync.rs:150-210](file://crates/qms-api/src/routes/sync.rs#L150-L210)

**本节来源**
- [source.rs:1-40](file://crates/qms-kernel/src/source.rs#L1-L40)
- [sync.rs:1-40](file://crates/qms-kernel/src/sync.rs#L1-L40)

## 核心数据结构

### SourceFact：源事实信封

`SourceFact` 表示来自权威源系统的业务事实。它不是普通业务记录，而是被平台永久持有的审计事实。

| 字段 | 类型 | 语义 | 约束 |
|---|---|---|---|
| `source_system` | `String` | 来源系统标识 | 必填，空白视为缺失 |
| `source_record_id` | `String` | 源系统在外部系统中的记录键 | 必填，构成幂等输入 |
| `source_version` | `Option<String>` | 源系统报告的业务版本；无版本时为 `None` | 若存在则非空；平台不伪造版本 |
| `site_id` | `String` | 设施或组织标识 | 必填 |
| `occurred_at` | `DateTime<Utc>` | 事件发生的系统时间 | 必填 |
| `ingested_at` | `DateTime<Utc>` | 平台摄入时间 | 由平台填充 |
| `unit` | `String` | 业务数量的计量单位 | 必填 |
| `quantity` | `Option<i64>` | 业务数量；不可为负数 | 可为空，空缺时数量对账不可证明 |
| `payload` | `Value` | 负载本身，作为审计证据的一部分 | 参与哈希计算 |
| `payload_hash` | `String` | 负载的 SM3 摘要 | 必须等于规范化后的实际摘要 |
| `sync_run_id` | `String` | 所属同步运行 | 必填 |

`validate_fact` 会先校验必填信封字段，再拒绝负数业务数量，最后计算规范化负载摘要并与声明值比对。任何不一致都会被报告为 `PayloadHashMismatch`，错误码为 `SOURCE_PAYLOAD_HASH_MISMATCH`。

**本节来源**
- [source.rs:12-36](file://crates/qms-kernel/src/source.rs#L12-L36)
- [source.rs:201-230](file://crates/qms-kernel/src/source.rs#L201-L230)

### CorrectionInput 与 DeletionInput：更正与删除语义

更正和删除都采用“追加版本”模式，而非覆盖旧证据。这是审计连续性的关键设计。

| 类型 | 关键字段 | 语义 |
|---|---|---|
| `CorrectionInput` | `new_version` | 新版本号，必须严格大于当前版本 |
| `CorrectionInput` | `reason` | 更正原因，不得为空 |
| `CorrectionInput` | `impact` | 影响评估，包含受影响对象清单 |
| `DeletionInput` | `new_version` | 删除标记版本，不能与历史混淆 |
| `DeletionInput` | `reason` | 删除原因，不得为空 |
| `DeletionInput` | `impact` | 删除影响评估 |

两个校验函数都遵循相同模式：

1. 版本号必须严格递增；
2. 原因或摘要必须非空；
3. `unit` 与 `sync_run_id` 必须非空；
4. 可选的 `source_version` 若存在则非空；
5. 业务数量（若存在）不能为负；
6. 负载摘要必须与声明值匹配；
7. 如果影响评估涉及已签名证据，必须同时要求重新审核与重新签名。

`ImpactAssessment` 的 `affected_objects` 允许跨对象追踪更正的影响面，`requires_re_review` 与 `requires_resign` 决定后续流程是否需要额外控制门。

**本节来源**
- [source.rs:38-92](file://crates/qms-kernel/src/source.rs#L38-L92)
- [source.rs:232-330](file://crates/qms-kernel/src/source.rs#L232-L330)

### SyncDeclaration：同步运行声明

`SyncDeclaration` 代表源系统对其一次数据投递的预期承诺。它是同步对账的基准。

| 字段 | 含义 | 规则 |
|---|---|---|
| `source_system` | 来源系统 | 必填 |
| `sync_run_id` | 运行标识 | 唯一，幂等键 |
| `declared_record_count` | 声明记录总数 | 非负 |
| `declared_quantity` | 声明业务总量 | 非负 |
| `unit` | 计量单位 | 必填且非空 |
| `window_start` / `window_end` | 时间窗口 | 结束不早于开始 |
| `run_kind` | 运行类型 | `INCREMENTAL` 或 `HISTORICAL_IMPORT` |
| `snapshot_boundary` | 历史导入快照边界 | 仅历史导入时必填，必须位于窗口内 |
| `covered_through` | 已被前次运行覆盖的时间截止点 | 用于有效窗口计算 |

`effective_window()` 是关键算法：它会以 `covered_through` 作为窗口的起始下界，并在历史导入场景中以 `snapshot_boundary` 作为结束上界。这保证跨越导入边界的运行既不会丢失记录，也不会重复计数。

`checkpoint_boundary()` 给出经校对后可用于推进导入断点的时刻，只有对账通过的运行才能将其持久化。

**本节来源**
- [sync.rs:82-124](file://crates/qms-kernel/src/sync.rs#L82-L124)
- [sync.rs:296-315](file://crates/qms-kernel/src/sync.rs#L296-L315)

### IngestedRun：平台实际摄入统计

`IngestedRun` 描述平台在一次运行窗口内真实收到的数据特征。

| 字段 | 含义 |
|---|---|
| `record_count` | 去重后属于本次运行的记录数 |
| `units` | 记录出现的计量单位集合 |
| `out_of_window_records` | 落在时间窗口之外的记录数 |
| `already_covered_records` | 落在此前已校对范围内的记录数 |
| `last_ingested_at` | 最新摄入时间 |
| `quantity_total` | 可证明的业务总量 |
| `quantity_missing_records` | 缺少业务数量的记录数 |

其中 `already_covered_records` 特别重要：它们是历史导入窗口中更早运行时产生的证据行，保留作证据但不计入本次数量，因此不会造成重复计数。

**本节来源**
- [sync.rs:126-144](file://crates/qms-kernel/src/sync.rs#L126-L144)

### Reconciliation：单次运行的对账结果

| 字段 | 含义 |
|---|---|
| `declared_record_count` | 声明记录数 |
| `ingested_record_count` | 实际记录数 |
| `difference` | 差值；正值表示记录缺失 |
| `explained_difference` | 已解释的差值总和 |
| `declared_quantity` / `ingested_quantity` | 声明与实际数量 |
| `quantity_difference` / `explained_quantity_difference` | 数量差值及其已解释部分 |
| `quantity_missing_records` | 数量不可证明的记录数 |
| `unit_mismatches` | 未声明却出现的单位 |
| `out_of_window_records` | 越界记录 |
| `already_covered_records` | 已覆盖记录 |
| `effective_window_start` / `effective_window_end` | 实际计数窗口 |
| `status` | 对账状态 |

`is_reconciled()` 只有在状态为 `MATCHED` 或 `EXPLAINED` 时才返回真值。这是运行生命周期能否进入已完成阶段的关键判定。

**本节来源**
- [sync.rs:226-277](file://crates/qms-kernel/src/sync.rs#L226-L277)

### SourceRecord 相关模型

源记录的主表维护当前元数据，版本表持有完整审计链。核心字段包括记录标识、当前版本、位置标识、负载哈希、时间戳、单位、数量、关联对象以及同步运行引用。

版本表还支持 `deletion_marker`、`deletion_reason`、`correction_reason` 与 `impact_assessment` 等审计列，使更正与删除都以新增行的方式呈现。

**本节来源**
- [platform_core.sql:118-166](file://migrations/20261205000001_platform_core.sql#L118-L166)
- [source_deletions_and_ingest_failures.sql:1-20](file://migrations/20261206000020_source_deletions_and_ingest_failures.sql#L1-L20)

## 系统架构

整体调用路径分为四层。第一层是前端视图层，提供同步运行查看、源数据新鲜度展示与责任归属编辑界面。第二层是 API 路由层，负责参数解析、权限校验、事务编排与错误映射。第三层是 QMS 内核领域层，负责纯逻辑验证与判定。第四层是 Postgres 存储层，使用行级安全策略保护租户隔离。

```mermaid
sequenceDiagram
    participant Client as "前端或上游系统"
    participant ApiRoute as "API 路由层"
    participant Domain as "QMS 内核领域"
    participant Schema as "Postgres 模式"

    Client->>ApiRoute: "POST /api/v1/source-records"
    ApiRoute->>ApiRoute: "解析请求体与幂等键"
    ApiRoute->>Domain: "validate_fact()"
    Domain-->>ApiRoute: "校验结果"
    ApiRoute->>Domain: "identify_change()"
    Domain-->>ApiRoute: "变更标识"
    ApiRoute->>Schema: "检查历史记录"
    Schema-->>ApiRoute: "已有记录或缺失"
    ApiRoute->>Schema: "写入源记录与版本行"
    ApiRoute->>Schema: "写入导入失败台账"
    ApiRoute-->>Client: "创建成功响应"

    Note over Client,Schema: "更正或删除采用追加版本，不覆盖历史"
```

**图表来源**
- [source.rs:180-240](file://crates/qms-api/src/routes/source.rs#L180-L240)
- [source.rs:242-340](file://crates/qms-api/src/routes/source.rs#L242-L340)

### 源数据摄入主路径

从 HTTP 请求到数据库落盘的主要路径如下：

1. 路由解析 `source_system` 与 `source_record_id`，构成幂等键。
2. 若幂等键完整且非 dry-run，先检查该记录是否已进入死信状态。
3. 在 dry-run 分支中只产出渲染结果，不写入事务。
4. 计算负载的 SM3 摘要，构造 `SourceFact`。
5. 执行基础校验，确认事实合法。
6. 根据源数据合同确定变更方案。
7. 对无版本记录调用 `identify_change()`，取得变更标识。
8. 查询现有记录；若已存在，直接返回 `SOURCE_RECORD_ALREADY_EXISTS`。
9. 在单租户事务中插入主记录与首个版本行。
10. 建立与质量事件的链接（如果负载指向质量事件）。
11. 写入审计日志与出站事件队列。

**本节来源**
- [source.rs:150-240](file://crates/qms-api/src/routes/source.rs#L150-L240)
- [source.rs:242-470](file://crates/qms-api/src/routes/source.rs#L242-L470)

### 同步对账主路径

同步运行的生命周期由以下状态组成：

```mermaid
stateDiagram-v2
    [*] --> 已声明
    已声明 --> 运行中 : "首次入库"
    运行中 --> 已完成 : "记录数与业务数量匹配"
    运行中 --> 已解释 : "所有差异均有命名所有者说明"
    运行中 --> 差异未解释 : "记录数或数量仍有未说明差异"
    运行中 --> 单位不匹配 : "出现未声明的单位"
    运行中 --> 窗口不匹配 : "存在越界记录"
    运行中 --> 数量不可证明 : "声明了数量但记录缺少数量"
    已完成 --> [*]
    已解释 --> [*]
    差异未解释 --> 运行中 : "补充解释"
    单位不匹配 --> 运行中 : "修正单位"
    窗口不匹配 --> 运行中 : "修正时间窗口"
    数量不可证明 --> 运行中 : "补齐业务数量"
```

[此图为概念性流程图，不直接映射具体代码结构，因此不提供图表来源]

对账判定按固定优先级执行：

1. 是否存在未声明单位 → 单位不匹配。
2. 是否存在越界记录 → 窗口不匹配。
3. 是否声明了正数量但存在数量缺失记录 → 数量不可证明。
4. 差值全部为零 → 完全匹配。
5. 记录差值与数量差值均被解释条目完全覆盖 → 已解释。
6. 否则 → 差异未解释。

`reconcile()` 还会对所有解释条目标的一致性进行二次校验：不能为没有差异的维度提供解释，每条解释必须附带原因与命名所有者，差值不能为零。

**本节来源**
- [sync.rs:279-410](file://crates/qms-kernel/src/sync.rs#L279-L410)
- [sync.rs:201-240](file://crates/qms-api/src/routes/sync.rs#L201-L240)

## 关键组件分析

### 版本无关的源变更标识

当源系统不提供业务版本时，平台绝不自制版本。tenant 需在源数据合同中显式声明该系统的变更识别方式为负载摘要。此时，变更密钥是规范化负载的 SM3 摘要。

这个设计的目标是让同一份数据在不同环境、不同序列化路径中都能产生稳定标识，从而使增量同步和幂等重放成为可能。

```mermaid
flowchart TD
    StartNode["收到源事实"] --> HasVersion{"是否存在非空 source_version"}
    HasVersion -->|是| UseVersion["使用源系统版本<br/>作为变更密钥"]
    HasVersion -->|否| CheckContract{"源数据合同是否声明<br/>负载摘要方案"}
    CheckContract -->|否| RejectError["报错：需要版本或摘要方案"]
    CheckContract -->|是| ComputeDigest["规范化负载并计算 SM3 摘要"]
    ComputeDigest --> DigestEmpty{"摘要是否为空"}
    DigestEmpty -->|是| RejectEmpty["报错：变更密钥缺失"]
    DigestEmpty -->|否| UseDigest["使用摘要作为变更密钥"]
    UseVersion --> Output["返回变更标识"]
    UseDigest --> Output
```

**图表来源**
- [change_identification.rs:78-103](file://crates/qms-kernel/src/change_identification.rs#L78-L103)

#### 规范化的确定性

`canonicalize()` 的行为决定了 SM3 是否可复现：

- 对象键按字节顺序排序；
- 不输出无意义空白；
- 浮点数被直接拒绝，因为 JSONB 无法稳定保留浮点数的精确文本形式；
- 整数以十进制字符串形式写出；
- 字符串按标准 JSON 序列化。

`digest_value()` 先规范化负载，再用 `sm3_hex()` 计算十六进制摘要。最终结果是固定长度小写十六进制串，可在 Rust 进程与 PostgreSQL JSONB 之间保持一致。

`canonicalize()` 在遇到浮点数时会返回 `FloatNotSupported`，在遇到不受支持的数字类型时返回 `UnsupportedNumber`。两者都会携带发现位置的路径，便于定位问题负载。

**本节来源**
- [canonical.rs:1-74](file://crates/qms-kernel/src/canonical.rs#L1-L74)
- [canonical.rs:76-142](file://crates/qms-kernel/src/canonical.rs#L76-L142)
- [change_identification.rs:1-76](file://crates/qms-kernel/src/change_identification.rs#L1-L76)

### 幂等性与 Idempotency-Key 指纹

幂等键由两部分构成：

1. **Idempotency-Key 指纹**：由请求体经过规范化与摘要生成稳定指纹，使重复提交同一份数据得到确定性结果。
2. **来源事件作用域**：幂等作用域限定在当前源系统与源记录键范围内，避免跨系统误判。

API 层的幂等处理有以下特点：

- 幂等键完整时才启用幂等检查；
- dry-run 请求不参与死信与幂等台账的状态变更；
- 重复请求不会产生新记录，而是返回原记录的幂等结果；
- 重复声明的同步运行会在声明内容完全一致时返回既有运行。

**本节来源**
- [source.rs:150-210](file://crates/qms-api/src/routes/source.rs#L150-L210)
- [source.rs:520-580](file://crates/qms-api/src/routes/source.rs#L520-L580)

### Import Checkpoint：导入断点与恢复策略

导入断点对应 `covered_through`。它的语义是：“所有在这个时刻及之前的事件，已经被某个已校对的同步运行纳入计票”。

```mermaid
flowchart TD
    Declare["声明同步运行"] --> GetCheckpoint["读取前次覆盖截止点"]
    GetCheckpoint --> Validate["校验时间窗口"]
    Validate --> EffectiveWindow["计算有效窗口"]
    EffectiveWindow --> Ingest["实际摄入"]
    Ingest --> Reconcile["执行对账"]
    Reconcile --> IsReconciled{"是否已校对"}
    IsReconciled -->|否| KeepCheckpoint["保持断点不变"]
    IsReconciled -->|是| AdvanceBoundary["推进至检查点边界"]
    AdvanceBoundary --> WriteAudit["写入审计日志"]
    KeepCheckpoint --> End["等待下一次运行"]
    WriteAudit --> End
```

**图表来源**
- [sync.rs:240-300](file://crates/qms-api/src/routes/sync.rs#L240-L300)
- [sync.rs:296-315](file://crates/qms-kernel/src/sync.rs#L296-L315)

断点推进的防护规则包括：

- 未校对的运行绝不推进断点；
- 断点只能通过 `INSERT ... ON CONFLICT ... DO UPDATE` 的形式向前移动，并且只有当新边界严格大于旧边界时才更新；
- 历史导入要求 `snapshot_boundary` 必须在声明窗口内且不早于既有断点；
- 如果新运行开始时间晚于断点，会被拒绝，以免中间时间段的记录静默丢失；
- 断点推进成功后会追加一条名为 `SOURCE_SYNC_CHECKPOINT_ADVANCED` 的审计事件。

**本节来源**
- [sync.rs:260-300](file://crates/qms-api/src/routes/sync.rs#L260-L300)
- [sync_import_checkpoint.sql:1-33](file://migrations/20261206000017_sync_import_checkpoint.sql#L1-L33)

### 业务数量对账的执行过程

数量对账不是简单比较“总数相等”。它对每个维度的差异都要求有命名所有者提供解释，并区分“完全匹配”“已解释”“差异未解释”等多种状态。

| 判定条件 | 对账状态 | 是否可完成 |
|---|---|---|
| 声明记录数与实际记录数相等 | MATCHED | 可以 |
| 所有记录差值与数量差值均由解释覆盖 | EXPLAINED | 可以 |
| 仍存在记录或数量差值 | DIFFERENCE_UNEXPLAINED | 不可以 |
| 出现了未在声明中宣告的单位 | UNIT_MISMATCH | 不可以 |
| 存在越界记录 | WINDOW_MISMATCH | 不可以 |
| 声明了数量但实际记录缺少数量 | QUANTITY_UNVERIFIABLE | 不可以 |

解释项通过 `ExplanationDimension` 标明自己针对的是记录数还是数量。两者的差值各自累加，最终与声明差值做等值比较。

**本节来源**
- [sync.rs:279-410](file://crates/qms-kernel/src/sync.rs#L279-L410)
- [sync_business_quantity.sql:1-16](file://migrations/20261206000016_sync_business_quantity.sql#L1-L16)

### 解释结果的判定规则

`SyncExplanation` 的每个字段都有明确约束：

| 字段 | 约束 | 错误码 |
|---|---|---|
| `dimension` | 必须为 RECORD_COUNT 或 QUANTITY | SYNC_EXPLANATION_DIMENSION_INVALID |
| `difference` | 必须非零 | SYNC_EXPLANATION_WITHOUT_DIFFERENCE |
| `reason` | 不得为空字符串 | SYNC_EXPLANATION_REASON_REQUIRED |
| `named_owner` | 不得为空字符串 | SYNC_EXPLANATION_OWNER_REQUIRED |

此外，解释只能存在于真正存在差异的维度上：如果对某一维度的差值为零却提交了该维度的解释，也会被拒绝。这是一个主动一致性检查，防止用错误解释掩盖真实差异。

**本节来源**
- [sync.rs:326-365](file://crates/qms-kernel/src/sync.rs#L326-L365)

### 源记录的责任归属判定

`source_responsibilities` 表把来源系统绑定到业务流程所需的治理元数据：

| 字段 | 含义 |
|---|---|
| `source_system` | 来源系统 |
| `dataset` | 数据集 |
| `master_system` | 主数据系统 |
| `business_owner` | 业务所有者 |
| `interface_owner` | 接口所有者 |
| `access_scope` | 访问范围 |
| `quality_purpose` | 质量用途 |
| `retention_requirement` | 保留要求 |
| `risk_level` | LOW / MEDIUM / HIGH / CRITICAL |

责任表的联合主键是 `(tenant_id, source_system)`。这意味着同一租户下每个来源系统只能有一条当前责任记录。更新操作会改变责任人，而每一次更新都由 API 层审计。

责任数据会与同步健康状态联动：高危险级别的系统若缺乏稳定的同步对账或证据新鲜度过期，会触发升级路线，阻止基于不稳定数据的高风险决策。

**本节来源**
- [source_responsibilities.sql:1-31](file://migrations/20261206000015_source_responsibilities.sql#L1-L31)
- [sync.rs:412-477](file://crates/qms-kernel/src/sync.rs#L412-L477)

### 导入失败与重试预算

自动重试不是无限资源。当一个同源的幂等请求反复被拒绝时，系统会累计失败次数；达到上限后就转为 DEAD_LETTER 状态，此后只允许人工回放。

| 状态 | 含义 | 能否自动重试 |
|---|---|---|
| OPEN | 仍在尝试次数预算内 | 能 |
| DEAD_LETTER | 达到最大失败次数 | 不能 |
| REPLAYED | 已由人工回放成功 | 不能再次回放 |

`MAX_INGEST_ATTEMPTS` 默认值为 3。超出后写入 DEAD_LETTER 状态，API 对自动调用返回 `SOURCE_INGEST_DEAD_LETTERED`。回放必须是人类身份，且需要显式的授权；失败后会再次增加尝试计数并记录最后一次错误。

**本节来源**
- [source.rs:332-413](file://crates/qms-kernel/src/source.rs#L332-L413)
- [source.rs:674-830](file://crates/qms-api/src/routes/source.rs#L674-L830)
- [source_deletions_and_ingest_failures.sql:22-41](file://migrations/20261206000020_source_deletions_and_ingest_failures.sql#L22-L41)

## 依赖关系分析

### 内核模块之间的依赖

```mermaid
graph LR
    SOURCE["source.rs"]
    SYNC["sync.rs"]
    CANONICAL["canonical.rs"]
    CHANGEID["change_identification.rs"]

    SOURCE --> CANONICAL
    SOURCE --> CHANGEID
    SYNC --> CANONICAL
    SYNC --> SOURCE
```

**图表来源**
- [source.rs:8-10](file://crates/qms-kernel/src/source.rs#L8-L10)
- [sync.rs:6-7](file://crates/qms-kernel/src/sync.rs#L6-L7)

### API 路由与内核模型的依赖

API 路由层只做适配：解析参数、绑定租户上下文、管理事务、转换错误格式。真正的业务规则留在内核层。这样做的收益是，幂等性约束、变更标识算法、数量对账规则都可以被单元测试独立验证。

```mermaid
graph TD
    RouteSource["API / 源路由"]
    RouteSync["API / 同步路由"]
    KernelSource["内核源模块"]
    KernelSync["内核同步模块"]
    KernelCanonical["内核规范化模块"]
    KernelChangeId["内核变更标识模块"]

    RouteSource --> KernelSource
    RouteSync --> KernelSync
    KernelSource --> KernelCanonical
    KernelSource --> KernelChangeId
    KernelSync --> KernelCanonical
```

**图表来源**
- [source.rs:120-180](file://crates/qms-api/src/routes/source.rs#L120-L180)
- [sync.rs:1-60](file://crates/qms-api/src/routes/sync.rs#L1-L60)

**本节来源**
- [source.rs:120-240](file://crates/qms-api/src/routes/source.rs#L120-L240)
- [sync.rs:20-60](file://crates/qms-api/src/routes/sync.rs#L20-L60)

## 性能考虑

### 索引设计

同步与源数据的高频查询主要依赖以下索引组合：

| 表 | 索引列 | 用途 |
|---|---|---|
| `source_records` | `tenant_id, source_system, source_record_id` | 幂等查询与冲突检测 |
| `source_record_versions` | `tenant_id, source_record_id, version` | 审计版本定位 |
| `source_sync_runs` | `tenant_id, source_system, declared_at DESC` | 按来源系统浏览运行 |
| `source_sync_explanations` | `tenant_id, sync_run_pk, recorded_at ASC` | 查询单个运行的解释列表 |
| `source_sync_checkpoints` | `tenant_id, source_system` | 读取与推进断点 |

对账单查询使用窗口化的子查询，并通过 `DISTINCT ON` 配合 `ORDER BY source_record_id, version DESC` 选择每个记录的新版本。这样可以避免同一个更正被重复计数。

**本节来源**
- [sync.rs:220-260](file://crates/qms-api/src/routes/sync.rs#L220-L260)
- [sync_runs.sql:16-20](file://migrations/20261206000014_sync_runs.sql#L16-L20)

### 批量写入建议

当前实现中，单次源记录录入会在一个租户事务中写入主记录、首版本行、质量事件链接、审计日志与出站事件。对于大批量历史导入，应当优先考虑批量化 SQL，例如：

- 使用事务级 COPY 或批量 INSERT；
- 减少逐行 JOIN 与聚合；
- 在同步校验之前预计算变更标识；
- 将对账聚合拆分到只读副本。

### 扫描成本警告

`ingested_for_run()` 的聚合查询会按 `tenant_id, source_system, sync_run_id` 过滤，并对每个记录做一次版本去重。随着源系统数据增长，这个查询会成为同步报告的主要瓶颈。建议在大规模环境下为 `source_record_versions` 增加更窄的复合索引，并考虑对历史运行导出异步报表。

**本节来源**
- [sync.rs:220-260](file://crates/qms-api/src/routes/sync.rs#L220-L260)

## 故障排查指南

### 对账不平

症状：同步运行停留在“差异未解释”或“数量不可证明”。

排查步骤：

1. 检查声明窗口是否与导入断点重叠。
2. 查看是否存在未声明的单位，导致状态变为单位不匹配。
3. 检查是否有记录出现在窗口之外。
4. 如果声明了数量但实际记录数量为空，状态会是数量不可证明。
5. 核对解释行中的差值是否与声明差值完全一致。

常见根因：

- 源系统分批发送，`window_end` 小于实际数据发生时间；
- 导入窗口覆盖了历史断点之后的一段区间，但没有补齐该区间；
- 某些记录缺少 `quantity`，但上层仍声称投运了业务数量；
- 解释条目使用了错误的维度。

**本节来源**
- [sync.rs:326-410](file://crates/qms-kernel/src/sync.rs#L326-L410)
- [sync_business_quantity.sql:1-16](file://migrations/20261206000016_sync_business_quantity.sql#L1-L16)

### 导入断点异常

症状：同步运行始终无法推进断点，或断点回退。

排查思路：

- 未校对的运行不会推进断点，这是有意保护；
- 断点只在有新边界严格大于旧边界时更新；
- 历史导入若遗漏 `snapshot_boundary`，会以 `SYNC_IMPORT_BOUNDARY_REQUIRED` 拒绝；
- 若边界不在窗口内，会报 `SYNC_IMPORT_BOUNDARY_OUTSIDE_WINDOW`；
- 若边界不前进，会报 `SYNC_IMPORT_BOUNDARY_NOT_ADVANCING`；
- 若新运行窗口开始时间超过既有断点，会以 `SYNC_RUN_WINDOW_GAP` 拒绝。

修复方法通常是：重新声明正确的窗口，把断点之后的区间纳入新的导入运行，而不是试图手动修改断点。

**本节来源**
- [sync.rs:260-315](file://crates/qms-kernel/src/sync.rs#L260-L315)
- [sync_import_checkpoint.sql:1-33](file://migrations/20261206000017_sync_import_checkpoint.sql#L1-L33)

### 幂等键冲突

症状：重复提交返回冲突或返回既有记录。

判断规则：

- 幂等键由幂等指纹与源系统、源记录键作用域共同决定；
- 如果声明的同步运行内容完全一致，会直接返回既有运行；
- 如果声明内容不同，例如数量、单位、窗口或快照边界变化，会拒绝新声明；
- 重复摄入相同源记录会返回 `SOURCE_RECORD_ALREADY_EXISTS`；
- dry-run 不会污染幂等或失败台账。

**本节来源**
- [source.rs:150-240](file://crates/qms-api/src/routes/source.rs#L150-L240)
- [sync.rs:580-650](file://crates/qms-api/src/routes/sync.rs#L580-L650)

### 负载哈希不一致

症状：提示 `PAYLOAD_NOT_CANONICALISABLE` 或 `SOURCE_PAYLOAD_HASH_MISMATCH`。

原因通常是：

- 客户端自行计算的哈希与后端规范化路径不一致；
- 负载中包含浮点数，被规范化流程直接拒绝；
- 负载中的数值被序列化为非十进制形式；
- 键的顺序或空白在传输过程中发生变化。

排查时应该先拿到失败负载，观察规范化路径给出的错误位置，再对比客户端使用的 JSON 库与服务器端的 `canonicalize()` 行为是否一致。

**本节来源**
- [canonical.rs:22-74](file://crates/qms-kernel/src/canonical.rs#L22-L74)
- [source.rs:201-230](file://crates/qms-kernel/src/source.rs#L201-L230)

### 死信状态锁定

症状：幂等调用被拒绝，提示需人工回放。

处理流程：

1. 调出对应失败的 `request_payload`；
2. 确认该失败不是由于系统配置问题导致的持续错误；
3. 通过回放端点由人类身份提交；
4. 回放可以替换负载，也可以直接使用原始负载；
5. 回放失败会继续增加尝试次数，并记录新的错误信息；
6. 回放成功后失败项转为 `REPLAYED`。

**本节来源**
- [source.rs:332-413](file://crates/qms-kernel/src/source.rs#L332-L413)
- [source.rs:674-830](file://crates/qms-api/src/routes/source.rs#L674-L830)

## 结论

源数据记录与同步对账模块把“数据来源可靠性”从隐式信任转变为显式契约。它的核心设计要点可以归纳为：

1. 每个源事实都是不可变的审计事实，更正与删除通过追加版本表达，绝不覆盖历史。
2. 负载通过规范化 JSON 与 SM3 摘要形成稳定指纹，使无版本源系统也能支持幂等重放与增量同步。
3. 同步运行必须由源系统声明预期范围，平台计数实际摄入，并区分完全匹配、已解释、差异未解释等多种判定结果。
4. 业务数量维度与记录数量维度各自需要命名所有者解释，空缺的数量会使声明不可证明。
5. 导入断点只在运行对账通过时向前推进，且只能单向更新，从而保证时间区间不会被跳过。
6. 源数据责任矩阵把系统治理元数据与同步健康联动，使高风险决策不能被不稳定数据支撑。
7. 幂等指纹与失败预算共同防止重复注入与无限重试，并把最后的控制权交给人类。

对于运维侧，最值得关注的是：对账不平通常源于时间窗口与断点不一致；负载哈希问题通常来自客户端与后端规范化路径不一致；而死信状态是一种防错设计，不应被绕过，而应通过可见的回放流程处理。