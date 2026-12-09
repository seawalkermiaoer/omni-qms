# Hold/Release 与处置批准 API

<cite>
**本文档引用的文件**
- [retention.rs（路由）](file://crates/qms-api/src/routes/retention.rs)
- [retention.rs（内核评估）](file://crates/qms-kernel/src/retention.rs)
- [error.rs（错误定义）](file://crates/qms-api/src/error.rs)
- [mod.rs（路由模块注册）](file://crates/qms-api/src/routes/mod.rs)
- [20261205000008_retention.sql（数据表迁移）](file://migrations/20261205000008_retention.sql)
- [retention.rs（集成测试）](file://crates/qms-api/tests/retention.rs)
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

## 引言

本文件聚焦保留（Retention）生命周期中的两个关键阶段：**Hold 的放置与释放**，以及**处置（Disposal）批准**。这套能力的核心价值在于：在符合法规的前提下，允许合规人员将一份记录标记为"可以处置"，但整个过程**从不删除任何证据**——记录本身、记录的修订版本、签名链和审计链都保持原样，因此处置批准本质上是一个"合规审计标记"操作。

系统内涉及三个 HTTP 端点：

- `POST /api/v1/retention/holds`：在一条记录上放置 Hold（法律保全或调查锁定）。
- `POST /api/v1/retention/holds/{id}/release`：释放指定 Hold。
- `POST /api/v1/retention/disposals`：批准对一条记录的处置。

## 项目结构

这三个端点的实现分布在 Rust 后端（Axum + SQLx）中，由三个主要模块协作完成：

```mermaid
graph TB
    subgraph "API 层（Axum 路由）"
        ROUTE["routes/retention.rs<br/>place_hold / release_hold / approve_disposal"]
    end

    subgraph "鉴权与校验层"
        AUTH["authorize / Action::ConfigureRetention / Action::ApproveDisposal"]
        PARSE["parse_body / req_str / req_uuid / dry_run"]
    end

    subgraph "业务规则内核"
        EVALUATE["kernel retention.rs<br/>evaluate() / RecordFacts / RetentionDecision"]
        BLOCKER["RetentionBlocker / AppliedRule"]
    end

    subgraph "数据访问层"
        LOAD_FACTS["load_facts / load_rules / active_holds"]
        DB["SQL: retention_rules / retention_holds / retention_disposals"]
        AUDIT["append_audit / AuditParams"]
    end

    ROUTE --> AUTH
    ROUTE --> PARSE
    ROUTE --> LOAD_FACTS
    ROUTE --> EVALUATE
    ROUTE --> AUDIT
    LOAD_FACTS --> DB
    EVALUATE --> LOAD_FACTS
    EVALUATE --> BLOCKER
    AUDIT --> DB
```

**图表来源**
- [retention.rs（路由）:40-80](file://crates/qms-api/src/routes/retention.rs#L40-L80)
- [retention.rs（内核评估）:1-40](file://crates/qms-kernel/src/retention.rs#L1-L40)
- [20261205000008_retention.sql:1-87](file://migrations/20261205000008_retention.sql#L1-L87)

整体调用链路为：**请求进入 → 解析请求体 → 鉴权 → 开启租户事务 → 加载事实与规则 → 执行评估 → 写入持久化 → 追加审计事件 → 提交事务 → 返回 JSON**。

**节引用来源**
- [retention.rs（路由）:1-40](file://crates/qms-api/src/routes/retention.rs#L1-L40)
- [mod.rs（路由模块注册）:25](file://crates/qms-api/src/routes/mod.rs#L25)

## 核心组件

### 数据结构

| 名称 | 说明 | 关键属性 |
| --- | --- | --- |
| `RecordFacts` | 一次评估所依据的记录事实快照 | `record_category`、`product_ref`、`entity_ref`、`recorded_at`、`shelf_life_end`、`legal_hold`、`investigation_open` |
| `RetentionDecision` | 评估结果 | `retain_until`、`disposable`、`blockers`、`applied_rules` |
| `RetentionBlocker` | 阻塞原因枚举 | `NoApplicableRule`、`RecordCategoryUnknown`、`RuleInvalid`、`ShelfLifeUnknown`、`LegalHold`、`InvestigationOpen`、`RetentionNotElapsed` |
| `AppliedRule` | 已应用的规则及其截止时间 | `regulation_ref`、`version`、`retain_until` |
| `hold_json` | 释放后的 hold 行 | `id`、`object_type`、`object_id`、`hold_kind`、`reason`、`placed_by_actor_id`、`placed_at`、`released_at`、`released_by_actor_id`、`release_reason` |
| `disposal_json` | 批准的处置行 | `id`、`object_type`、`object_id`、`reason`、`retain_until`、`applied_rules`、`approved_by_actor_id`、`approved_at` |

**节引用来源**
- [retention.rs（内核评估）:55-110](file://crates/qms-kernel/src/retention.rs#L55-L110)
- [retention.rs（路由）:40-72](file://crates/qms-api/src/routes/retention.rs#L40-L72)

## 架构总览

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Route as "routes/retention.rs"
    participant Auth as "AuthorizeExt"
    participant Tx as "Tx（租户事务）"
    participant Kernel as "kernel::retention"
    participant DB as "PostgreSQL"
    participant Audit as "append_audit"

    Client->>Route: POST /api/v1/retention/disposals
    Route->>Route: parse_body()
    Route->>Auth: authorize(Action::ApproveDisposal)
    Auth-->>Route: 通过
    Route->>Tx: begin_tenant(tenant_id)
    Route->>Kernel: evaluate_object(tx, tenant_id, object_type, object_id, now)
    Kernel->>DB: 查询 object_records / source_records 获取 facts
    DB-->>Kernel: payload、recorded_at
    Kernel->>DB: 查询 retention_rules（同租户）
    DB-->>Kernel: rules
    Kernel->>Kernel: evaluate(rules, facts, now)
    Kernel-->>Route: Evaluation { facts, decision }
    alt disposable == false
        Route-->>Client: 409 RETENTION_DISPOSAL_BLOCKED
    else disposable 且 retain_until 存在
        Route->>DB: INSERT retention_disposals RETURNING *
        DB-->>Route: disposal row
        Route->>Audit: append_audit(RETENTION_DISPOSAL_APPROVED)
        Audit->>DB: 写入审计事件
        DB-->>Audit: ok
        Route->>Tx: commit()
        Route-->>Client: 201 disposal_json
    end
```

**图表来源**
- [retention.rs（路由）:600-766](file://crates/qms-api/src/routes/retention.rs#L600-L766)
- [retention.rs（内核评估）:220-270](file://crates/qms-kernel/src/retention.rs#L220-L270)

## 详细组件分析

### `POST /api/v1/retention/holds` —— 放置 Hold

该端点在一条记录上放置一个 Hold。Hold 类型只能是 `'LEGAL_HOLD'` 或 `'INVESTIGATION'`，其他值直接返回验证错误。

**权限要求**：`Action::ConfigureRetention`，资源类型为传入的 `object_type`，附带 `object_id`。

**执行流程**：

1. `parse_body(&body)` 解析请求体为 JSON。
2. 调用 `ctx.authorize(&state, Action::ConfigureRetention, Some(&object_type), Some(object_id))` 进行鉴权。
3. 读取 `hold_kind`；若既不是 `'LEGAL_HOLD'` 也不是 `'INVESTIGATION'`，返回 `ApiError::validation("`hold_kind` must be LEGAL_HOLD or INVESTIGATION")`，即 **422 UNPROCESSABLE_ENTITY**（错误码 `VALIDATION_FAILED`）。
4. 读取 `reason`。
5. 判断是否干运行：`let is_dry_run = dry_run(&payload);`
6. 开启租户事务：`begin_tenant(state.pool(), ctx.tenant_id())`。
7. 调用 `load_facts(&mut tx, ctx.tenant_id(), &object_type, object_id)`。该方法内部会按 `object_type` 分支查询对应的表，不存在则返回 `RETENTION_OBJECT_NOT_FOUND`（404）。同时还会检查是否存在未释放的 `LEGAL_HOLD` 与 `INVESTIGATION` hold，以填充 `legal_hold` / `investigation_open` 字段。
8. 生成 v4 UUID 作为 `hold_id`。
9. 执行 `INSERT INTO retention_holds (...) VALUES (...) RETURNING *`，写入 `held_by_actor_id` 等字段。
10. 如果 `is_dry_run` 为真，回滚事务并在响应中追加 `"dry_run": true`。
11. 否则调用 `append_audit(...)`，事件名为 `RETENTION_HOLD_PLACED`，audit object 类型为传入的 `object_type`，并携带 `retention_hold_id`、`object_type`、`object_id`、`hold_kind`、`reason`。
12. 提交事务，返回 `StatusCode::CREATED` 与 `hold_json`。

**hold_json 响应结构**：`id`、`object_type`、`object_id`、`hold_kind`、`reason`、`placed_by_actor_id`、`placed_at`、`released_at=NULL`、`released_by_actor_id=NULL`、`release_reason=NULL`。

```mermaid
flowchart TD
    Start(["POST /api/v1/retention/holds"]) --> Parse["parse_body()"]
    Parse --> Auth["authorize(Action::ConfigureRetention)"]
    Auth --> ReadKind{"hold_kind 合法?"}
    ReadKind -->|否| ValidErr["422 VALIDATION_FAILED<br/>`hold_kind` must be LEGAL_HOLD or INVESTIGATION"]
    ReadKind -->|是| DryRun{"dry_run ?"}
    DryRun --> Begin["begin_tenant()"]
    Begin --> LoadFacts["load_facts(tenant_id, object_type, object_id)"]
    LoadFacts --> Exists{"记录在当前 tenant 存在?"}
    Exists -->|否| NotFound["404 RETENTION_OBJECT_NOT_FOUND"]
    Exists -->|是| Insert["INSERT retention_holds RETURNING *"]
    Insert --> IsDry{"is_dry_run ?"}
    IsDry -->|是| RollPreview["rollback 并附加 dry_run=true"]
    IsDry -->|否| Audit["append_audit(RETENTION_HOLD_PLACED)"]
    Audit --> Commit["commit()"]
    RollPreview --> ReturnPreview["200 preview JSON"]
    Commit --> ReturnCreated["201 hold_json"]
```

**节引用来源**
- [retention.rs（路由）:446-560](file://crates/qms-api/src/routes/retention.rs#L446-L560)
- [retention.rs（路由）:90-235](file://crates/qms-api/src/routes/retention.rs#L90-L235)

---

### `POST /api/v1/retention/holds/{id}/release` —— 释放 Hold

该端点释放一个已有的 Hold。`hold_id` 来自 URL 路径段。

**权限要求**：`Action::ConfigureRetention`，资源类型固定为 `"RETENTION_HOLD"`，附带 `hold_id`。

**执行流程**：

1. `parse_body(&body)` 解析请求体。
2. `parse_uuid(&id, "id")` 将路径段解析为 UUID 得到 `hold_id`。
3. `ctx.authorize(&state, Action::ConfigureRetention, Some("RETENTION_HOLD"), Some(hold_id))` 鉴权。
4. 读取 `reason`，判断 `dry_run`。
5. 开启租户事务后执行 `SELECT * FROM retention_holds WHERE tenant_id=$1 AND id=$2 FOR UPDATE`，对同一行做**悲观锁**串行化。
6. 找不到记录返回 `RETENTION_HOLD_NOT_FOUND`（404），消息为 `"the hold does not exist in this tenant"`。
7. 若 `released_at` 已有值，则回滚事务并返回 `RETENTION_HOLD_ALREADY_RELEASED`（409），消息为 `"a released hold can never be released again"`。
8. 执行 `UPDATE retention_holds SET released_at=now(), released_by_actor_id=$3, release_reason=$4 WHERE tenant_id=$1 AND id=$2 RETURNING *`。
9. 如果 `is_dry_run` 为真，回滚事务并返回带 `"dry_run": true` 的 preview。
10. 否则调用 `append_audit(...)`，事件名为 `RETENTION_HOLD_RELEASED`，audit object 类型为 `"RETENTION_HOLD"`，字段包含 `retention_hold_id`、`object_type`、`object_id`、`hold_kind`、`reason`。
11. 提交事务，返回 `StatusCode::OK` 与更新后的 hold 行。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Route as "release_hold"
    participant TX as "Tx（租户事务）"
    participant DB as "PostgreSQL"

    Client->>Route: POST .../holds/{id}/release {reason}
    Route->>Route: parse_body() / parse_uuid()
    Route->>Route: authorize(Action::ConfigureRetention, "RETENTION_HOLD", id)
    Route->>TX: begin_tenant()
    Route->>DB: SELECT * FROM retention_holds WHERE tenant_id=$1 AND id=$2 FOR UPDATE
    DB-->>Route: row（悲观锁定）
    alt 未找到
        Route->>TX: rollback()
        Route-->>Client: 404 RETENTION_HOLD_NOT_FOUND
    else released_at 非空
        Route->>TX: rollback()
        Route-->>Client: 409 RETENTION_HOLD_ALREADY_RELEASED
    else 可释放
        Route->>DB: UPDATE ... SET released_at=now(), released_by_actor_id=$3, release_reason=$4 RETURNING *
        DB-->>Route: updated row
        opt dry_run 为真
            Route->>TX: rollback()
            Route-->>Client: 200 preview + dry_run
        else
            Route->>DB: append_audit(RETENTION_HOLD_RELEASED)
            Route->>TX: commit()
            Route-->>Client: 200 updated hold_json
        end
    end
```

**图表来源**
- [retention.rs（路由）:562-630](file://crates/qms-api/src/routes/retention.rs#L562-L630)

**节引用来源**
- [retention.rs（路由）:562-630](file://crates/qms-api/src/routes/retention.rs#L562-L630)

---

### `POST /api/v1/retention/disposals` —— 处置批准

该端点批准对一条记录的处置。**重要语义**：处置批准只是记录审批，**从不删除证据**。记录、修订、签名与审计链均保持原样，该操作本质是合规审计标记。

**权限要求**：`Action::ApproveDisposal`，资源类型为传入的 `object_type`，附带 `object_id`。

**执行流程**：

1. `parse_body(&body)` 解析请求体，读取 `object_type`、`object_id`、`reason`。
2. `ctx.authorize(&state, Action::ApproveDisposal, Some(&object_type), Some(object_id))` 鉴权。
3. 判断 `dry_run`。
4. 开启租户事务后调用 `evaluate_object(&mut tx, tenant_id, &object_type, &object_id, Utc::now())`，其中会调用 `load_facts`、`load_rules` 并最终调用内核的 `evaluate()`。
5. 若 `evaluation.decision.disposable == false`，收集所有 `blockers`（每个 blocker 以 `{ code, message }` 组成数组），回滚事务并返回 `RETENTION_DISPOSAL_BLOCKED`（409），详情为 `{ "blockers": [...] }`。
6. **防御性检查**：即使 `disposable` 为真，若 `retain_until` 仍为 None，同样返回 `RETENTION_DISPOSAL_BLOCKED`（409）。这是针对内核边界情况的额外保护。
7. 序列化 `applied_rules`：`serde_json::to_value(&evaluation.decision.applied_rules).unwrap_or_else(|_| json!([]))`，序列化失败时降级为空数组 `[]`。
8. 若 `is_dry_run` 为真，回滚事务并返回预览（含 `object_type`、`object_id`、`reason`、`retain_until`、`applied_rules`、`dry_run`）。
9. 否则生成 `disposal_id`（v4 UUID），执行 `INSERT INTO retention_disposals (...) VALUES (...) RETURNING *`，写入 `reason`、`retain_until`、`applied_rules`、`approved_by_actor_id`。
10. 调用 `append_audit(...)`，事件名为 `RETENTION_DISPOSAL_APPROVED`，audit object 类型为传入的 `object_type`，字段含 `retention_disposal_id`、`object_type`、`object_id`、`reason`、`retain_until`、`applied_rules`。
11. 提交事务，返回 `StatusCode::CREATED` 与 `disposal_json`。

```mermaid
flowchart TD
    Start(["POST /api/v1/retention/disposals"]) --> Parse["parse_body()<br/>读取 object_type / object_id / reason"]
    Parse --> Auth["authorize(Action::ApproveDisposal)"]
    Auth --> Begin["begin_tenant()"]
    Begin --> Eval["evaluate_object(now)"]
    Eval --> Decision{"decision.disposable ?"}
    Decision -->|否| Collect["收集 blockers[code/message]"]
    Collect --> Block["409 RETENTION_DISPOSAL_BLOCKED<br/>details.blockers"]
    Decision -->|是| HasUntil{"retain_until 存在?"}
    HasUntil -->|否| BlockDef["409 RETENTION_DISPOSAL_BLOCKED<br/>防御性检查"]
    HasUntil -->|是| Serial["序列化 applied_rules<br/>失败降级为 []"]
    Serial --> Dry{"dry_run ?"}
    Dry -->|是| Preview["200 preview (dry_run=true)"]
    Dry -->|否| Insert["INSERT retention_disposals RETURNING *"]
    Insert --> Audit["append_audit(RETENTION_DISPOSAL_APPROVED)"]
    Audit --> Commit["commit()"]
    Commit --> Created["201 disposal_json"]
```

**节引用来源**
- [retention.rs（路由）:632-766](file://crates/qms-api/src/routes/retention.rs#L632-L766)
- [retention.rs（内核评估）:220-270](file://crates/qms-kernel/src/retention.rs#L220-L270)

---

### 并发与一致性说明

- **`hold/{id}/release` 使用 `FOR UPDATE` 串行化重复释放**：`SELECT ... FOR UPDATE` 在同租户事务中对同一行加行级锁，使得并发释放请求被串行排队，从而确保 `released_at` 判空逻辑不会被两条并发请求同时绕过。这解释了为何重复释放必定返回 `RETENTION_HOLD_ALREADY_RELEASED`（409）。
- **`approve_disposal` 的一致性保证**：虽然该端点没有显式 `SELECT FOR UPDATE`，但其一致性边界建立在**事务 + 内核 `evaluate` 快照**之上——评估在同一事务内读取 `retention_rules`、`object_records`/`source_records` 和 `retention_holds` 的状态，这些状态在该事务内不可被其他并发事务修改（除非提交）。此外，`applied_rules` 被序列化为 JSONB 存入 `retention_disposals`，具备唯一性并可审计追溯，用于事后证明"基于哪一版规则、在哪一刻判定可以处置"。
- **释放后重新评估的行为**：`load_facts` 中会通过 `EXISTS` 子句检查当前租户下是否存在 `released_at IS NULL AND hold_kind IN ('LEGAL_HOLD','INVESTIGATION')` 的记录。因此释放之后再次评估（或在 `evaluate_object_endpoint` 中查询 `active_holds`）将不再把该 hold 视为阻塞条件。

**节引用来源**
- [retention.rs（路由）:568-600](file://crates/qms-api/src/routes/retention.rs#L568-L600)
- [retention.rs（路由）:200-235](file://crates/qms-api/src/routes/retention.rs#L200-L235)
- [retention.rs（路由）:237-260](file://crates/qms-api/src/routes/retention.rs#L237-L260)

## 依赖关系分析

```mermaid
graph LR
    subgraph "HTTP 路由"
        A["place_hold"]
        B["release_hold"]
        C["approve_disposal"]
    end

    subgraph "共享辅助函数"
        L["load_facts"]
        R["load_rules"]
        H["hold_json"]
        D["disposal_json"]
        Eo["evaluate_object"]
        Bl["blocker_json"]
    end

    subgraph "内核层"
        K["kernel::retention::evaluate"]
        RB["RetentionBlocker"]
    end

    subgraph "基础设施"
        ERR["ApiError"]
        AUD["append_audit"]
        AUTH["AuthorizeExt"]
    end

    A --> L
    A --> H
    A --> AUTH
    A --> AUD
    B --> H
    B --> AUTH
    B --> AUD
    C --> Eo
    C --> D
    C --> Bl
    C --> AUTH
    C --> AUD
    Eo --> L
    Eo --> R
    L --> K
    R --> K
    Bl --> RB
    A --> ERR
    B --> ERR
    C --> ERR
```

**图表来源**
- [retention.rs（路由）:1-40](file://crates/qms-api/src/routes/retention.rs#L1-L40)
- [retention.rs（路由）:446-766](file://crates/qms-api/src/routes/retention.rs#L446-L766)

**节引用来源**
- [retention.rs（路由）:1-40](file://crates/qms-api/src/routes/retention.rs#L1-L40)
- [mod.rs（路由模块注册）:25](file://crates/qms-api/src/routes/mod.rs#L25)

## 性能考量

- **单次事务内的多次 I/O**：`load_facts`、`load_rules`、`evaluate_object` 都在同一个租户事务内串行执行，避免了跨事务的数据不一致，代价是持有连接的时间略长。由于每次评估只涉及少量表的小查询，开销可控。
- **`hold/release` 的行级锁等待**：`FOR UPDATE` 在高频并发释放场景下可能导致排队等待。建议在上游做好幂等键处理，避免重试风暴。
- **`applied_rules` 序列化为 JSONB**：存储的是结构化规则的快照而非原始对象，避免了后续规则变更对历史审计的干扰，但也增加了写入时的序列化成本——通常很小。
- **索引利用**：迁移中为 `retention_holds(tenant_id, object_type, object_id)` 与 `retention_disposals(tenant_id, object_type, object_id)` 建立了索引，`hold/release` 与 `disposals` 的筛选查询可直接命中，无需全表扫描。

[本节提供通用指导，不直接分析具体代码文件]

## 故障排查指南

### 错误码与 HTTP 状态一览

| 错误码 | HTTP 状态 | 触发位置 | 说明 |
| --- | --- | --- | --- |
| `RETENTION_OBJECT_NOT_FOUND` | 404 | `load_facts` | 记录在当前 tenant 不存在（`object_records` 或 `source_records` 无匹配） |
| `RETENTION_OBJECT_TYPE_UNSUPPORTED` | 404 | `load_facts` | `object_type` 不在 `["OBJECT_RECORD", "SOURCE_RECORD"]` 内 |
| `RETENTION_HOLD_NOT_FOUND` | 404 | `release_hold` | `hold_id` 在当前 tenant 不存在 |
| `RETENTION_HOLD_ALREADY_RELEASED` | 409 | `release_hold` | `released_at` 已有值，重复释放 |
| `RETENTION_DISPOSAL_BLOCKED` | 409 | `approve_disposal` | 处置被阻塞 |
| `VALIDATION_FAILED` | 422 | `place_hold` | `hold_kind` 不为 `LEGAL_HOLD` 或 `INVESTIGATION` |

所有错误统一走 `ApiError`，渲染为 `{ code, message, details }` 信封，其中 `details` 在 `RETENTION_DISPOSAL_BLOCKED` 时会携带 `{ blockers: [...] }` 数组。

**节引用来源**
- [error.rs:1-121](file://crates/qms-api/src/error.rs#L1-L121)
- [retention.rs（路由）:446-766](file://crates/qms-api/src/routes/retention.rs#L446-L766)
- [retention.rs（集成测试）:124-338](file://crates/qms-api/tests/retention.rs#L124-L338)

### curl 示例

**示例一：放置 INVESTIGATION Hold**

请求体会包含 `object_type`、`object_id`、`hold_kind` 为 `INVESTIGATION` 以及 `reason`。成功返回 `201 CREATED` 与 `hold_json`；若 `hold_kind` 非法则返回 `422 VALIDATION_FAILED`。

**示例二：尝试重复释放**

先释放一次 hold 会成功；第二次释放会命中 `released_at` 判空逻辑，返回 `409 CONFLICT`，错误码 `RETENTION_HOLD_ALREADY_RELEASED`，消息为 `"a released hold can never be released again"`。

**示例三：一次成功的处置批准（展示 `retain_until` 与 `applied_rules`）**

请求体包含 `object_type`、`object_id`、`reason`。调用 `evaluate_object(..., Utc::now())` 通过后写入 `retention_disposals`，返回 `201 CREATED`，其中 `disposal_json` 包含 `retain_until`（由 `months_after_shelf_life` 或 `minimum_years` 计算得出）以及 `applied_rules`（序列化的内核决策规则列表）。若仍有 open hold 或未满足规则，则返回 `409 RETENTION_DISPOSAL_BLOCKED`，`details.blockers` 由各 block 的 `{ code, message }` 组成。

**节引用来源**
- [retention.rs（路由）:632-766](file://crates/qms-api/src/routes/retention.rs#L632-L766)
- [retention.rs（内核评估）:220-270](file://crates/qms-kernel/src/retention.rs#L220-L270)
- [retention.rs（集成测试）:184-338](file://crates/qms-api/tests/retention.rs#L184-L338)

## 结论

Hold/Release 与处置批准 API 围绕"**记录可被处置的前提是被充分评估且不违反任一条适用规则**"这一契约展开。`place_hold` 通过 `load_facts` 保证只对真实存在的记录放置 Hold，并产出标准化的 `hold_json`；`release_hold` 凭借 `FOR UPDATE` 串行化防止重复释放；`approve_disposal` 则以 `evaluate` 快照为依据做出判定，并通过 `RETENTION_DISPOSAL_APPROVED` 审计事件固化审批痕迹。三者共同构成了一条完整的、可审计、可追溯的保留生命周期闭环。

[本节为总结性内容，不直接分析具体代码文件]