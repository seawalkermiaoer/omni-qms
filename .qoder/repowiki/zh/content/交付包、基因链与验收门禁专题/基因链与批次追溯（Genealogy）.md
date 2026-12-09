# 基因链与批次追溯（Genealogy）

<cite>
**本文档引用的文件**
- [genealogy.sql](file://migrations/20261205000010_genealogy.sql)
- [unified_lot_semantics.sql](file://migrations/20261206000022_unified_lot_semantics.sql)
- [versionless_source_change_identification.sql](file://migrations/20261206000025_versionless_source_change_identification.sql)
- [genealogy.rs](file://crates/qms-kernel/src/genealogy.rs)
- [genealogy.rs（API）](file://crates/qms-api/src/routes/genealogy.rs)
- [genealogy.rs（内核测试）](file://crates/qms-kernel/tests/genealogy.rs)
- [mod.rs（路由注册）](file://crates/qms-api/src/routes/mod.rs)
</cite>

## 目录
1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录](#附录)

## 引言

本专题文档聚焦于 **基因链与批次追溯（Genealogy）** 能力，它是 OMNI-QMS 中用于回答"这批料从哪里来、又用到了哪些成品"的核心机制。整个基因链建立在两个追加式事实表之上：`genealogy_lots`（批次节点）与 `genealogy_edges`（批之间的充电/拆分/混合边）。追溯算法以 `NodeKey`（工厂 + 来源系统 + 主键）为标识单位，严格区分"批次号标签"与"批次身份"，从而保证同一批号在不同工厂、不同来源系统中不会静默合并成同一个物理批次。

本文面向希望理解"追溯断链如何发生、以及如何被报告与修复"的工程师，内容从数据库结构开始，逐步深入到内核类型、追溯数据流、API 模型，再到与统一批次语义和版本无关变更标识的关系。

## 项目结构

基因链能力横跨三层：

- **迁移层（Migrations）**：定义表结构、唯一索引、RLS 行级隔离策略，以及后续对统一批次语义的字段演进。
- **内核层（qms-kernel）**：纯函数式的追溯引擎，包含所有枚举、结构体、单位换算与时区解析逻辑。
- **API 层（qms-api）**：负责鉴权、租户隔离查询、读写 JSON、并把内核结果序列化为 trace/blocker/flow 三种输出形态。

```mermaid
graph TB
    subgraph "客户端"
        Client["调用方应用"]
    end
    subgraph "API 层 qms-api"
        Route["routes::genealogy<br/>register / list / tracing"]
        Auth["鉴权与租户上下文"]
    end
    subgraph "内核层 qms-kernel"
        Kernel["genealogy.rs<br/>Lot / Edge / NodeKey<br/>trace_back / trace_forward"]
        Convert["convert_units / parse_utc"]
    end
    subgraph "存储层"
        DB[("PostgreSQL")]
        Lots[("genealogy_lots")]
        Edges[("genealogy_edges")]
    end
    Client --> Route
    Route --> Auth
    Route --> Kernel
    Kernel --> Convert
    Route --> DB
    DB --> Lots
    DB --> Edges
```

**图示来源**
- [genealogy.rs:1-40](file://crates/qms-kernel/src/genealogy.rs#L1-L40)
- [genealogy.rs（API）:1-40](file://crates/qms-api/src/routes/genealogy.rs#L1-L40)

**章节来源**
- [genealogy.rs:1-648](file://crates/qms-kernel/src/genealogy.rs#L1-L648)
- [genealogy.rs（API）:1-676](file://crates/qms-api/src/routes/genealogy.rs#L1-L676)

## 核心组件

### 表结构与三元组标识语义

`genealogy_lots` 的每一行代表一个已注册的批次节点。其核心特征是 **"tenant_id + site_id + source_system + lot_key"** 四元组才是唯一标识，而 `lot_ref`（批次号）**只是标签**。这一设计的业务含义是：**同一批号在不同工厂不得合并**——即使两个工厂都打印了 `BATCH-001`，它们也必须分属两条不同的 `genealogy_lots` 记录。

| 列名 | 类型 | 约束 | 说明 |
| --- | --- | --- | --- |
| `id` | uuid | PRIMARY KEY | 行标识 |
| `tenant_id` | uuid | NOT NULL, FK to tenants.id | 租户隔离维度 |
| `site_id` | text | NOT NULL | 工厂/站点，参与身份判定 |
| `source_system` | text | NOT NULL | 归属的来源系统，参与身份判定 |
| `lot_key` | text | NOT NULL | 来源系统内部的批次主键 |
| `lot_ref` | text | NOT NULL | 批次号标签，**不参与身份判定** |
| `lot_kind` | text | CHECK(RAW/INTERMEDIATE/FINISHED) | 批次阶段 |
| `supplier_lot_ref` | text | nullable | 采购物料的上游供应商批号；缺失即"来源未声明" |
| `expiry_at` | timestamptz | nullable | 过期时间 |
| `recorded_by_actor_id` | uuid | NOT NULL | 记录者 actor |
| `created_at` | timestamptz | NOT NULL DEFAULT now() | 写入时间 |

`genealogy_edges` 描述批之间的充电、拆分与混合关系。迁移后边不再携带 `lot_ref`，仅保留 `from_site_id/from_source_system/from_lot_key` 与 `to_site_id/to_source_system/to_lot_key` 两段 `NodeKey`。

| 列名 | 类型 | 约束 | 说明 |
| --- | --- | --- | --- |
| `id` | uuid | PRIMARY KEY | 行标识 |
| `tenant_id` | uuid | NOT NULL, FK to tenants.id | 租户隔离维度 |
| `from_site_id` / `to_site_id` | text | NOT NULL | 起点/终点工厂 |
| `from_source_system` / `to_source_system` | text | NOT NULL | 起点/终点来源系统 |
| `from_lot_key` / `to_lot_key` | text | NOT NULL | 起点/终点批次主键 |
| `edge_kind` | text | CHECK(CONSUMPTION/SPLIT/MIX) | 边的语义 |
| `quantity` | double precision | NOT NULL, > 0 | 数量（须正数） |
| `unit` | text | NOT NULL | 计量单位 |
| `occurred_at` | timestamptz | NOT NULL | 发生时间 |
| `source_system` | text | NOT NULL | 数据来源系统 |
| `recorded_by_actor_id` | uuid | NOT NULL | 记录者 actor |
| `created_at` | timestamptz | NOT NULL DEFAULT now() | 写入时间 |

### UNIQUE 索引与 RLS 隔离策略

```mermaid
flowchart TD
    A["genealogy_lots_identity_idx<br/>UNIQUE (tenant_id, site_id, source_system, lot_key)"] --> B["阻止同厂+同来源系统+同 lot_key 重复注册"]
    C["genealogy_lots_tenant_isolation"] --> D["USING (tenant_id = qms_current_tenant())"]
    E["genealogy_edges_from_idx"] --> F["按 from_node 快速定位上游边"]
    G["genealogy_edges_to_idx"] --> H["按 to_node 快速定位下游边"]
```

**图示来源**
- [genealogy.sql:1-60](file://migrations/20261205000010_genealogy.sql#L1-L60)
- [unified_lot_semantics.sql:1-54](file://migrations/20261206000022_unified_lot_semantics.sql#L1-L54)

关键点：
- 旧版索引 `(tenant_id, site_id, lot_ref)` 已被 `(tenant_id, site_id, source_system, lot_key)` 取代，`lot_ref` 彻底退出身份判定。
- RLS Policy 通过 `qms_current_tenant()` 强制每个请求只能访问自己的 `tenant_id`，实现租户间硬隔离。
- `genealogy_edges_from_idx` 与 `genealogy_edges_to_idx` 分别覆盖逆向追溯（查入边）与正向追溯（查出边）的常见查询模式。

**章节来源**
- [genealogy.sql:1-60](file://migrations/20261205000010_genealogy.sql#L1-L60)
- [unified_lot_semantics.sql:1-54](file://migrations/20261206000022_unified_lot_semantics.sql#L1-L54)

### 内核类型一览

| 类型 | 位置 | 职责 |
| --- | --- | --- |
| `LotKind` | genealogy.rs | RAW / INTERMEDIATE / FINISHED 三态 |
| `EdgeKind` | genealogy.rs | CONSUMPTION / SPLIT / MIX 三种连接语义 |
| `NodeKey` | genealogy.rs | {site_id, source_system, lot_key} 三元组标识 |
| `NodeRef` | genealogy.rs | `NodeKey` + 可选 `lot_ref` 标签 |
| `Lot` | genealogy.rs | 已注册批次：含材料编码/版本/供应商批号/过期时间 |
| `Edge` | genealogy.rs | 一条边：from → to + kind + quantity + unit + occurred_at |
| `NormalizedFlow` | genealogy.rs | 归一化后的单侧流量：base_unit + quantity + edge_count |
| `TraceResult` | genealogy.rs | 一次追溯的完整产物 |
| `GenealogyBlocker` | genealogy.rs | 阻断类告警聚合体 |

其中 `LotKind` 与 `EdgeKind` 均使用 `SCREAMING_SNAKE_CASE` 进行 JSON 序列化（如 `RAW`、`CONSUMPTION`），并暴露 `parse` / `as_str` 双向转换。

**章节来源**
- [genealogy.rs:17-220](file://crates/qms-kernel/src/genealogy.rs#L17-L220)

## 架构总览

```mermaid
sequenceDiagram
    participant Caller as "调用方"
    participant API as "routes::genealogy::tracing"
    participant Tx as "begin_tenant(tx)"
    participant DB as "genealogy_lots / genealogy_edges"
    participant Kernel as "qms_kernel::genealogy"
    Caller->>API: GET/POST ?direction=BACKWARD&...
    API->>API: authorize(Action::Read, GENEALOGY_LOT)
    API->>Tx: begin_tenant(pool, tenant_id)
    Tx->>DB: SELECT * WHERE tenant_id=$1
    DB-->>Tx: lots, edges
    Tx-->>API: committed
    API->>Kernel: trace_back / trace_forward(lots, edges, root)
    Kernel->>Kernel: walk(...) + check_edge + normalized_flow
    Kernel-->>API: TraceResult
    API->>API: trace_json(...)+blocker_json+flow_json
    API-->>Caller: JSON(trace)
```

**图示来源**
- [genealogy.rs（API）:201-450](file://crates/qms-api/src/routes/genealogy.rs#L201-L450)
- [genealogy.rs:560-648](file://crates/qms-kernel/src/genealogy.rs#L560-L648)

## 详细组件分析

### 追溯内核：walk、trace_back、trace_forward

内核提供两个对外入口：`trace_back`（上游追溯）与 `trace_forward`（下游追溯）。二者共享同一套 BFS 遍历器 `walk`，差异仅在于方向布尔值 `forward`。

```mermaid
flowchart TD
    Start(["walk(root, forward)"]) --> QInit["seen={root}; queue=[root]"]
    QInit --> Pop{"queue 非空?"}
    Pop -->|否| Dedup["blockers 去重"]
    Pop -->|是| PushNode["nodes.push(key)"]
    PushNode --> FindLot["find_lot(key)"]
    FindLot --> CheckUnknown{"lot 是否未知?"}
    CheckUnknown -->|是| AddLotUnknown["push LotUnknown"]
    CheckUnknown -->|否| CheckMaterial{"declares_material?"}
    CheckMaterial -->|否| AddMaterialMissing["push MaterialVersionMissing"]
    CheckMaterial -->|是| GetEdges["into=incoming; out=outgoing"]
    AddLotUnknown --> GetEdges
    AddMaterialMissing --> GetEdges
    GetEdges --> DirCheck{"direction 判断"}
    DirCheck -->|"backward 且无入边"| SourceCheck{"is_declared_source?"}
    SourceCheck -->|否| AddSourceMissing["push SourceMissing"]
    SourceCheck -->|是| EdgeLoop
    DirCheck -->|"forward 且无出边"| FinishCheck{"kind==FINISHED?"}
    FinishCheck -->|否| AddDownstream["push DownstreamUnknown"]
    FinishCheck -->|是| EdgeLoop
    AddSourceMissing --> EdgeLoop
    AddDownstream --> EdgeLoop
    EdgeLoop["for each edge: check_edge + normalized_flow + check_conservation"] --> FlowAccum["inputs/outputs 累加"]
    FlowAccum --> Next{"next = forward? out : into"}
    Next --> Enqueue{"目标已在 seen?"}
    Enqueue -->|否| PushQ["queue.push(target); traversed.push(edge)"]
    Enqueue -->|是| Pop
    PushQ --> Pop
    Dedup --> End(["返回 nodes, edges, blockers, inputs, outputs"])
```

**图示来源**
- [genealogy.rs:505-560](file://crates/qms-kernel/src/genealogy.rs#L505-L560)
- [genealogy.rs:560-648](file://crates/qms-kernel/src/genealogy.rs#L560-L648)

#### coverage COMPLETE / INCOMPLETE 约定

`TraceResult.complete` 由 `blockers.is_empty()` 决定，API 层将其映射为：

- `complete == true` → `"coverage": "COMPLETE"`
- `complete == false` → `"coverage": "INCOMPLETE"`

**重要约束**：API 层始终返回 `"all_safe_claim_permitted": false`，即"有追溯 ≠ 安全"。即便 coverage 为 COMPLETE，也绝不能对外宣称一切安全。

**章节来源**
- [genealogy.rs:560-648](file://crates/qms-kernel/src/genealogy.rs#L560-L648)
- [genealogy.rs（API）:110-180](file://crates/qms-api/src/routes/genealogy.rs#L110-L180)

### Blockers 逐一说明

`GenealogyBlocker` 是追溯结果的"风险清单"，每个变体都有稳定的错误码与人类可读消息。

| 变体 | 错误码 | 触发条件 | 关键字段 |
| --- | --- | --- | --- |
| `RootUnknown` | GENEALOGY_ROOT_UNKNOWN | 根 `NodeKey` 在 batches 表中不存在 | `node` |
| `LotUnknown` | GENEALOGY_LOT_UNKNOWN | 被某条边引用但从未登记 | `node` |
| `SourceMissing` | GENEALOGY_SOURCE_MISSING | backward 追溯遇到无入边且 `supplier_lot_ref` 为空 | `node` |
| `ExpiredInput` | GENEALOGY_EXPIRED_INPUT | 源批次的 `expiry_at < edge.occurred_at` | `node`, `expiry_at`, `consumed_at` |
| `UnitUnknown` | GENEALOGY_UNIT_UNKNOWN | `edge.unit` 不在已知质量/体积表内 | `node`, `unit` |
| `UnitIncompatible` | GENEALOGY_UNIT_INCOMPATIBLE | 同一节点的入边/出边量纲不同（g 混 m³）或基础单位不一致 | `node`, `unit`, `other_unit` |
| `MaterialVersionMissing` | GENEALOGY_MATERIAL_VERSION_MISSING | 批次未同时声明 `material_ref` 与 `material_version` | `node` |
| `MaterialVersionMismatch` | GENEALOGY_MATERIAL_VERSION_MISMATCH | 同种材料却存在不同版本且发生 split/mix | `node`, `other`, `material_ref`, `material_version`, `other_material_version` |
| `QuantityNotConserved` | GENEALOGY_QUANTITY_NOT_CONSERVED | 累计出 > 累计入（允许 `1e-9 * max(|in|,1)` 浮点容差） | `node`, `base_unit`, `charged_in`, `charged_out` |
| `DownstreamUnknown` | GENEALOGY_DOWNSTREAM_UNKNOWN | forward 追溯遇到非 FINISHED 且无出边 | `node` |

```mermaid
stateDiagram-v2
    [*] --> Unknown : "根不在表中"
    Unknown --> Registered : "lot 已登记"
    Unknown --> Unregistered : "lot 未登记"
    Registered --> DeclaresMaterial : "material_ref/version 非空"
    Registered --> MissingMaterial : "material 或 version 缺失"
    Unregistered --> MissingMaterial
    MissingMaterial --> Traversing : "继续遍历"
    DeclaresMaterial --> Traversing : "继续遍历"
    Traversing --> Covered : "无 blocker"
    Traversing --> Blocked : "出现任一 blocker"
    Covered --> END
    Blocked --> END
```

**图示来源**
- [genealogy.rs:150-220](file://crates/qms-kernel/src/genealogy.rs#L150-L220)
- [genealogy.rs:500-560](file://crates/qms-kernel/src/genealogy.rs#L500-L560)

**章节来源**
- [genealogy.rs:150-220](file://crates/qms-kernel/src/genealogy.rs#L150-L220)

### convert_units 单位换算

可换算单位分为两组，**质量与体积永远不互相换算**：

- 质量：mg(0.001)、g(1.0)、kg(1000)、t(1000000)，基准单位为 `g`
- 体积：mL(1.0)、L(1000)、m³(1000000)，基准单位为 `mL`

`convert_units(value, from, to)` 先查 factor 表得到 `(factor, base)`，若两组基准单位不一致则返回 `None`，调用方必须 fail closed（拒绝合并/视为阻断）。这保证了"千克不能直接当作升来比"。

### parse_utc 时区约束

`parse_utc(text)` 只接受 RFC 3339 字符串（带显式时区偏移），随后 `.with_timezone(&Utc)` 全部归一到 UTC。**裸本地时间一律被拒绝**。API 层通过 `timestamp(payload, name, required)` 复用此逻辑，并在失败时返回错误码 `GENEALOGY_TIMEZONE_REQUIRED`，提示必须包含时区偏移。

**章节来源**
- [genealogy.rs:235-275](file://crates/qms-kernel/src/genealogy.rs#L235-L275)
- [genealogy.rs（API）:310-345](file://crates/qms-api/src/routes/genealogy.rs#L310-L345)

### 追踪断链检查（check_edge / normalized_flow / check_conservation）

每条边在被纳入追溯前都会经过三项校验：

1. **`check_edge`**：检测 `LotUnknown`、`UnitUnknown`、`ExpiredInput`，以及同种材料版本不匹配导致的 `MaterialVersionMismatch`。后者是实现"同种材料的两个版本不得合并进同一批"的关键硬约束。
2. **`normalized_flow`**：对一侧的所有边做 `factor(unit)` 换算汇总。遇到未知单位则跳过该边并置 `reportable=false`；遇到基础单位不一致则记录 `UnitIncompatible` 并令该侧不可输出。
3. **`check_conservation`**：仅当输入、输出两侧都可归一化时比较。单位不同时记 `UnitIncompatible`；否则以 `1e-9 * max(|in|, 1)` 为容差，超出即记 `QuantityNotConserved`。

```mermaid
flowchart TD
    In(["check_edge(lots, edge, blockers)"]) --> FindBoth["查找 from/to 的 Lot"]
    FindBoth --> FromEmpty{"from 为空?"}
    FromEmpty -->|是| Bl1["push LotUnknown(from)"]
    FromEmpty -->|否| ToEmpty{"to 为空?"}
    ToEmpty -->|是| Bl2["push LotUnknown(to)"]
    ToEmpty -->|否| UnitOk{"factor(unit) 有效?"}
    Bl1 --> UnitOk
    Bl2 --> UnitOk
    UnitOk -->|否| Bl3["push UnitUnknown"]
    UnitOk -->|是| Expire{"expiry_at < occurred_at?"}
    Bl3 --> Expire
    Expire -->|是| Bl4["push ExpiredInput"]
    Expire -->|否| BothReg{"from/to 均已注册?"}
    Bl4 --> BothReg
    BothReg -->|是| VerMatch{"material_ref 相同但 version 不同?"}
    VerMatch -->|是| Bl5["push MaterialVersionMismatch"]
    VerMatch -->|否| Out(["结束"])
```

**图示来源**
- [genealogy.rs:430-505](file://crates/qms-kernel/src/genealogy.rs#L430-L505)
- [genealogy.rs:380-430](file://crates/qms-kernel/src/genealogy.rs#L380-L430)

**章节来源**
- [genealogy.rs:380-505](file://crates/qms-kernel/src/genealogy.rs#L380-L505)

### API 端点与请求/响应模型

API 路由在模块中注册，并通过 `ReqCtx` 注入租户与 Actor 上下文。

| 端点 | 方法 | 动作授权 | 参数 |
| --- | --- | --- | --- |
| `/api/v1/genealogy/lots` | POST | `RecordSourceFact` on `GENEALOGY_LOT` | `site_id`、`source_system`、`lot_key`、`lot_ref`、`lot_kind`、`material_ref`、`material_version`、`supplier_lot_ref`(可选)、`expiry_at`(可选) |
| `/api/v1/genealogy/tracing` | GET | `Read` on `GENEALOGY_LOT` | `site_id`、`source_system`、`lot_key`（必需）、`direction`（BACKWARD/FORWARD） |

- **`trace_query`** 要求三个关键字段非空，否则返回验证错误；`lot_key` 是当前唯一寻址键，`lot_ref` 不参与鉴权。
- **写路径**：先 `assert_source_system_allowed(ctx.actor(), &source_system)`，再 `lot_exists` 查重。命中冲突时返回 `CONFLICT` + `GENEALOGY_LOT_EXISTS`，详情含 `site_id/source_system/lot_key`。支持 dry-run（不落地）。
- **读路径**：`begin_tenant` 后一次性装载该租户的 `lots` 与 `edges`，commit 后再交给内核计算，避免长事务。

**章节来源**
- [genealogy.rs（API）:201-450](file://crates/qms-api/src/routes/genealogy.rs#L201-L450)
- [mod.rs（路由注册）:1-20](file://crates/qms-api/src/routes/mod.rs#L1-L20)

### blocker_json / flow_json / trace_json 序列化约定

- **`blocker_json`**：固定包含 `code` 与 `message` 两个字段；然后根据具体变体附加 `node`（全部）、`other`（仅 `MaterialVersionMismatch`）、`expiry_at/consumed_at`（仅 `ExpiredInput`）、`unit/other_unit`（`UnitUnknown`/`UnitIncompatible`）、`base_unit/charged_in/charged_out`（`QuantityNotConserved`）。
- **`flow_json`**：`node` + `base_unit` + `quantity` + `edge_count`。
- **`trace_json`**：顶层包含 `direction`（FORWARD/BACKWARD）、`root`、`complete`、`coverage`（COMPLETE/INCOMPLETE）、`all_safe_claim_permitted`（恒为 `false`）、`nodes`、`edges`、`inputs`、`outputs`、`blockers`、`ambiguous_lot_refs`。

特别注意：`trace_json` 会过滤 `ambiguous_lot_refs`，**只保留本次追溯中真正出现的批次号**。因为"同名批号出现在多处"会在报告中显式暴露，避免调用方拿批次号作为唯一键时静默合并两个物理批。

```mermaid
erDiagram
    TRACE_RESULT {
        string direction
        object root
        boolean complete
        string coverage
        boolean all_safe_claim_permitted
        array nodes
        array edges
        array inputs
        array outputs
        array blockers
        array ambiguous_lot_refs
    }
    BLOCKER {
        string code
        string message
        object node
        object other
        datetime expiry_at
        datetime consumed_at
        string unit
        string other_unit
        string base_unit
        float charged_in
        float charged_out
    }
    NODE_REF {
        string site_id
        string source_system
        string lot_key
        string lot_ref
    }
    NORMALIZED_FLOW {
        object node
        string base_unit
        float quantity
        int edge_count
    }
    TRACE_RESULT ||--o{ BLOCKER : contains
    TRACE_RESULT ||--o{ NORMALIZED_FLOW : has_inputs_outputs
    BLOCKER }o--|| NODE_REF : references
    NORMALIZED_FLOW }o--|| NODE_REF : references
```

**图示来源**
- [genealogy.rs（API）:55-180](file://crates/qms-api/src/routes/genealogy.rs#L55-L180)

## 依赖关系分析

```mermaid
graph LR
    API["qms-api routes::genealogy"] --> Kernel["qms-kernel genealogy.rs"]
    Kernel --> Chrono["chrono DateTime<Utc>"]
    Kernel --> Serde["serde Serialize/Deserialize"]
    API --> SQLX["sqlx Row/QueryScalar"]
    API --> Axum["axum extract State/Query"]
    API --> UUID["uuid::Uuid"]
    API --> Common["routes::common<br/>authorize/dry_run/json_response"]
    Migration["migrations/*.sql"] --> Schema["最终 schema：<br/>tenants / genealogy_lots / genealogy_edges"]
    Schema --> Kernel
    Schema --> API
```

**图示来源**
- [genealogy.rs:1-20](file://crates/qms-kernel/src/genealogy.rs#L1-L20)
- [genealogy.rs（API）:1-30](file://crates/qms-api/src/routes/genealogy.rs#L1-L30)
- [genealogy.sql:1-60](file://migrations/20261205000010_genealogy.sql#L1-L60)

**章节来源**
- [genealogy.rs:1-648](file://crates/qms-kernel/src/genealogy.rs#L1-L648)
- [genealogy.rs（API）:1-676](file://crates/qms-api/src/routes/genealogy.rs#L1-L676)
- [genealogy.sql:1-60](file://migrations/20261205000010_genealogy.sql#L1-L60)

## 性能考量

- **索引设计**：`genealogy_edges_from_idx` 与 `to_idx` 均以 `(tenant_id, site_id, source_system, lot_key)` 开头，使得 `incoming`/`outgoing` 在按 `NodeKey` 筛选时的扫描范围很小。`genealogy_lots_identity_idx` 的额外性约束天然避免了全表比对。
- **单次装载批量计算**：API 层在一次事务中把该租户的全部 `lots` 与 `edges` 拉回内存后 commit，再用纯函数计算，避免在锁内反复查询数据库。
- **单位换算 O(1)**：`factor` 对固定长度的 `MASS`/`VOLUME` 数组做一次线性查找，规模恒定，不构成瓶颈。
- **浮点容差**：`check_conservation` 使用相对容差而非绝对阈值，对小批量的数值比较更稳定，避免误报。
- **BFS 去重**：`seen: BTreeSet<NodeKey>` 保证每个节点只处理一次，时间复杂度约为 O(V+E)。

**章节来源**
- [genealogy.rs:235-275](file://crates/qms-kernel/src/genealogy.rs#L235-L275)
- [genealogy.rs:505-560](file://crates/qms-kernel/src/genealogy.rs#L505-L560)

## 故障排查指南

本节汇总最常见的"追溯断链"场景及其定位方法。

| 现象 | 最可能原因 | 排查步骤 |
| --- | --- | --- |
| 追溯返回 `coverage: INCOMPLETE` 且 `blockers` 非空 | 上游缺记录 / 单位异常 / 数量不守恒等 | 读取 `blockers[].code` 与 `message`，对照下表逐条定位 |
| `RootUnknown` | 传入的 `site_id/source_system/lot_key` 组合在 `genealogy_lots` 中不存在 | 用相同三元组执行一次 `lot_exists` 查询确认 |
| `LotUnknown` | 某条边的 `from`/`to` 未登记为批次 | 用 `genealogy_edges_from_idx` 检索该边的两端 `NodeKey` |
| `SourceMissing` | backward 追溯到无入边的节点，且 `supplier_lot_ref` 为空 | 检查该 `Lot` 是否为 `Raw` 且录入了供应商批号 |
| `UnitUnknown` | 边的 `unit` 不在 mg/g/kg/t 或 mL/L/m³ 之内 | 修正导入数据的单位写法 |
| `UnitIncompatible` | 同节点入边与出边的基础量纲不同，或两侧基础单位不一致 | 检查是否存在"g 边"与"m³ 边"共存 |
| `QuantityNotConserved` | 累计出量 > 累计入量（超出容差） | 核对同一批次所有出边与入边的汇总 |
| `ExpiredInput` | 源批次在发生时刻已过保质期 | 确认 `expiry_at` 与 `occurred_at` 的真实取值 |
| `MaterialVersionMissing` | 批次未同时声明 material + version | 补齐 `material_ref` 与 `material_version` |
| `MaterialVersionMismatch` | 同材料的不同版本被 mix/split 到同一批 | **这是硬约束**：不允许同一材料两个版本合并；需在同一版本下重新组织流程 |
| `DownstreamUnknown` | forward 追溯到非 FINISHED 且无出边的节点 | 补全下游边，或将中间件改为 `FINISHED` 表示收尾 |

此外，`ambiguous_lot_refs` 非空本身就是一个明确信号：**同一个批次号在当前追溯范围内对应多个物理批**，应改用 `lot_key` 而非 `lot_ref` 作为唯一键。

**章节来源**
- [genealogy.rs:150-220](file://crates/qms-kernel/src/genealogy.rs#L150-L220)
- [genealogy.rs:380-505](file://crates/qms-kernel/src/genealogy.rs#L380-L505)
- [genealogy.rs（API）:110-180](file://crates/qms-api/src/routes/genealogy.rs#L110-L180)

## 结论

基因链能力的核心设计要点可以归纳为五点：

1. **身份与标签分离**：`NodeKey`（工厂+来源系统+lot_key）是身份，`lot_ref` 仅是标签，从而保证同一批号在跨工厂、跨来源系统时永不静默合并。
2. **追加式事实表 + RLS**：两张表是租户视角的事实，行级安全策略由 `tenant_id` 强制隔离。
3. **可审计的阻断清单**：`GenealogyBlocker` 以稳定错误码与文案揭示每一处不完整性，`coverage` 与 `all_safe_claim_permitted=false` 共同保证"追溯≠安全"的语义。
4. **单位与时区硬约束**：`convert_units` 禁止质量/体积混算，`parse_utc` 拒绝裸本地时间。
5. **与统一批次语义、版本无关变更协同**：`lot_key` 取代 `lot_ref` 成为身份列，使追溯与上游数据契约的 `version_scheme` 形成一致的"版本无关"变更可见性基础。

**章节来源**
- [genealogy.rs:1-20](file://crates/qms-kernel/src/genealogy.rs#L1-L20)
- [unified_lot_semantics.sql:1-10](file://migrations/20261206000022_unified_lot_semantics.sql#L1-L10)
- [versionless_source_change_identification.sql:1-10](file://migrations/20261206000025_versionless_source_change_identification.sql#L1-L10)

## 附录

### 同一批号不得合并的业务含义

- 两厂共用 `BATCH-001`：`site_id` 不同 → 两条 `genealogy_lots`，互不影响。
- 两来源系统各自 `lot_key=BATCH-001`：`source_system` 不同 → 两条记录。
- 同一来源系统两次 `lot_key=BATCH-001`：`UNIQUE` 索引拦截 → 写操作返回 `GENEALOGY_LOT_EXISTS`。

### 与统一批次语义的关系

`unified_lot_semantics` 迁移把旧 `lot_ref` 身份提升为 `lot_key` 并新增 `material_ref`/`material_version` 列，同时把旧 ID 索引替换为 `(tenant_id, site_id, source_system, lot_key)`。这意味着**历史遗留的"无 material 批次"会被 `MaterialVersionMissing` 阻断，直到被重新登记**——这是一种向前兼容的"软错误"推进方式。

### 与版本无关变更标识的关系

`versionless_source_change_identification` 引入 `change_scheme ∈ {SOURCE_VERSION, PAYLOAD_DIGEST}` 与 `change_key`，使来自"无版本系统"的数据也能被幂等地识别与去重。这与基因链的 `lot_key` 语义一致：**变化的唯一标识来自来源系统自身（版本或载荷摘要）**，平台绝不伪造版本号，因此追溯链上每一跳都可以可靠地溯源到底。