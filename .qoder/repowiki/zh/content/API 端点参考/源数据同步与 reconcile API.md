# 源数据同步与对账 REST API

<cite>
**本文档引用的文件**
- [sync.rs](file://crates/qms-api/src/routes/sync.rs)
- [source.rs](file://crates/qms-api/src/routes/source.rs)
- [sync.rs](file://crates/qms-kernel/src/sync.rs)
- [source.rs](file://crates/qms-kernel/src/source.rs)
- [outbox.rs](file://crates/qms-kernel/src/outbox.rs)
- [20261206000014_sync_runs.sql](file://migrations/20261206000014_sync_runs.sql)
- [20261206000017_sync_import_checkpoint.sql](file://migrations/20261206000017_sync_import_checkpoint.sql)
- [20261206000020_source_deletions_and_ingest_failures.sql](file://migrations/20261206000020_source_deletions_and_ingest_failures.sql)
- [sync_reconciliation.rs](file://crates/qms-api/tests/sync_reconciliation.rs)
</cite>

## 目录
1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细端点分析](#详细端点分析)
6. [依赖分析](#依赖分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 引言

本文件系统性地描述 QMS 平台中「源数据同步与对账」的 REST API。这套能力解决的核心问题是：一个上游源系统（例如 LIMS、ERP、MES）会声称自己在某次运行中投递了多少条记录、多少业务数量，但"接口返回 200"并不等于完整性——平台必须统计实际入股的记录，并在存在差异时逐项记录由命名负责人解释的原因。此外，当某个源系统长时间静默时，系统会基于每源最大年龄阈值将其暴露为损坏的数据源，而不是静默变老。

文档覆盖三大主题：

- **同步运行（Sync Run）**：声明一次同步、列出运行、查看详情、记录偏差解释。
- **新鲜度策略（Freshness）**：查看各源系统的最新摄入时间及其状态，设置每个源的最大年龄阈值。
- **源记录（Source Records）**：写入源事实、更正、删除、失败列表与失败回放。

同步的断点续传语义由「Import Checkpoint」（导入检查点）承担：每次已对账完成的运行会把其有效窗口的终点作为新的 `covered_through` 推进；未对账的运行绝不会推进它，因此下一次运行仍需覆盖同一段范围，不会跳过遗漏。修正（Correction）与删除（Deletion）以不可变增量（append-only version）的形式追加到版本表，从不覆写已签名的证据。摄入失败（Ingest Failure）在重试超过上限后进入死信区，只有人工回放才能再次投递，保证幂等。

## 项目结构

源码按领域模块划分：API 路由位于 `crates/qms-api/src/routes/`，内核领域模型位于 `crates/qms-kernel/src/`，数据库变更位于 `migrations/`，端到端测试位于 `crates/qms-api/tests/` 与 `apps/web/e2e/`。

与本文相关的文件组织如下：

| 目录 | 文件 | 职责 |
| --- | --- | --- |
| `crates/qms-api/src/routes/` | `sync.rs` | `/api/v1/sync-runs`、`/api/v1/source-freshness` 的全部 HTTP 处理器 |
| `crates/qms-api/src/routes/` | `source.rs` | `/api/v1/source-records`、失败与回放逻辑 |
| `crates/qms-kernel/src/` | `sync.rs` | 同步校验、重新对账、新鲜度评估的内核类型与算法 |
| `crates/qms-kernel/src/` | `source.rs` | 源事实校验、更正与删除校验、错误码映射 |
| `migrations/` | `20261206000014_sync_runs.sql` | `source_sync_runs`、`source_sync_explanations`、`source_freshness_policies` 表 |
| `migrations/` | `20261206000017_sync_import_checkpoint.sql` | `source_sync_checkpoints` 表（导入检查点） |
| `migrations/` | `20261206000020_source_deletions_and_ingest_failures.sql` | 源删除标记与摄入失败表 |
| `crates/qms-api/tests/` | `sync_reconciliation.rs` | 同步对账端到端用例 |

```mermaid
graph TB
    subgraph "客户端"
        Client["上游同步编排器 / 质量工作台"]
    end

    subgraph "QMS API 层"
        SyncRoutes["routes/sync.rs<br/>同步运行时路由"]
        SourceRoutes["routes/source.rs<br/>源记录路由"]
        State["state::AppState<br/>数据库连接池"]
    end

    subgraph "内核层"
        KernelSync["kernel/sync.rs<br/>声明校验 / 重新对账 / 新鲜度"]
        KernelSource["kernel/source.rs<br/>事实 / 更正 / 删除校验"]
    end

    subgraph "持久化层"
        Postgres["PostgreSQL<br/>source_sync_runs / source_sync_explanations<br/>source_freshness_policies<br/>source_sync_checkpoints<br/>source_records / source_record_versions"]
        Outbox["Outbox 投递队列"]
    end

    Client --> SyncRoutes
    Client --> SourceRoutes
    SyncRoutes --> KernelSync
    SourceRoutes --> KernelSource
    SyncRoutes --> State
    SourceRoutes --> State
    State --> Postgres
    SourceRoutes --> Outbox
```

**图表来源**
- [sync.rs:620-1052](file://crates/qms-api/src/routes/sync.rs#L620-L1052)
- [source.rs:1-200](file://crates/qms-api/src/routes/source.rs#L1-L200)
- [20261206000014_sync_runs.sql:1-80](file://migrations/20261206000014_sync_runs.sql#L1-L80)

**章节来源**
- [sync.rs:1-50](file://crates/qms-api/src/routes/sync.rs#L1-L50)
- [source.rs:1-30](file://crates/qms-api/src/routes/source.rs#L1-L30)

## 核心组件

### SyncDeclaration 与 RunKind

`SyncDeclaration` 是源系统对一次同步运行的完整声明：包含源系统名称、运行 ID、声明的记录数、声明的业务数量、计量单位、窗口起止时间、运行种类（增量或历史导入）、快照边界以及受之前运行覆盖的时间上限。运行种类决定窗口计算方式：增量运行的有效窗口终点就是 `window_end`；历史导入的有效窗口终点退化为 `snapshot_boundary`，若未提供则回到 `window_end`。有效窗口的起点可能被 `covered_through` 向后推，以保证不重复计数也不遗漏记录。

`RunKind` 仅有两个取值 `INCREMENTAL` 与 `HISTORICAL_IMPORT`，二者通过字符串解析，非法值返回 `RUN_KIND_INVALID`。

### IngestedRun 与 Reconcile 结果

`IngestedRun` 描述平台实际摄入的事实：记录总数、涉及的单位集合、落在窗口外的记录数、已被更早运行覆盖的记录数、最近一次入库时间、业务数量总和以及缺失数量的记录数。

`Reconcile` 将声明、实际与已存在的解释合并，产出两组差异（记录数差、业务数量差）、两组已解释的差异、状态（`MATCHED` / `UNEXPLAINED_RECORD_COUNT` / `UNEXPLAINED_QUANTITY` / `QUANTITY_MISSING` / `OUT_OF_WINDOW` / `ALREADY_COVERED`），并给出有效窗口的起止时间。当全部差异都被解释时 `is_reconciled()` 为真。

### FreshnessStatus 与默认阈值

新鲜度状态有三种：`FRESH`（最近摄入仍在阈值内）、`STALE { age_seconds, max_age_seconds }`（超出阈值，附年龄与上限）。默认最大年龄为 86400 秒（一天）；租户可为每个源系统自定义，未配置时回退到默认值。

**章节来源**
- [sync.rs:1-200](file://crates/qms-kernel/src/sync.rs#L1-L200)
- [sync.rs:201-300](file://crates/qms-api/src/routes/sync.rs#L201-L300)

## 架构总览

下图展示一次典型同步流程：源系统先交付事实，随后声明运行，平台根据实际摄入进行重新对账，并在存在差异时要求人工记录解释；解释完成后运行被标记为已对账，检查点随之推进。

```mermaid
sequenceDiagram
    participant Upstream as "上游源系统"
    participant Api as "routes/sync.rs"
    participant Kernel as "kernel/sync.rs"
    participant DB as "PostgreSQL"
    participant Audit as "审计日志"

    Upstream->>Api: POST /api/v1/source-records (事实)
    Api->>DB: 写入 source_record_versions
    Api-->>Upstream: 201 Created

    Upstream->>Api: POST /api/v1/sync-runs (声明运行)
    Api->>Kernel: validate_declaration()
    Kernel-->>Api: 校验通过或错误
    Api->>DB: 插入 source_sync_runs
    Api->>DB: ingested_for_run() 查询实际摄入
    Api->>Kernel: reconcile(declaration, ingested, explanations)
    Kernel-->>Api: Reconcile 结果
    Api->>DB: advance_checkpoint() 若已对账
    Api->>Audit: SYNC_RUN_DECLARED
    Api-->>Upstream: 201 + reconciliation
```

**图表来源**
- [sync.rs:620-780](file://crates/qms-api/src/routes/sync.rs#L620-L780)
- [sync.rs:201-230](file://crates/qms-api/src/routes/sync.rs#L201-L230)

### Import Checkpoint 的断点续传语义

`advance_checkpoint()` 只在运行已对账时才推进检查点。更新的 SQL 使用 `ON CONFLICT ... DO UPDATE WHERE EXCLUDED.covered_through > source_sync_checkpoints.covered_through`，从而保证检查点单调前进、只进不退。未对账的运行会保持旧的 `covered_through`，下一份声明中的 `covered_through` 会从检查点与 `window_start` 中取较大者，从而精确地只补查遗漏段，避免重复或丢失。检查点成功更新后会追加一条 `SOURCE_SYNC_CHECKPOINT_ADVANCED` 审计事件。

### Correction / Deletion 的不可变增量

`source_records` 表保存当前摘要行，而 `source_record_versions` 保存每次摄入的版本。更正是向版本表追加新版本的语义操作：版本表带有 `correction_reason` 字段；删除则是把 `deletion_marker` 置位并记录 `deletion_reason`。`source_records` 本身被 `qms_append_only()` 触发器保护，禁止更新和删除；因此任何变更都以新增版本的方式体现，签名过的旧版本始终可追溯。

### Ingest Failure 的重放幂等性

每次摄入尝试都会带上一组标识（源系统、源记录 ID、版本号或变更键）。当拒绝次数达到 `MAX_INGEST_ATTEMPTS` 后，该记录被转入死信区，自动重试被拒绝，只能通过人工回放恢复。由于幂等键与出箱回执机制配合，重放不会导致业务实体被重复应用。

## 详细端点分析

### 同步运行：声明与对账

#### `POST /api/v1/sync-runs`

声明一次同步运行，并立即触发重新对账。

**请求 schema**

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `source_system` | 字符串 | 是 | 源系统名称 |
| `sync_run_id` | 字符串 | 是 | 源侧运行唯一标识 |
| `declared_record_count` | 整数 | 是 | 声明的记录数量，必须非负 |
| `declared_quantity` | 整数 | 是 | 声明的业务数量，必须非负 |
| `unit` | 字符串 | 是 | 记录携带的计量单位 |
| `window_start` | 时间戳 | 是 | 同步窗口起始 |
| `window_end` | 时间戳 | 是 | 同步窗口结束，不得早于起始 |
| `run_kind` | 枚举 | 否 | `INCREMENTAL`（默认）或 `HISTORICAL_IMPORT` |
| `snapshot_boundary` | 时间戳 | 条件必填 | 历史导入的快照边界；非历史导入可省略 |
| `dry_run` | 布尔 | 否 | 仅模拟，不落库 |

**响应 schema（201）**

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | UUID | 平台的运行主键 |
| `source_system` | 字符串 | 源系统名称 |
| `sync_run_id` | 字符串 | 源侧运行 ID |
| `declared_record_count` | 整数 | 声明记录数 |
| `declared_quantity` | 整数 | 声明数量 |
| `unit` | 字符串 | 单位 |
| `window_start` | 时间戳 | 窗口起始 |
| `window_end` | 时间戳 | 窗口结束 |
| `run_kind` | 字符串 | `INCREMENTAL` 或 `HISTORICAL_IMPORT` |
| `snapshot_boundary` | 时间戳? | 快照边界 |
| `covered_through` | 时间戳? | 上次检查点 |
| `declared_at` | 时间戳 | 声明时间 |
| `reconciliation` | 对象 | 见下方对齐报告 schema |

**对齐报告 schema（`reconciliation`）**

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `declared_record_count` | 整数 | 声明记录数 |
| `ingested_record_count` | 整数 | 实际摄入记录数 |
| `difference` | 整数 | 记录数差 |
| `explained_difference` | 整数 | 已解释的记录差 |
| `declared_quantity` | 整数 | 声明数量 |
| `ingested_quantity` | 整数 | 实际数量 |
| `quantity_difference` | 整数 | 数量差 |
| `explained_quantity_difference` | 整数 | 已解释的数量差 |
| `quantity_missing_records` | 整数 | 缺少业务数量的记录数 |
| `unit_mismatches` | 数组 | 单位不一致清单 |
| `out_of_window_records` | 整数 | 落在窗口外的记录数 |
| `already_covered_records` | 整数 | 已被更早运行覆盖的记录数 |
| `effective_window_start` | 时间戳 | 有效窗口起点 |
| `effective_window_end` | 时间戳 | 有效窗口终点 |
| `status` | 字符串 | `MATCHED` / `UNEXPLAINED_RECORD_COUNT` / `UNEXPLAINED_QUANTITY` / `QUANTITY_MISSING` / `OUT_OF_WINDOW` / `ALREADY_COVERED` |
| `reconciled` | 布尔 | 是否已全部解释 |

**curl 示例**

```
curl -X POST http://localhost:8080/api/v1/sync-runs \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer $SOURCE_TOKEN" \
  -d '{
    "source_system": "LIMS",
    "sync_run_id": "SYNC-A",
    "declared_record_count": 2,
    "declared_quantity": 960,
    "unit": "cfu_per_25g",
    "window_start": "2026-12-01T00:00:00Z",
    "window_end": "2026-12-02T00:00:00Z"
  }'
```

**错误码**

| 错误码 | 含义 | 触发条件 |
| --- | --- | --- |
| `UNPROCESSABLE_ENTITY` | 参数不合法 | 缺字段、数量为负、单位空、窗口倒置、窗口间隙 |
| `CONFLICT` | `SYNC_RUN_DECLARATION_CONFLICT` | 同名运行已有不同数量/单位/窗口/快照边界的声明 |
| `FORBIDDEN` | 授权失败 | 缺少 `RecordSourceFact` 权限或不受允许的源系统 |

**实现要点**：处理器先做 `authorize`，再获取当前检查点填入 `covered_through`，调用 `validate_declaration`，然后按 `(tenant_id, source_system, sync_run_id)` 查重。已存在的相同声明直接返回现有行与对账结果；不同声明返回冲突。写入后追加 `SYNC_RUN_DECLARED` 审计事件，随后执行 `reconcile` 与可能的 `advance_checkpoint`。

**章节来源**
- [sync.rs:620-780](file://crates/qms-api/src/routes/sync.rs#L620-L780)
- [sync.rs:430-560](file://crates/qms-api/src/routes/sync.rs#L430-L560)
- [sync.rs:1-50](file://crates/qms-kernel/src/sync.rs#L1-L50)

---

#### `GET /api/v1/sync-runs`

列出当前租户的全部同步运行，按 `declared_at DESC, id DESC` 排序并分页。

**请求参数**

| 参数 | 类型 | 必填 | 默认值 | 说明 |
| --- | --- | --- | --- | --- |
| `limit` | 整数 | 否 | 200 | 单页最多条数，上限 1000 |

**响应 schema（200）**

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `items` | 数组 | 运行项，结构与运行详情的主体一致 |
| `total` | 整数 | 本次返回条数 |

**curl 示例**

```
curl http://localhost:8080/api/v1/sync-runs?limit=50 \
  -H "Authorization: Bearer $QA_TOKEN"
```

**错误码**

| 错误码 | 含义 | 触发条件 |
| --- | --- | --- |
| `FORBIDDEN` | 授权失败 | 缺少 `Read SOURCE_SYNC_RUN` 权限 |

**章节来源**
- [sync.rs:780-860](file://crates/qms-api/src/routes/sync.rs#L780-L860)

---

#### `GET /api/v1/sync-runs/{id}`

查看单次运行的完整详情，包括其解释列表。

**路径参数**

| 参数 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `id` | UUID | 是 | 运行主键 |

**响应 schema（200）**

除与列表相同的运行字段外，额外多出 `explanations` 数组，每一项包含：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | UUID | 解释主键 |
| `dimension` | 字符串 | `RECORD_COUNT` 或 `QUANTITY` |
| `difference` | 整数 | 差异量 |
| `reason` | 字符串 | 解释原因 |
| `named_owner` | 字符串 | 命名负责人 |
| `recorded_at` | 时间戳 | 记录时间 |

**curl 示例**

```
curl http://localhost:8080/api/v1/sync-runs/00000000-0000-0000-0000-000000000000 \
  -H "Authorization: Bearer $QA_TOKEN"
```

**错误码**

| 错误码 | 含义 | 触发条件 |
| --- | --- | --- |
| `NOT_FOUND` | `SYNC_RUN_NOT_FOUND` | 运行不存在 |
| `FORBIDDEN` | 授权失败 | 缺少 `Read SOURCE_SYNC_RUN` 或无权访问该资源 |

**章节来源**
- [sync.rs:860-935](file://crates/qms-api/src/routes/sync.rs#L860-L935)

---

#### `POST /api/v1/sync-runs/{id}/explanations`

记录某一维度的偏差解释。这是一个显式的人类动作——智能体或连接器绝不能替源系统背书为何比声明少交付。

**路径参数**

| 参数 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `id` | UUID | 是 | 运行主键 |

**请求 schema**

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `dimension` | 字符串 | 是 | `RECORD_COUNT` 或 `QUANTITY` |
| `difference` | 整数 | 是 | 差异量，必须非零且与实际差异匹配 |
| `reason` | 字符串 | 是 | 解释原因，不得为空 |
| `named_owner` | 字符串 | 是 | 命名负责人 |
| `dry_run` | 布尔 | 否 | 仅模拟 |

**响应 schema（201）**

与运行详情一致的响应，附加 `explanation` 对象，内容对应新增的解释记录。

**curl 示例**

```
curl -X POST http://localhost:8080/api/v1/sync-runs/00000000-0000-0000-0000-000000000000/explanations \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer $HUMAN_TOKEN" \
  -d '{
    "dimension": "RECORD_COUNT",
    "difference": -1,
    "reason": "LIMS 侧批量丢包一份",
    "named_owner": "LIMS-OWNER"
  }'
```

**错误码**

| 错误码 | 含义 | 触发条件 |
| --- | --- | --- |
| `FORBIDDEN` | `SYNC_EXPLANATION_HUMAN_ONLY` | 调用者不是人类身份 |
| `UNPROCESSABLE_ENTITY` | `SYNC_EXPLANATION_WITHOUT_DIFFERENCE` | 目标运行已对齐，或指定维度没有差异 |
| `UNPROCESSABLE_ENTITY` | `ExplanationDimensionInvalid` | `dimension` 不是允许值 |
| `UNPROCESSABLE_ENTITY` | 其他解释校验错误 | `reason` 或 `named_owner` 为空 |

**章节来源**
- [sync.rs:935-1052](file://crates/qms-api/src/routes/sync.rs#L935-L1052)

### 新鲜度策略

#### `GET /api/v1/source-freshness`

汇总各源系统的新鲜度与健康信息。输出来源于三部分数据的并集：`source_records`、`source_sync_runs`、`source_freshness_policies`。

**响应 schema（200）**

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `items` | 数组 | 各源系统的新鲜度条目 |
| `as_of` | 时间戳 | 评估基准时间 |
| `total` | 整数 | 返回条数 |

**`items` 每项 schema**

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `source_system` | 字符串 | 源系统名称 |
| `max_age_seconds` | 整数 | 适用的最大年龄阈值 |
| `last_ingested_at` | 时间戳? | 最近摄入时间 |
| `status` | 字符串 | `FRESH` 或 `STALE` |
| `declared_run_count` | 整数 | 声明运行数 |
| `unreconciled_runs` | 数组 | 未对齐的运行 ID |
| `freshness_limit_agreed` | 布尔 | 租户是否已为该源配置阈值 |
| `checkpoint` | 对象? | `{ covered_through, last_sync_run_id }` |
| `responsibility` | 对象? | 责任归属信息 |
| `escalation` | 对象? | 升级信息（含 `source_system`、`risk_level`、责任人、`reasons`） |
| `age_seconds` | 整数 | 仅在 `STALE` 时出现，表示距最新的实际年龄 |

**curl 示例**

```
curl http://localhost:8080/api/v1/source-freshness \
  -H "Authorization: Bearer $QA_TOKEN"
```

**错误码**

| 错误码 | 含义 | 触发条件 |
| --- | --- | --- |
| `FORBIDDEN` | 授权失败 | 缺少 `Read SOURCE_FRESHNESS` 权限 |

**章节来源**
- [sync.rs:1000-1045](file://crates/qms-api/src/routes/sync.rs#L1000-L1045)

---

#### `PUT /api/v1/source-freshness/{source_system}`

为某一源系统设置（或更新）新鲜度阈值。

**路径参数**

| 参数 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `source_system` | 字符串 | 是 | 源系统名称 |

**请求 schema**

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `max_age_seconds` | 整数 | 是 | 必须大于 0 |

**响应 schema（200）**

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `source_system` | 字符串 | 源系统名称 |
| `max_age_seconds` | 整数 | 已写入的阈值 |

**curl 示例**

```
curl -X PUT http://localhost:8080/api/v1/source-freshness/LIMS \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer $HUMAN_TOKEN" \
  -d '{"max_age_seconds": 43200}'
```

**错误码**

| 错误码 | 含义 | 触发条件 |
| --- | --- | --- |
| `FORBIDDEN` | `FRESHNESS_POLICY_HUMAN_ONLY` | 调用者不是人类身份 |
| `VALIDATION_ERROR` | `max_age_seconds must be greater than zero` | 值为非正数 |

**实现要点**：写入采用 `INSERT ... ON CONFLICT ... DO UPDATE` 的幂等形式，同时回填 `set_by_actor_id` 与 `set_at`。成功后追加 `SOURCE_FRESHNESS_POLICY_SET` 审计事件。

**章节来源**
- [sync.rs:1045-1052](file://crates/qms-api/src/routes/sync.rs#L1045-L1052)

### 源记录

#### `POST /api/v1/source-records`

接收来自上游的真实数据（源事实）。载荷经过规范化处理后作为不可变版本写入 `source_record_versions`，并建立与质量事件的链接。

**请求 schema**

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `source_system` | 字符串 | 可选 | 源系统；为空则视为无键事实 |
| `source_record_id` | 字符串 | 可选 | 源侧记录 ID |
| `source_version` | 字符串 | 视契约 | 源侧版本；由数据契约决定的变更方案控制 |
| `occurred_at` | 时间戳 | 是 | 事实发生时间 |
| `ingested_at` | 时间戳 | 否 | 平台入库时间 |
| `site_id` | 字符串 | 是 | 站点标识 |
| `object_type` | 字符串 | 可选 | 如 `QUALITY_EVENT` |
| `object_id` | UUID | 可选 | 关联的对象标识 |
| `unit` | 字符串 | 是 | 计量单位 |
| `quantity` | 整数 | 可选 | 业务数量 |
| `payload` | JSON | 是 | 事实负载 |
| `sync_run_id` | 字符串 | 可选 | 所属同步运行 ID |
| `dry_run` | 布尔 | 否 | 仅模拟 |

**响应 schema（201）**

返回源记录摘要，包含 `id`、`source_system`、`source_record_id`、`current_version`、`latest_payload_hash`、`created_at`、`updated_at` 等字段。

**curl 示例**

```
curl -X POST http://localhost:8080/api/v1/source-records \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer $SOURCE_TOKEN" \
  -d '{
    "source_system": "LIMS",
    "source_record_id": "REC-SYNC-A-1",
    "source_version": "1",
    "site_id": "SITE-A",
    "occurred_at": "2026-12-01T08:00:00Z",
    "unit": "cfu_per_25g",
    "quantity": 480,
    "payload": {"test_code": "MICRO-01", "value": 480},
    "sync_run_id": "SYNC-A"
  }'
```

**错误码**

| 错误码 | 含义 | 触发条件 |
| --- | --- | --- |
| `UNPROCESSABLE_ENTITY` | `PAYLOAD_NOT_CANONICALISABLE` | 负载无法规范化 |
| `UNPROCESSABLE_ENTITY` | 其他 `SourceError` 编码 | 负载校验失败 |

**幂等性**：同一幂等作用域内重复提交会产生相同的出箱回执；到达 `MAX_INGEST_ATTEMPTS` 后记录被死信化，后续自动重试被拒绝，只能人工回放。

**章节来源**
- [source.rs:1-200](file://crates/qms-api/src/routes/source.rs#L1-L200)

---

#### `GET /api/v1/source-records`

按条件筛选源记录的当前快照视图，返回 `source_records` 的摘要行。

**请求参数**

| 参数 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `limit` | 整数 | 否 | 分页上限 |
| `offset` | 整数 | 否 | 偏移量 |

**响应 schema（200）**

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `items` | 数组 | 源记录摘要数组 |
| `total` | 整数 | 匹配总数 |

每个摘要项包含 `id`、`tenant_id`、`source_system`、`source_record_id`、`version`、`site_id`、`object_type`、`object_id`、`latest_payload_hash`、`deleted_at`、`created_at`、`updated_at`。

**curl 示例**

```
curl "http://localhost:8080/api/v1/source-records?limit=10&offset=0" \
  -H "Authorization: Bearer $QA_TOKEN"
```

**错误码**

| 错误码 | 含义 | 触发条件 |
| --- | --- | --- |
| `FORBIDDEN` | 授权失败 | 缺少读取权限 |

---

#### `GET /api/v1/source-records/{id}`

查看某条源记录的摘要。

**路径参数**

| 参数 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `id` | UUID | 是 | 源记录主键 |

**错误码**

| 错误码 | 含义 | 触发条件 |
| --- | --- | --- |
| `NOT_FOUND` | `SOURCE_RECORD_NOT_FOUND` | 源记录不存在 |

**curl 示例**

```
curl http://localhost:8080/api/v1/source-records/00000000-0000-0000-0000-000000000000 \
  -H "Authorization: Bearer $QA_TOKEN"
```

---

#### `POST /api/v1/source-records/{id}/corrections`

对一条源事实发起更正。更正不会覆写已有版本，而是追加一个新的版本行，并带上更正原因。

**路径参数**

| 参数 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `id` | UUID | 是 | 源记录主键 |

**请求 schema**

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `cause` | 字符串 | 是 | 更正原因 |
| `payload` | JSON | 是 | 更正后的负载 |
| `occurred_at` | 时间戳 | 否 | 更正发生时间 |

**curl 示例**

```
curl -X POST http://localhost:8080/api/v1/source-records/00000000-0000-0000-0000-000000000000/corrections \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer $SOURCE_TOKEN" \
  -d '{
    "cause": "原始数量录入错误",
    "payload": {"value": 480}
  }'
```

**错误码**

| 错误码 | 含义 | 触发条件 |
| --- | --- | --- |
| `NOT_FOUND` | `SOURCE_RECORD_NOT_FOUND` | 源记录不存在 |
| `UNPROCESSABLE_ENTITY` | `validate_correction` 返回的错误 | 负载或原因不合法 |

---

#### `POST /api/v1/source-records/{id}/deletions`

标记一条源事实为删除。同样以新版本形式追加，携带 `deletion_marker` 与 `deletion_reason`。

**路径参数**

| 参数 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `id` | UUID | 是 | 源记录主键 |

**请求 schema**

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `reason` | 字符串 | 是 | 删除原因 |

**curl 示例**

```
curl -X POST http://localhost:8080/api/v1/source-records/00000000-0000-0000-0000-000000000000/deletions \
  -H "Content-Type: application/json" \
  -H "Authorization: Bearer $SOURCE_TOKEN" \
  -d '{"reason": "上游数据撤回"}'
```

**错误码**

| 错误码 | 含义 | 触发条件 |
| --- | --- | --- |
| `NOT_FOUND` | `SOURCE_RECORD_NOT_FOUND` | 源记录不存在 |
| `UNPROCESSABLE_ENTITY` | `validate_deletion` 返回的错误 | 原因不合法 |

### 摄入失败

#### `GET /api/v1/source-ingest-failures`

列出当前租户所有处于待处理的摄入失败。

**curl 示例**

```
curl http://localhost:8080/api/v1/source-ingest-failures \
  -H "Authorization: Bearer $QA_TOKEN"
```

**错误码**

| 错误码 | 含义 | 触发条件 |
| --- | --- | --- |
| `FORBIDDEN` | 授权失败 | 缺少读取权限 |

---

#### `POST /api/v1/source-ingest-failures/{id}/replay`

回放一条失败的摄入。由于输入带有幂等键（源系统、源记录 ID、版本），重放不会产生重复效应。

**路径参数**

| 参数 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `id` | UUID | 是 | 失败记录主键 |

**curl 示例**

```
curl -X POST http://localhost:8080/api/v1/source-ingest-failures/00000000-0000-0000-0000-000000000000/replay \
  -H "Authorization: Bearer $QA_TOKEN"
```

**错误码**

| 错误码 | 含义 | 触发条件 |
| --- | --- | --- |
| `NOT_FOUND` | 失败记录不存在 | ID 无效 |
| `UNPROCESSABLE_ENTITY` | 重放输入校验失败 | 幂等键重复或载荷非法 |

## 依赖分析

```mermaid
graph LR
    A["routes/sync.rs"] --> B["kernel/sync.rs"]
    A --> C["db.rs<br/>begin_tenant / append_audit"]
    A --> D["routes/source.rs"]
    B --> E["responsibility.rs<br/>风险与升级"]
    B --> F["gate.rs<br/>源系统白名单"]
    D --> G["canonical.rs<br/>负载规范化"]
    D --> H["change_identification.rs"]
    D --> I["outbox.rs"]
    A -.-> J["migrations/*_sync_runs.sql"]
    D -.-> K["migrations/*_deletions_and_failures.sql"]
```

**图表来源**
- [sync.rs:1-50](file://crates/qms-api/src/routes/sync.rs#L1-L50)
- [source.rs:1-30](file://crates/qms-api/src/routes/source.rs#L1-L30)

**章节来源**
- [sync.rs:1-50](file://crates/qms-api/src/routes/sync.rs#L1-L50)
- [source.rs:1-30](file://crates/qms-api/src/routes/source.rs#L1-L30)

### 对外部组件的配合关系

- **Outbox 回执核对**：源记录摄入通过 outbox 机制发出下游事件。幂等键与 outbox 回执一一对应，回放失败时只需重新投递同一幂等键即可让下游幂等地消费。
- **合同（Contract）**：新鲜度健康评估会加载该源的合同并评估缺口；合同不存在时该源被视为未就绪，会在升级理由中体现 `CONTRACT_NOT_READY`。
- **责任（Responsibility）**：每条新鲜度条目附带责任归属与升级决策；当存在未对账运行、静默过期或缺口时会生成升级条目。
- **审计（Audit）**：声明、解释记录、检查点推进、新鲜度策略设置都产生审计事件，便于事后稽核。

## 性能考量

- **对账查询集中在一条 SQL**。`ingested_for_run` 使用 `DISTINCT ON (v.source_record_id)` 去重取最新版本，再用 `COUNT(*) FILTER` 在单次扫描中同时统计记录数、单位集合、窗口外记录、已覆盖记录、最后入库时间与数量缺失，避免多次往返数据库。
- **列表接口走 ID 反查**。先 `SELECT id` 后用 `fetch_all` 取 ID 列表，再逐条加载运行，限制内存占用并可借助 `LIMIT` 控制页大小（默认 200，上限 1000）。
- **检查点更新是原子 O(1)**。`ON CONFLICT ... WHERE EXCLUDED > existing` 保证了只进不退的检查点推进在索引命中下是常数级成本。
- **新鲜度评估按源系统逐个扫描**。对每个源系统需要读取运行、最后入库时间、合同与责任，因此在源系统数量很大时应考虑分页或按需拉取，避免全量遍历带来的耗时。
- **约束减少后端校验开销**。SQL 层面用 `CHECK` 强制 `declared_record_count >= 0`、`window_end >= window_start`、`max_age_seconds > 0` 与非空单位/原因/负责人，使 API 层只做语义校验，降低失败分支的成本。

## 故障排查指南

### 常见问题与定位思路

| 现象 | 可能原因 | 排查步骤 |
| --- | --- | --- |
| 声明返回 `SYNC_RUN_DECLARATION_CONFLICT` | 同名运行已有不同的数量/单位/窗口/快照边界 | 用 `GET /api/v1/sync-runs` 找出该 `sync_run_id` 对应的行，对比差异字段 |
| 解释被拒绝 `SYNC_EXPLANATION_HUMAN_ONLY` | 调用者是智能体或连接器 | 改用人类令牌调用 |
| 解释被拒绝 `SYNC_EXPLANATION_WITHOUT_DIFFERENCE` | 运行已对齐或该维度无差异 | 先 `GET /api/v1/sync-runs/{id}` 查看 `reconciliation.status` |
| 检查点未推进 | 运行尚未完全对账 | 先补齐解释，或对运行执行完整的解释流程 |
| 源长期静默且 `status=STALE` | 最近摄入超过 `max_age_seconds` | 用 `PUT /api/v1/source-freshness/{source_system}` 调紧阈值以更快告警 |
| 摄入反复失败直至死信 | 负载非法或已达 `MAX_INGEST_ATTEMPTS` | 检查 `GET /api/v1/source-ingest-failures`，修复负载后人工回放 |

### 告警与升级链路

当满足以下任一条件时，新鲜度健康状态会被纳入升级决策：

- 存在未对齐的运行（`unreconciled_runs` 非空）；
- 源系统从未接入过（`NeverSynced`）；
- 证据过期（`EvidenceStale { age_seconds, max_age_seconds }`）；
- 合同未就绪（`ContractNotReady { gaps }`）。

这些升级原因会通过 `escalation_json` 渲染到 `source-freshness` 的 `escalation.reasons` 中，供闭锁门控（closure gate）判断高风险决策是否能安全落地。

**章节来源**
- [sync.rs:300-430](file://crates/qms-api/src/routes/sync.rs#L300-L430)
- [sync.rs:1000-1052](file://crates/qms-api/src/routes/sync.rs#L1000-L1052)

## 结论

本系统的同步与对账 API 围绕三个原则设计：**声明即承诺、差异需解释、证据永留存**。声明运行让源系统公开其对交付量的预期；对账阶段把平台实际摄入与之逐项比对；任何差异都必须由命名负责人留下解释，才能让运行闭合并推进检查点。新鲜度以每源最大年龄阈值衡量，静默即异常而非静默变老；修正与删除一律以不可变增量追加，保障审计轨迹完整。最后，摄入失败在耗尽重试预算后落入死信区，唯有凭幂等键进行人工回放，从而把"静默的重复投递"和"彻底的静默失效"两种风险统一收束到可观测、可追责的流程中。