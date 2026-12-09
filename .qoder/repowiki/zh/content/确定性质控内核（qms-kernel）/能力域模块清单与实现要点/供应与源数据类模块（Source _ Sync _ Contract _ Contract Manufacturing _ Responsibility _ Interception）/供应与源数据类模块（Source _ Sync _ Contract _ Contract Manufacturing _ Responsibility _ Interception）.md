# 供应与源数据类模块（Source / Sync / Contract / Contract Manufacturing / Responsibility / Interception）

<cite>
**本文档引用的文件**
- [source.rs](file://crates/qms-kernel/src/source.rs)
- [sync.rs](file://crates/qms-kernel/src/sync.rs)
- [contract.rs](file://crates/qms-kernel/src/contract.rs)
- [contract_manufacturing.rs](file://crates/qms-kernel/src/contract_manufacturing.rs)
- [responsibility.rs](file://crates/qms-kernel/src/responsibility.rs)
- [interception.rs](file://crates/qms-kernel/src/interception.rs)
- [change_identification.rs](file://crates/qms-kernel/src/change_identification.rs)
- [source.rs (API 路由)](file://crates/qms-api/src/routes/source.rs)
- [sync.rs (API 路由)](file://crates/qms-api/src/routes/sync.rs)
- [contract.rs (API 路由)](file://crates/qms-api/src/routes/contract.rs)
- [contract_manufacturing.rs (API 路由)](file://crates/qms-api/src/routes/contract_manufacturing.rs)
- [responsibility.rs (API 路由)](file://crates/qms-api/src/routes/responsibility.rs)
- [interception.rs (API 路由)](file://crates/qms-api/src/routes/interception.rs)
</cite>

## 目录
1. [引言](#引言)
2. [项目结构与模块边界](#项目结构与模块边界)
3. [核心数据结构](#核心数据结构)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考虑](#性能考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 引言

本专题文档围绕 qms-kernel 的“供应与源数据能力域”展开，覆盖 `source`、`sync`、`contract`、`contract_manufacturing`、`responsibility`、`interception` 六个子模块。该能力域负责把外部来源系统的业务事实（批次、检验、放行等原始记录）可靠地写入 QMS 事件溯源存储，并以版本化证据的方式保留更正与删除痕迹；同时承担对账断点推进、完整性契约与时效要求、责任归属判定，以及对外发货拦截承诺能力的评估。

这些模块不直接访问来源系统数据库，也不生成来源系统没有明确提供的版本号：当来源系统不提供版本时，租户必须在数据契约中声明变更识别方案（例如基于 payload 摘要）。这种“版本无关的 Source Change Identification”语义贯穿 ingest → correction → deletion 的全生命周期，是本模块族最重要的设计前提之一。

## 项目结构与模块边界

qms-kernel 中这六个模块是纯领域逻辑，API 路由层只做请求参数解析、鉴权、事务编排和序列化；真正的校验、对账、责任与拦截判断全部由 kernel 函数完成。

```mermaid
graph TB
    subgraph "API 路由层"
        R_SOURCE["routes/source.rs"]
        R_SYNC["routes/sync.rs"]
        R_CONTRACT["routes/contract.rs"]
        R_CM["routes/contract_manufacturing.rs"]
        R_RESP["routes/responsibility.rs"]
        R_INTERCEPT["routes/interception.rs"]
    end

    subgraph "内核领域层"
        K_SRC["source.rs"]
        K_SYNC["sync.rs"]
        K_CONTRACT["contract.rs"]
        K_CM["contract_manufacturing.rs"]
        K_RESP["responsibility.rs"]
        K_INTERCEPT["interception.rs"]
        K_CHANGE["change_identification.rs"]
    end

    subgraph "共享能力"
        K_CANONICAL["canonical.rs"]
        K_GATE["gate.rs"]
        K_OUTBOX["outbox.rs"]
        DB["PostgreSQL 数据表"]
    end

    R_SOURCE --> K_SRC
    R_SOURCE --> K_CHANGE
    R_SOURCE --> K_CANONICAL
    R_SOURCE --> K_GATE
    R_SYNC --> K_SYNC
    R_SYNC --> K_RESP
    R_CONTRACT --> K_CONTRACT
    R_CM --> K_CM
    R_RESP --> K_RESP
    R_INTERCEPT --> K_INTERCEPT
    K_SRC --> K_CHANGE
    K_SRC --> K_CANONICAL
    K_SYNC --> K_RESP
    K_CONTRACT --> K_CHANGE
    K_RESP --> K_SYNC
    K_CONTRACT --> K_RESP
    K_SRC --> DB
    K_SYNC --> DB
    K_CONTRACT --> DB
    K_CM --> DB
    K_RESP --> DB
    K_INTERCEPT --> DB
```

**图表来源**
- [source.rs (API 路由):1-60](file://crates/qms-api/src/routes/source.rs#L1-L60)
- [sync.rs (API 路由):1-40](file://crates/qms-api/src/routes/sync.rs#L1-L40)
- [contract.rs (API 路由):1-40](file://crates/qms-api/src/routes/contract.rs#L1-L40)
- [contract_manufacturing.rs (API 路由):1-45](file://crates/qms-api/src/routes/contract_manufacturing.rs#L1-L45)
- [responsibility.rs (API 路由):1-40](file://crates/qms-api/src/routes/responsibility.rs#L1-L40)
- [interception.rs (API 路由):1-45](file://crates/qms-api/src/routes/interception.rs#L1-L45)

| API 路由模块 | 对应内核模块 | 主要职责 |
| --- | --- | --- |
| `routes/source.rs` | `source.rs` + `change_identification.rs` | 源事实写入、更正、删除、幂等失败死信管理 |
| `routes/sync.rs` | `sync.rs` + `responsibility.rs` | 同步运行声明、对账、解释、断点推进、健康度 |
| `routes/contract.rs` | `contract.rs` | 数据契约登记、就绪性诊断 |
| `routes/contract_manufacturing.rs` | `contract_manufacturing.rs` | 委托制造协议、双方确认、法定报告义务、标签依据 |
| `routes/responsibility.rs` | `responsibility.rs` | 数据来源责任矩阵登记 |
| `routes/interception.rs` | `interception.rs` | 货源拦截能力登记与阻断承诺评估 |

**本节来源**
- [source.rs (API 路由):1-60](file://crates/qms-api/src/routes/source.rs#L1-L60)
- [sync.rs (API 路由):1-40](file://crates/qms-api/src/routes/sync.rs#L1-L40)
- [contract.rs (API 路由):1-40](file://crates/qms-api/src/routes/contract.rs#L1-L40)
- [contract_manufacturing.rs (API 路由):1-45](file://crates/qms-api/src/routes/contract_manufacturing.rs#L1-L45)
- [responsibility.rs (API 路由):1-40](file://crates/qms-api/src/routes/responsibility.rs#L1-L40)
- [interception.rs (API 路由):1-45](file://crates/qms-api/src/routes/interception.rs#L1-L45)

## 核心数据结构

### SourceFact：一条来自权威来源系统的事实

`SourceFact` 是 ingestion 的最小不可变单元。它携带 `source_system`、`source_record_id`、可选的 `source_version`、`site_id`、`occurred_at`、`ingested_at`、`unit`、可选的 `quantity`、payload、计算出的 `payload_hash` 以及 `sync_run_id`。关键字段为空时会返回 `MissingField`；`quantity` 不能为负数；`payload_hash` 必须与实际 payload 的计算结果一致，否则返回 `PayloadHashMismatch`。

**本节来源**
- [source.rs:20-38](file://crates/qms-kernel/src/source.rs#L20-L38)
- [source.rs:170-230](file://crates/qms-kernel/src/source.rs#L170-L230)

### CorrectionInput 与 DeletionInput：追加版本的更正与删除

`CorrectionInput` 在旧版本之上追加一个新版本，并携带 `reason`、`impact`（包含受影响对象清单及是否需要重新评审/重新签名）。`DeletionInput` 只追加一个删除标记版本，不擦除历史；同一记录不能被重复删除，已签名的版本始终可读。两者的验证都会检查版本号递增、单位与 sync_run_id 非空、source_version 若提供则非空、payload_hash 匹配、受签名影响的对象必须同时要求重新评审与重新签名。

`CorrectionOutcome` 与 `DeletionOutcome` 分别给出应追加的版本号、被替代的旧版本号、应保留的已签名版本号集合，以及是否需重新评审/重新签名。

**本节来源**
- [source.rs:40-100](file://crates/qms-kernel/src/source.rs#L40-L100)
- [source.rs:230-340](file://crates/qms-kernel/src/source.rs#L230-L340)

### ImpactAssessment 与 AffectedObject

`ImpactAssessment` 描述一次更正或删除的影响范围，包括摘要、受影响对象列表，以及是否需要重新评审和重新签名。`AffectedObject` 用 `object_type`、`object_id`、`evidence_version` 与 `signed` 标注具体证据影响。若任一受影响对象被标记为已签名，而修正未同时要求重新评审与重新签名，验证会拒绝。

**本节来源**
- [source.rs:40-60](file://crates/qms-kernel/src/source.rs#L40-L60)
- [source.rs:260-295](file://crates/qms-kernel/src/source.rs#L260-L295)

### SyncDeclaration、IngestedRun 与 Reconciliation

`SyncDeclaration` 表示来源系统申报的一次同步运行：包含来源系统、同步运行 ID、申报记录数、申报业务数量、单位、窗口起止、运行类型（增量或历史导入）、快照边界（仅历史导入需要），以及 `covered_through` 前一个已对账运行已经统计到的截止时间。`effective_window()` 用该截止时间右截断窗口起始，避免重复计数；`checkpoint_boundary()` 返回对账完成后应推进的断点。

`IngestedRun` 表示平台实际入库情况：记录数、出现的单位集合、越窗记录数、已被更早运行覆盖的记录数、最晚入库时间、业务总量、缺数量的记录数。

`Reconciliation` 是一次运行对账结果的完整视图，其中 `difference` 与 `quantity_difference` 为正时表示缺失；`is_reconciled()` 仅在状态为 `MATCHED` 或 `EXPLAINED` 时为真。

**本节来源**
- [sync.rs:60-110](file://crates/qms-kernel/src/sync.rs#L60-L110)
- [sync.rs:120-170](file://crates/qms-kernel/src/sync.rs#L120-L170)
- [sync.rs:210-290](file://crates/qms-kernel/src/sync.rs#L210-L290)

### ExplanationDimension 与 SyncExplanation

差异说明按维度组织：`RecordCount`（记录数）或 `Quantity`（业务数量）。每条说明必须说明差值、原因与命名责任人。

**本节来源**
- [sync.rs:14-38](file://crates/qms-kernel/src/sync.rs#L14-L38)
- [sync.rs:295-320](file://crates/qms-kernel/src/sync.rs#L295-L320)

### DataContract：来源数据契约

`DataContract` 约定某个来源系统在某个数据集上必须包含哪些字段、字段类型、映射后能解释的字段路径、完整性分母（按申报记录数还是按入库记录数）、最低完整性阈值（以基点为单位）、最大时效间隔、历史回溯区间，以及变更识别方案。高优先级风险数据集必须声明时效；若记录没有 version 字段但数据契约存在，则 `version_scheme` 必须先为 `PAYLOAD_DIGEST`，否则 `validate_contract` 会拒绝。

**本节来源**
- [contract.rs:60-110](file://crates/qms-kernel/src/contract.rs#L60-L110)
- [contract.rs:112-145](file://crates/qms-kernel/src/contract.rs#L112-L145)

### PartyRole、ReportObligation 与 ContractManufacturing

`PartyRole` 分为 `Principal`（委托方，承担召回职责）与 `Contractor`（受托方，生产并执行放行检验）。委托制造场景下：每方各自维护义务与记录，契约或相关变更后各方向自己所属县级监管报备，法定召回责任不可由契约转移；2026-12-01 起生效的“113 号令”先于 2027-03-16 的“100 号令”，前者不能延后到后者。

`working_day_deadline` 从变更时刻开始往后数工作日（默认 10 天），跳过节假日，最终落在当日 23:59:59。`report_status` 规定“只要报出就永远不再超期”——即使晚报也视为 `REPORTED`。`both_parties_confirmed` 要求两方角色各自至少有一条确认，不能用重复角色替另一方。

**本节来源**
- [contract_manufacturing.rs:14-45](file://crates/qms-kernel/src/contract_manufacturing.rs#L14-L45)
- [contract_manufacturing.rs:46-78](file://crates/qms-kernel/src/contract_manufacturing.rs#L46-L78)
- [contract_manufacturing.rs:79-120](file://crates/qms-kernel/src/contract_manufacturing.rs#L79-L120)
- [contract_manufacturing.rs:121-153](file://crates/qms-kernel/src/contract_manufacturing.rs#L121-L153)

### SourceResponsibility：数据来源责任矩阵

`SourceResponsibility` 定义数据来源的 `source_system`、`dataset`、主数据系统、业务负责人、接口负责人、访问范围、质量用途、留存要求与风险等级。所有字符串字段都不能为空，否则返回相应的 `*Required` 错误。

**本节来源**
- [responsibility.rs:35-55](file://crates/qms-kernel/src/responsibility.rs#L35-L55)
- [responsibility.rs:130-190](file://crates/qms-kernel/src/responsibility.rs#L130-L190)

### SourceInterception：货源拦截能力

`SourceInterception` 声明来源系统在面对“停发/冻结（hold）与发货并发竞争”时的行为：`ATOMIC`（原子阻断）、`NOT_ATOMIC`（无法原子阻断）或 `UNKNOWN`（尚未建立）。原子能力必须有竞态测试引用才可能被信任；非原子能力要么有整改措施，要么要有现场后备处理人及指令，否则不能承诺自动阻断。

**本节来源**
- [interception.rs:10-38](file://crates/qms-kernel/src/interception.rs#L10-L38)
- [interception.rs:40-76](file://crates/qms-kernel/src/interception.rs#L40-L76)

### SourceChangeIdentification：版本无关变更识别

`identify_change` 根据来源系统是否提供 `source_version` 以及数据契约中的 `version_scheme` 产出 `ChangeScheme` 与 `change_key`。未提供 version 的来源系统只能使用 `PAYLOAD_DIGEST`，即“内容相同即视为未变更”。平台从不自行发明版本号。

**本节来源**
- [change_identification.rs](file://crates/qms-kernel/src/change_identification.rs)
- [source.rs (API 路由):86-120](file://crates/qms-api/src/routes/source.rs#L86-L120)

## 架构总览

下图展示了一条典型来源数据的端到端路径：来源系统写入 → 幂等指纹去重 → 变更识别 → 入库 → 同步运行声明 → 业务数量对账 → 责任归属 → 拦截承诺评估。

```mermaid
flowchart TD
    SRC["来源系统<br/>source-record / correction / deletion"] --> AUTHZ["身份与来源系统授权校验"]
    AUTHZ --> FINGER["幂等指纹：<br/>Idempotency-Key × 来源事件作用域"]
    FINGER --> CHANGE_ID["变更识别：<br/>version 或 payload_digest"]
    CHANGE_ID --> ENVELOPE["元组校验：<br/>必填字段、数量非负、payload_hash 一致"]
    ENVELOPE --> WRITE["写入 source_records<br/>+ source_record_versions"]
    WRITE --> AUDIT["审计日志 + outbox 事件"]
    WRITE --> SYNC_DECL["同步运行申报<br/>SyncDeclaration"]
    SYNC_DECL --> AGGREGATE["按 run 聚合入库事实<br/>count / units / quantity"]
    AGGREGATE --> RECONCILE["reconcile:<br/>记录数 × 业务数量 双重校验"]
    RECONCILE --> EXPLANATION["逐差异记录<br/>ExplanationDimension + named_owner"]
    EXPLANATION --> CHECKPOINT["对账通过则推进 covered_through"]
    CHECKPOINT --> RESPONS["结合 DataContract +<br/>SourceResponsibility 得出 Escalation"]
    RESPONS --> INTERCEPT["评估 SourceInterception<br/>是否可承诺自动阻断发货"]
    INTERCEPT --> HEALTH["SourceSyncHealth 供关闭门使用"]
```

**图表来源**
- [source.rs (API 路由):240-370](file://crates/qms-api/src/routes/source.rs#L240-L370)
- [sync.rs (API 路由):220-300](file://crates/qms-api/src/routes/sync.rs#L220-L300)
- [sync.rs:295-395](file://crates/qms-kernel/src/sync.rs#L295-L395)
- [responsibility.rs:210-257](file://crates/qms-kernel/src/responsibility.rs#L210-L257)
- [interception.rs:200-282](file://crates/qms-kernel/src/interception.rs#L200-L282)

## 详细组件分析

### 组件一：source（源事实写入、更正与删除）

`create_source_record` 接收 JSON body，优先做幂等判断：只有当 payload 中包含非空的 `source_system` 与 `source_record_id` 时才启用幂等控制。幂等的 key 是 `Idempotency-Key` 与来源事件作用域的组合；若该组合处于 dead letter，直接返回 `SOURCE_INGEST_DEAD_LETTERED` 冲突响应，后续自动重试都被拒绝，只有人工介入才能 replay。

成功后调用 `digest_value(payload)` 得到 `payload_hash`，构造 `SourceFact` 并由 `validate_fact` 完成信封校验；通过后调用 `assert_source_system_allowed` 校验当前 actor 是否有权向该来源系统写数，再调用 `identify_change` 决定本次写入采用的变更方案。若 payload 为 dry run 则直接返回模拟渲染结果而不落库。

真实写入时先查询 `source_records` 是否已有该来源系统 + 来源记录号的记录；若已有则回滚事务并返回 `SOURCE_RECORD_ALREADY_EXISTS`，提示调用方改用更正接口。随后插入 `source_records` 和 `source_record_versions`，并在 source record 关联了 quality event 的情况下把链接写入 `quality_event_source_links`。最后写入审计日志并向 outbox 投递 `qms.source_record.corrected` / `qms.source_record.deleted` 事件。

```mermaid
sequenceDiagram
    participant Client as "来源系统或内部客户端"
    participant API as "create_source_record"
    participant Idem as "幂等与失败计数表"
    participant Kernel as "validate_fact / identify_change"
    participant DB as "PostgreSQL"
    participant Outbox as "outbox 消息"

    Client->>API: POST /api/v1/source-records {source_system, source_record_id, ...}
    API->>Idem: 读取 Idempotency-Key × 来源事件作用域
    alt 幂等命中
        API-->>Client: 重复应答
    else 未命中
        API->>Kernel: digest_value(payload)
        Kernel-->>API: payload_hash
        API->>Kernel: validate_fact(SourceFact)
        Kernel-->>API: 通过或返回 SourceError
        API->>API: assert_source_system_allowed(actor, source_system)
        API->>Kernel: identify_change(version_or_digest)
        Kernel-->>API: ChangeScheme + change_key
        API->>DB: SELECT source_records
        alt 已存在
            API-->>Client: SOURCE_RECORD_ALREADY_EXISTS
        else 首次写入
            API->>DB: INSERT source_records + source_record_versions
            API->>DB: link_to_event(QUALITY_EVENT)
            API->>Outbox: 投递源记录创建事件
            API-->>Client: 201 Created
        end
    end
```

**图表来源**
- [source.rs (API 路由):220-410](file://crates/qms-api/src/routes/source.rs#L220-L410)
- [source.rs:170-230](file://crates/qms-kernel/src/source.rs#L170-L230)

#### 幂等性约束

幂等控制只在 key 有效时开启；dry run 不参与幂等与失败计数更新。成功写入后会尝试清理对应的 ingest failure 计数；失败时会在 key 有效且错误码不是 `SOURCE_RECORD_ALREADY_EXISTS` 的条件下递增失败次数。失败次数达到 `MAX_INGEST_ATTEMPTS`（定义为 3）时进入 `DEAD_LETTER`，此后自动重试统一返回冲突；成功入会后转为 `REPLAYED`。这一设计让持续失败的 feed 不会被无限重试掩盖成“表面正常”。

**本节来源**
- [source.rs (API 路由):220-270](file://crates/qms-api/src/routes/source.rs#L220-L270)
- [source.rs:340-413](file://crates/qms-kernel/src/source.rs#L340-L413)

#### 更正流程

更正接口接受 `new_version`、`source_version`、`occurred_at`、`unit`、`quantity`、payload、`payload_hash`、`sync_run_id`、`reason` 及 impact 信息。`validate_correction` 检查新版本必须严格大于当前版本，reason 与 impact.summary 非空，单位与 sync_run_id 非空，source_version 若提供则非空，数量为正值，payload_hash 正确；如果受影响对象中有任何一个是已签名证据，则必须同时要求重新评审与重新签名。

成功后把新证据作为 `source_record_versions` 的新版本插入，并把 `current_version` 指向新版本、`latest_payload_hash` 刷新为新 hash；保留小于等于旧版本的所有已签名版本号；审计日志记录 `SOURCE_RECORD_CORRECTED`，outbox 投递 `qms.source_record.corrected`。

**本节来源**
- [source.rs:230-300](file://crates/qms-kernel/src/source.rs#L230-L300)
- [source.rs (API 路由):1000-1130](file://crates/qms-api/src/routes/source.rs#L1000-L1130)

#### 删除流程

删除不擦除记录，而是追加删除标记版本。入口会查询记录的当前版本、是否已删除、已签名版本号以及与之关联的质量事件；依赖事件由平台从 `quality_event_source_links` 查出而非由调用方指定。若记录已删除，直接返回 `AlreadyDeleted`。删除同样需要 `reason` 与 impact，受签名影响时必须同时要求重新评审与重新签名。

标记版本的 payload 为空对象，其 hash 用于 `payload_hash` 一致性校验。落库时在 `deletion_marker = true`、`deletion_reason` 非空的前提下插入版本记录，并把 `source_records` 的 `deleted_at` 置为当前时间。审计事件为 `SOURCE_RECORD_DELETED`，outbox 事件为 `qms.source_record.deleted`。

**本节来源**
- [source.rs:300-340](file://crates/qms-kernel/src/source.rs#L300-L340)
- [source.rs (API 路由):1130-1381](file://crates/qms-api/src/routes/source.rs#L1130-L1381)

### 组件二：sync（同步运行对账与断点）

`SyncDeclaration` 的校验非常关键：

- `source_system`、`sync_run_id`、`unit` 均非空
- 记录数与业务数量不得为负
- 窗口结束不得早于开始（`WindowInverted`）
- 历史导入必须提供 `snapshot_boundary` 且落入窗口内；若比上一个断点更早则返回 `ImportBoundaryNotAdvancing`
- 任何在断点之后的运行都不能跳开区间：若 `window_start > covered_through`，返回 `WindowGap`，防止中间时间段的数据静默丢失

`reconcile` 先逐项验证解释说明，再计算两条差异：`difference = declared_record_count - ingested.record_count` 与 `quantity_difference = declared_quantity - ingested.quantity_total`。随后把每个说明按维度归集求和，校验“只有真正有差异的维度才能出现解释”。

单位不一致会得到 `UnitMismatch`；有越窗记录得到 `WindowMismatch`；申报业务数量大于 0 但入库事实中存在无数量记录得到 `QuantityUnverifiable`；两者都匹配得到 `Matched`；差异完全能被解释得到 `Explained`；其余为 `DifferenceUnexplained`。

`IngestedRun` 的聚合通过 `DISTINCT ON (v.source_record_id)` 取每个记录的最新版本，因此同一运行内的更正不会导致数量被重复计算。`already_covered_records` 精确统计落在 `[covered_through]` 内的记录数；它们只作为证据保留，不计入第二次。

**本节来源**
- [sync.rs:295-395](file://crates/qms-kernel/src/sync.rs#L295-L395)
- [sync.rs (API 路由):260-340](file://crates/qms-api/src/routes/sync.rs#L260-L340)

#### Import Checkpoint 导入断点

`covered_through_for` 从 `source_sync_checkpoints` 读取某来源系统的截止断点；`advance_checkpoint` 只在 `is_reconciled()` 为真时推进，并把 `boundary = declaration.checkpoint_boundary()` 以 `ON CONFLICT DO UPDATE` 写入，条件是新值大于现有 `covered_through`。这样既保证断点单调前进，又保证一次未对账的运行不会推动下一个运行跳过同一段区间。

```mermaid
flowchart TD
    DECL["SyncDeclaration.window_start / window_end"] --> EWIN["effective_window = max(window_start, covered_through) : boundary"]
    EWIN --> INGEST["聚合 source_record_versions<br/>distinct by record_id, latest version"]
    INGEST --> COUNTS["record_count / quantity_total / units"]
    INGEST --> COVERED["already_covered: occurred_at <= covered_through"]
    COUNTS --> DIFF["difference / quantity_difference"]
    DIFF --> STATUS["Matched / Explained / Unexplained / UnitMismatch / WindowMismatch / QuantityUnverifiable"]
    STATUS --> OK{"is_reconciled() ?"}
    OK -->|是| BP["checkpoint_boundary = effective_window.end"]
    BP --> ADV["INSERT/UPDATE source_sync_checkpoints<br/>WHERE new > existing"]
    OK -->|否| SKIP["断点不前进，下一运行仍需覆盖同一段"]
```

**图表来源**
- [sync.rs:60-110](file://crates/qms-kernel/src/sync.rs#L60-L110)
- [sync.rs (API 路由):320-380](file://crates/qms-api/src/routes/sync.rs#L320-L380)

#### 业务数量对账（business quantity reconciliation）

与“返回 200 就是完整”不同，对账把记录数量和业务数量当作两个互相独立的维度。业务数量来源于事实的 `quantity` 字段，并在聚合阶段以 `COALESCE(SUM(quantity), 0)` 计入。若来源系统只报了 `declared_quantity > 0` 而部分事实缺少数量字段，`quantity_missing_records > 0` 会使对账停留在 `QuantityUnverifiable`，除非有 `QUANTITY` 维度的解释说明被接受。

这意味着业务数量对账不仅是“总数相等”，而是要求平台能证明它所持有的数量确实来自这批来源数据——否则对账保持开放，直到有人对缺失数量给出命名责任人说明。

**本节来源**
- [sync.rs:120-150](file://crates/qms-kernel/src/sync.rs#L120-L150)
- [sync.rs:395-460](file://crates/qms-kernel/src/sync.rs#L395-L460)

#### 新鲜度与健康度

`assess_freshness` 取某来源系统最晚一条事实的 `ingested_at` 与约定的 `max_age_seconds` 比较，输出 `NEVER`、`Fresh` 或带秒级年龄的 `Stale`。`FreshnessStatus.blocks_high_risk` 在非 Fresh 时返回真，使高风险决策无法建立在过期证据上。

`SourceSyncHealth` 由 `routes::sync::source_sync_health` 组装：遍历该来源系统的全部声明运行，收集未对账的 `sync_run_id`，查询配置的最大时效或缺省 `DEFAULT_MAX_AGE_SECONDS`（86400 秒），取得最晚入库时间并评估新鲜度；随后加载 `DataContract`（若存在）并执行系统级契约就绪诊断，将契约风险级别与 gap 代码一并放入健康项。

**本节来源**
- [sync.rs:460-477](file://crats/qms-kernel/src/sync.rs#L460-L477)
- [sync.rs (API 路由):360-440](file://crates/qms-api/src/routes/sync.rs#L360-L440)

### 组件三：contract（数据来源契约与就绪诊断）

`DataContract` 不仅描述“有哪些必填字段”，还声明契约所要求的变更识别方式。`routes::contract::set_source_contract` 要求操作者必须是人类主体，机器代理会被拒绝并记录 `SECURITY_CONTRACT_REJECTED`；这是刻意的人类动作约束——“同意什么记录必须含有什么内容”本身是一个治理决定。

`assess_contract` 把已入库事实对照契约检查必填字段存在性与类型、未映射字段与字段异常样本。`FAILURE_SAMPLE_LIMIT` 为 50，限制失败样本的返回规模，但保持总数准确。当来源系统的记录没有 `source_version` 时，契约上的 `version_scheme` 必须能够承载该语义，否则契约登记失败。

`CompletenessDenominator` 决定了“完整性”的分母：`DECLARED_RECORDS` 以来源系统声称要送的记录数为分母，`INGESTED_RECORDS` 以实际入库记录数为分母。选择 `DECLARED_RECORDS` 能避免“丢了一条记录反而拿到完美分数”的问题。

**本节来源**
- [contract.rs:60-110](file://crates/qms-kernel/src/contract.rs#L60-L110)
- [contract.rs:112-170](file://crates/qms-kernel/src/contract.rs#L112-L170)
- [contract.rs (API 路由):1-60](file://crates/qms-api/src/routes/contract.rs#L1-L60)

### 组件四：contract_manufacturing（委托制造）

委托制造的核心是把“业务约定”与“法定责任”彻底分离。`recall_party` 故意忽略契约中可能存在的“谁召回”声明，始终返回 `Principal`，因为法定召回责任不可由契约转移。`label_duty_basis` 基于固定日期门槛判断适用标签责任：2026-12-01 之前无任何依据，之后至 2027-03-16 之前适用“113 号令”，之后适用“113 号令 + 100 号令”。这意味着早期订单不能延后到新法规的宽限解释上。

`working_day_deadline` 使用 `NaiveDate` 加天数并过滤周末，跳过传入的 `holidays` 列表，最终落到当日 23:59:59；循环上限为 4000 次以防坏输入，这是一种安全的兜底实现。`report_status` 的规则是“只要 `reported_at` 有值即 `REPORTED`，否则看是否超过 `due_at` 决定 `OVERDUE` 还是 `PENDING`”。`both_parties_confirmed` 必须同时发现 Principal 与 Contractor 各自的确认记录，禁止同名角色冒充另一方。

API 路由层在创建协议时还会：

- 要求 principal 与 contractor 的 actor 均为该租户下的 active human 或 source-system .actor；`AGENT` 或 inactive 会被拒绝（`PARTY_ACTOR_NOT_PERMITTED`）
- 对 party 引用、质量协议引用、签署时间做强校验
- 把 `contractual_recall_party` 原样存证以便追溯，但回复中 `recall_responsible_party` 始终由 `recall_party` 计算

**本节来源**
- [contract_manufacturing.rs:14-153](file://crates/qms-kernel/src/contract_manufacturing.rs#L14-L153)
- [contract_manufacturing.rs (API 路由):250-420](file://crates/qms-api/src/routes/contract_manufacturing.rs#L250-L420)

### 组件五：responsibility（责任归属）

`SourceResponsibility` 是“谁对该来源系统的哪份数据集负责”的唯一可信来源。其所有字段都是必填，任一缺失返回相应的 `*Required` 错误。`RiskLevel` 支持 LOW / MEDIUM / HIGH / CRITICAL，并暴露 `is_high_risk`：HIGH 与 CRITICAL 被视为高优先级风险，意味着不能在默认的时效限制上运行——必须由租户显式约定 `max_age_seconds`。

`escalation_for` 接受 `SourceSyncHealth` 与可选的责任记录。若无责任记录则返回 `None`——没有责任人就无法上报，调用方必须自行报告这个缺口。若有记录，则汇总三类原因：

- 每一条未对账运行产生一个 `UNRECONCILED_RUN`
- 从未同步过产生 `NEVER_SYNCED`
- 证据超龄产生 `EVIDENCE_STALE`，携带实际年龄与允许的最大秒数
- 契约存在 gap 则增加 `CONTRACT_NOT_READY`

只要原因集合为空就返回 `None`，否则返回包含 `source_system`、`risk_level`、`business_owner`、`interface_owner` 与 reasons 的 `Escalation`。这是关闭门（closure gate）判定“高风险质量决策能否基于这份数据”的直接输入。

**本节来源**
- [responsibility.rs:35-55](file://crates/qms-kernel/src/responsibility.rs#L35-L55)
- [responsibility.rs:56-130](file://crates/qms-kernel/src/responsibility.rs#L56-L130)
- [responsibility.rs:210-257](file://crates/qms-kernel/src/responsibility.rs#L210-L257)
- [responsibility.rs (API 路由):1-120](file://crates/qms-api/src/routes/responsibility.rs#L1-L120)

### 组件六：interception（拦截与发货阻断承诺）

`SourceInterception` 回答一个问题：当“停发冻结（hold）与一次发货并发到达”时，来源系统是原子地阻止了发货，还是会放走一部分？

`assess_interception` 的逻辑如下：

1. **没有登记记录** → `CapabilityUndeclared`，不允许承诺。
2. **登记为 ATOMIC** → 检查是否存在非空的 `concurrency_test_ref`；缺少时添加 `ConcurrencyTestMissing`。
3. **登记为 UNKNOWN** → 添加 `CapabilityUnknown`。
4. **登记为 NOT_ATOMIC** → 添加 `NotAtomic`；若既无非空 `remediation` 也无 `onsite_fallback`，则额外添加 `FallbackMissing`。

返回值 `may_promise_blocked` 为 true 仅当 blockers 为空。这是一个典型的“缺省拒绝”策略：不知道来源系统如何竞争就不给任何保证，而不是乐观假设它会自动阻断。

`validate_interception` 只在 entry 注册时检查 `source_system` 非空，以及可选 `onsite_fallback` 的 owner_name 与 instruction 是否为空。

```mermaid
flowchart TD
    START["assess_interception(source_system, entry)"] --> HAS{"存在 entry ?"}
    HAS -->|否| UND["CapabilityUndeclared"]
    HAS -->|是| CAP{"capability 取值"}
    CAP -->|ATOMIC| TEST{"concurrency_test_ref 非空 ?"}
    TEST -->|否| MISSING["ConcurrencyTestMissing"]
    TEST -->|是| NEXT1["通过"]
    CAP -->|UNKNOWN| UNK["CapabilityUnknown"]
    CAP -->|NOT_ATOMIC| REM{"remediation 非空 或 有 onsite_fallback ?"}
    REM -->|否| FALLBACK["NotAtomic + FallbackMissing"]
    REM -->|是| NEXT2["NotAtomic 但留有回退"]
    NEXT1 --> END["may_promise_blocked = false 当 blockers 非空"]
    NEXT2 --> END
    UND --> END
    UNK --> END
    MISSING --> END
    FALLBACK --> END
```

**图表来源**
- [interception.rs:200-282](file://crates/qms-kernel/src/interception.rs#L200-L282)

#### 拦截如何影响 source 数据流入

拦截能力登记本身并不改变 `source-records` 接口的写入语义——事实仍然照常入队。真正发生作用的是调用方在发出“发货拦截”动作前，先查询该来源系统的 `assess_interception`：

- 若 `may_promise_blocked` 为 true，可以安全承诺“发货已被自动阻断”；
- 否则，QMS 不能宣称已自动阻断，必须由命名责任人执行现场后备指令，或者等待整改措施落地后更新登记，才能重新评估。

换言之，`interception` 是对 source 数据流入下游业务决策施加的前置约束：在竞态能力未被证实的情况下，自动化阻断声明一律拒发，从而避免“系统认为已经拦住了，实际却放走了”。

**本节来源**
- [interception.rs (API 路由):1-45](file://crates/qms-api/src/routes/interception.rs#L1-L45)
- [interception.rs (API 路由):150-240](file://crates/qms-api/src/routes/interception.rs#L150-L240)
- [interception.rs:180-282](file://crates/qms-kernel/src/interception.rs#L180-L282)

## 依赖关系分析

六个模块之间存在清晰的单向依赖链，不存在循环引用：

- `contract` 依赖 `change_identification`，不反向依赖 `source`。
- `source` 依赖 `change_identification` 与 `canonical`，但不依赖 `contract`。
- `sync` 依赖 `responsibility.RiskLevel` 用于对账解释的风险维度。
- `responsibility` 依赖 `sync.FreshnessStatus` 与 `sync.SourceSyncHealth`，用于把健康状态翻译成升级原因。
- `contract_manufacturing` 不依赖其他五个模块，是独立的能力闭环；它与其它模块的关系体现在 API 层的数据组合，而非代码引用。
- `interception` 是独立模块，但其 `assess_interception` 的输出由上游在决定是否自动阻断时消费。

```mermaid
graph LR
    CHANGE["change_identification"] --> SOURCE["source"]
    CANONICAL["canonical"] --> SOURCE
    SOURCE --> OUTBOX["outbox 消费者"]
    RESPONSE["responsibility"] --> SYNC["sync"]
    SYNC --> RES_H["SourceSyncHealth"]
    CONTRACT["contract"] --> CHANGE
    CM["contract_manufacturing"] -.->|API 层组合| RESPONSIBLE["responsibility"]
    INTER["interception"] -.->|API 层组合| SOURCE
```

**图表来源**
- [sync.rs:1-14](file://crates/qms-kernel/src/sync.rs#L1-L14)
- [responsibility.rs:1-12](file://crates/qms-kernel/src/responsibility.rs#L1-L12)
- [contract.rs:1-20](file://crates/qms-kernel/src/contract.rs#L1-L20)
- [source.rs:1-18](file://crates/qms-kernel/src/source.rs#L1-L18)

### responsibility 与 contract 如何共同决定委托制造场景下的源头责任

在委托制造场景中，`contract_manufacturing` 只解决“协议双方是谁、召回法定责任归谁、标签依据何时切换、报备到期时间怎么算”，而 `responsibility` 与 `contract` 决定“这份数据来源质量可信吗”。二者叠加后形成完整的源头责任判定：

1. `contract` 确定该来源数据集的 `risk_level`、必填字段、完整性阈值与变更识别方式；
2. `sync` 确定该来源是否还有未对账运行、是否超龄、业务数量是否可被证明；
3. `responsibility.escalation_for` 把以上信号合并成 `Escalation`，给出 `business_owner` 与 `interface_owner`；
4. 在委托制造场景下，无论协议怎样约定，召回责任的法定终点仍是 `Principal`；但日常质量问题仍可由 `escalation` 指明的业务负责人跟进。

因此，“源头责任”在本系统中实际上有两层：法定召回责任（`contract_manufacturing.recall_party` 恒定返回 Principal）与实际运营责任（`responsibility` 矩阵 + `contract` + `sync` 的健康信号）。

**本节来源**
- [contract_manufacturing.rs:121-153](file://crates/qms-kernel/src/contract_manufacturing.rs#L121-L153)
- [responsibility.rs:210-257](file://crates/qms-kernel/src/responsibility.rs#L210-L257)
- [contract.rs:60-145](file://crates/qms-kernel/src/contract.rs#L60-L145)
- [sync.rs:395-477](file://crates/qms-kernel/src/sync.rs#L395-L477)

## 性能考虑

- `reconcile` 在内存中对 explanations 做多轮迭代：一次求和、一次校验维度匹配、一次构建单位不匹配列表。复杂度相对于解释说明条数线性，属于通常很小的常量级集合。
- `ingested_for_run` 使用 `DISTINCT ON (source_record_id)` 配合 `ORDER BY source_record_id, version DESC` 确保每个记录只计一次最新事实。这对大表的意义在于避免在同一运行内因多次更正产生的行数膨胀。
- 聚合使用过滤器表达式一次性完成记录数、单位去重、越窗计数、已覆盖计数、最晚入库时间与数量合计，减少数据库往返。
- 契约诊断通过 `FAILURE_SAMPLE_LIMIT` 封顶失败样本返回量，避免在大规模缺陷数据集上返回超长 JSON。
- `working_day_deadline` 虽然有 4000 次循环上限，但在正常工作日计数下只会执行约 `10 * 365` 以内的加法，远小于上限，开销可忽略。
- 断点推进使用 PostgreSQL 的 `ON CONFLICT ... WHERE EXCLUDED.covered_through > existing`，天然保证幂等单调前进，无需应用层加锁。

[本节为通用指导，不直接分析特定代码行]

## 故障排查指南

### 常见错误码速查

| 错误码 | 来源模块 | 触发条件 | 处理方法 |
| --- | --- | --- | --- |
| `SOURCE_QUANTITY_INVALID` | `source` | `fact.quantity < 0` | 纠正业务数量为正值 |
| `SOURCE_PAYLOAD_HASH_MISMATCH` | `source` | 声明 hash 与 `digest_value` 结果不一致 | 重新计算 payload hash 后重试 |
| `SOURCE_CORRECTION_VERSION_NOT_INCREASING` | `source` | 更正版本未严格递增 | 使用更大的 `new_version` |
| `SOURCE_SIGNED_EVIDENCE_IMMUTABLE` | `source` | 已签名版本被覆盖 | 不得修改已签名版本，需改出新版本 |
| `SOURCE_RECORD_ALREADY_EXISTS` | `source` | 同一 source_system + source_record_id 已存在 | 改为调用更正接口 |
| `SOURCE_INGEST_DEAD_LETTERED` | `source` | 失败次数 ≥ `MAX_INGEST_ATTEMPTS` | 人工确认后重试 |
| `SYNC_RUN_WINDOW_GAP` | `sync` | 新运行的窗口起点早于断点 | 补全区间后再声明运行 |
| `SYNC_IMPORT_BOUNDARY_NOT_ADVANCING` | `sync` | 快照边界不晚于已有断点 | 推进 snapshot_boundary |
| `SYNC_EXPLANATION_WITHOUT_DIFFERENCE` | `sync` | 解释说明针对无差异维度 | 仅对有差异的维度提交说明 |
| `CONTRACT_REQUIRED_FIELD_NOT_MAPPED` | `contract` | 必填字段不在 mapped_fields 中 | 扩展映射或取消必填 |
| `CONTRACT_LATENCY_REQUIRED` | `contract` | 高优先级数据未声明时效 | 设置 `max_age_seconds` |
| `RESPONSIBILITY_*_REQUIRED` | `responsibility` | 必填字段为空 | 补充业务负责人、接口负责人等 |
| `INTERCEPTION_CAPABILITY_UNDECLARED` | `interception` | 未登记该来源系统的能力 | 先登记 `SourceInterception` |
| `INTERCEPTION_FALLBACK_MISSING` | `interception` | 非原子且既无整改也无后备 | 补充 remediation 或 onsite_fallback |

**本节来源**
- [source.rs:90-170](file://crates/qms-kernel/src/source.rs#L90-L170)
- [sync.rs:150-210](file://crates/qms-kernel/src/sync.rs#L150-L210)
- [contract.rs:146-200](file://crates/qms-kernel/src/contract.rs#L146-L200)
- [responsibility.rs:56-130](file://crates/qms-kernel/src/responsibility.rs#L56-L130)
- [interception.rs:80-180](file://crates/qms-kernel/src/interception.rs#L80-L180)

### 排查建议

1. **源记录一直无法入库**：先确认 `source_system` 与 `source_record_id` 是否正确；再确认 `payload_hash` 是否与 payload 一致；最后检查该来源系统的数据契约是否要求特定的 `version_scheme`。
2. **更正被拒绝**：确认 `new_version` 严格大于当前版本；确认 `reason` 与 `impact.summary` 非空；如果影响了已签名证据，必须同时填写 `requires_re_review` 与 `requires_resign`。
3. **对账始终停留在 `DIFFERENCE_UNEXPLAINED`**：核对记录数与业务数量的 `difference`，并为每个维度提交 `named_owner` 明确的说明。
4. **对账停在 `QuantityUnverifiable`**：来源系统申报了 `declared_quantity > 0`，但部分入库事实缺少 `quantity`。要么补齐来源数据的数量字段，要么以 `QUANTITY` 维度提交说明。
5. **对账卡在 `WindowMismatch` 或 `UnitMismatch`**：检查事实的 `occurred_at` 是否在声明窗口内，以及事实单位是否与声明单位一致。
6. **断点不前进**：只有 `is_reconciled()` 为真才会推进 `covered_through`；未对账运行不会前进断点，这是有意为之的设计。
7. **委托制造协议的召回责任与协议约定不符**：这是预期行为；法定召回责任始终归 `Principal`，合同条款只是存证参考。
8. **拦截承诺总是返回 `may_promise_blocked: false`**：依次检查是否登记了能力、原子能力是否提供了竞态测试引用、非原子能力是否有整改或现场后备。

**本节来源**
- [source.rs (API 路由):220-300](file://crates/qms-api/src/routes/source.rs#L220-L300)
- [sync.rs (API 路由):320-440](file://crates/qms-api/src/routes/sync.rs#L320-L440)
- [interception.rs (API 路由):150-240](file://crates/qms-api/src/routes/interception.rs#L150-L240)

## 结论

供应与源数据能力域的六个模块构成了一套自洽的“可审计证据 + 可解释差异 + 可归责归属 + 可验证拦截承诺”体系。

- **source** 用追加式的版本机制保存一切写入、更正与删除，保证签名证据永不覆写；幂等 key 由 Idempotency-Key 与来源事件作用域共同决定，失败次数达到上限后进入死信，杜绝持续失败被无限重试掩盖。
- **sync** 把来源系统申报的窗口与数量与平台实际入库进行双重对账，`IMPORT_CHECKPOINT` 保证断点单调前进且不遗漏区间；业务数量对账要求缺失数量必须被解释。
- **contract** 以人类确认为前提约定完整性、时效与变更识别方式，并在记录没有 version 时强制采用 payload_digest 方案。
- **contract_manufacturing** 把协议约定与法定责任解耦：召回责任恒归于委托方，标签责任按日期门槛演进，工作日报备截止日期精确到当日 23:59:59。
- **responsibility** 是唯一的责任人来源，把 sync 的健康信号与契约 gap 翻译为 `Escalation`，使关闭门能够拒绝高风险决策使用未经证明的数据。
- **interception** 以缺省拒绝策略约束自动阻断承诺，只有在能力已登记、能力可验证且具备后备的情况下才允许宣称发货已被自动拦截。

它们之间通过 `sync.RiskLevel`、`sync.SourceSyncHealth` 与 API 层的组合形成单向依赖链，不存在循环。整体设计的一致性体现在一个关键原则上：**任何对外的确定性保证（完整性、阻断、质量决策可行性）都必须能以具体数据、具体责任人或具体契约来证明，而不能以“接口返回 200”这类表面指标代替。**