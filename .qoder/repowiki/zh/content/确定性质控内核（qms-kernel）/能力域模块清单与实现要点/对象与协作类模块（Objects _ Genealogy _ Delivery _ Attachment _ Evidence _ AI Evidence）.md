# 对象与协作类模块（Objects / Genealogy / Delivery / Attachment / Evidence / AI Evidence）

<cite>
**本文档引用的文件**
- [objects.rs](file://crates/qms-kernel/src/objects.rs)
- [genealogy.rs](file://crates/qms-kernel/src/genealogy.rs)
- [delivery.rs](file://crates/qms-kernel/src/delivery.rs)
- [attachment.rs](file://crates/qms-kernel/src/attachment.rs)
- [evidence.rs](file://crates/qms-kernel/src/evidence.rs)
- [ai_evidence.rs](file://crates/qms-kernel/src/ai_evidence.rs)
- [objects_route.rs](file://crates/qms-api/src/routes/objects.rs)
- [genealogy_route.rs](file://crates/qms-api/src/routes/genealogy.rs)
- [attachments_route.rs](file://crates/qms-api/src/routes/attachments.rs)
- [objects_client.ts](file://apps/web/src/shared/api/objects.ts)
- [object_records_migration.sql](file://migrations/20261205000003_object_records.sql)
- [genealogy_migration.sql](file://migrations/20261205000010_genealogy.sql)
- [delivery_package_test.rs](file://crates/qms-api/tests/delivery_package.rs)
- [evidence_ref_rows_test.tsx](file://apps/web/src/features/events/EvidenceRefRows.test.tsx)
- [qms_kernel_cargo.toml](file://crates/qms-kernel/Cargo.toml)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构映射](#项目结构映射)
3. [核心组件概览](#核心组件概览)
4. [架构总览](#架构总览)
5. [对象记录模块](#对象记录模块)
6. [批次基因链模块](#批次基因链模块)
7. [交付包模块](#交付包模块)
8. [附件元信息模块](#附件元信息模块)
9. [证据引用模块](#证据引用模块)
10. [AI 证据模块](#ai-证据模块)
11. [工作流调度关系](#工作流调度关系)
12. [依赖与数据关系分析](#依赖与数据关系分析)
13. [性能与安全性考虑](#性能与安全性考虑)
14. [故障排查指南](#故障排查指南)
15. [结论](#结论)

## 引言

本专题聚焦 qms-kernel 中的对象与协作能力域，包括六个子模块：

| 模块 | 职责 | 主要失败分支 | 对外典型接口或数据结构 |
|---|---|---|---|
| objects | 注册十四种逻辑对象及其状态机、必需字段和 JSON schema | 未知对象、缺少必填字段、守卫失败、签名未提供 | ObjectContract、registry、ObjectRecord 相关 API |
| genealogy | 以 site_id、source_system、lot_key 标识批次节点并向上游追溯、向下游追踪 | 根批次不存在、批次未登记、数量不守恒、物料版本不一致 | Lot、Edge、NodeKey、TraceResult、trace_back、trace_forward |
| delivery | 依据平台事实判断六项可交付物是否可以整体交出 | 来源映射缺失、差异未解释、高风险缺陷开放、SOP 未批准、数据出口不完整 | DeliveryFacts、DeliveryAssessment、assess |
| attachment | 校验附件名称、内容类型、大小与 SM3 摘要，并提供读取时重验 | 文件名缺失、内容为空、超大、未知类型、摘要不匹配 | AttachmentMetadata、build_metadata、verify_content |
| evidence | 以 RefType、UUID 及版本指向不可变证据 | 字段由上游引用方负责校验，如 refId 是否为空白 | EvidenceRef |
| ai_evidence | 约束 AI 生成的输入、模型、提示词版本与检索切片 | 缺少模型、提示词版本、输入或检索切片文本 | AiGeneration、validate_ai_generation |

这些模块共同构成 OMNI-QMS 的基础对象契约、批次溯源、数据最终交付、证据完整性与工作流审计的基础。它们位于无 Web、无数据库依赖的内核层，API 层只承担授权、请求解析、事务与持久化，真实业务规则由内核给出确定性结果。

## 项目结构映射

从调用方向看，前端通过 TypeScript API 客户端调用 HTTP 路由，路由再委托 qms-kernel 进行合法性、状态机和业务判定。

```mermaid
graph TB
    subgraph "前端"
        web_objects["objects.ts"]
        events_feature["事件工作区与证据行界面"]
    end

    subgraph "HTTP 路由层"
        objects_route["routes/objects.rs"]
        genealogy_route["routes/genealogy.rs"]
        attachments_route["routes/attachments.rs"]
    end

    subgraph "内核层"
        kernel_objects["objects.rs"]
        kernel_genealogy["genealogy.rs"]
        kernel_delivery["delivery.rs"]
        kernel_attachment["attachment.rs"]
        kernel_evidence["evidence.rs"]
        kernel_ai["ai_evidence.rs"]
    end

    subgraph "存储与外部系统"
        object_table["object_records"]
        genealogy_tables["genealogy_lots<br/>genealogy_edges"]
        attachments_table["attachments"]
        object_store["内容地址对象存储"]
    end

    web_objects --> objects_route
    events_feature --> web_objects
    events_feature --> attachments_route
    objects_route --> kernel_objects
    genealogy_route --> kernel_genealogy
    attachments_route --> kernel_attachment
    objects_route --> object_table
    genealogy_route --> genealogy_tables
    attachments_route --> attachments_table
    attachments_route --> object_store
    kernel_objects --> object_table
    kernel_genealogy --> genealogy_tables
```

**图表来源**
- [objects_route.rs:1-200](file://crates/qms-api/src/routes/objects.rs#L1-L200)
- [genealogy_route.rs:1-200](file://crates/qms-api/src/routes/genealogy.rs#L1-L200)
- [attachments_route.rs:1-200](file://crates/qms-api/src/routes/attachments.rs#L1-L200)
- [objects_client.ts:1-247](file://apps/web/src/shared/api/objects.ts#L1-L247)

### 章节来源

- [objects_route.rs:1-200](file://crates/qms-api/src/routes/objects.rs#L1-L200)
- [genealogy_route.rs:1-200](file://crates/qms-api/src/routes/genealogy.rs#L1-L200)
- [attachments_route.rs:1-200](file://crates/qms-api/src/routes/attachments.rs#L1-L200)
- [objects_client.ts:1-247](file://apps/web/src/shared/api/objects.ts#L1-L247)

## 核心组件概览

objects 是这组模块的“契约中心”。它定义四个关键概念：

- `WorkflowStatus`：说明某个对象在当前构建中是已实现还是仅注册。
- `ObjectContract`：包含名称、版本、描述、源系统、状态集合、初始状态、可用转移、必填字段、特性、schema 生成函数和工作流状态。
- 十四种对象名称数组：QualityEvent、ContainmentAction、ProblemSolving、RecallCase、ChangeControl、ControlledDocument、TrainingRecord、RiskItem、InspectionSpec、AuditCase、ComplianceParty、ProductReference、LotGenealogy、EvidenceSnapshot。
- 各对象的 schema 生成函数：将 required fields 转为 `additionalProperties` 为 false 的对象 schema。

```mermaid
classDiagram
    class WorkflowStatus {
        +Implemented
        +RegisteredOnly
        +as_str() string
    }

    class ObjectContract {
        +string name
        +string version
        +string description
        +string[] source_systems
        +string[] states
        +string initial_state
        +Transition[] transitions
        +string[] required_fields
        +string[] traits
        +WorkflowStatus workflow_status
        +schema() Value
    }

    class Transition {
        +string from
        +string to
        +string action
        +bool requires_signature
        +string signing_meaning
    }

    class ObjectRegistry {
        +registry()
        +contract(object_type)
        +create_action(object_type)
        +ownership(object_type)
        +transition_action(object_type, from, to)
        +signing_meaning(object_type, from, to)
    }

    ObjectContract --> WorkflowStatus : "声明工作流状态"
    ObjectContract --> Transition : "声明合法转移"
    ObjectRegistry --> ObjectContract : "维护注册表"
```

**图表来源**
- [objects.rs:1-200](file://crates/qms-kernel/src/objects.rs#L1-L200)

### 章节来源

- [objects.rs:1-200](file://crates/qms-kernel/src/objects.rs#L1-L200)

## 架构总览

```mermaid
sequenceDiagram
    participant UI as "前端对象操作界面"
    participant Client as "objects.ts"
    participant Route as "routes/objects.rs"
    participant Kernel as "kernel objects.rs / workflow"
    participant DB as "object_records"

    UI->>Client: listContracts()
    Client->>Route: GET /api/v1/objects
    Route-->>Client: 对象清单与 schema
    UI->>Client: createRecord(payload)
    Client->>Route: POST /api/v1/objects/{type}/records
    Route->>Kernel: contract校验、必填字段校验、创建动作校验
    Kernel-->>Route: 成功或失败
    Route->>DB: 写入对象记录和修订行
    DB-->>Route: 返回当前记录
    Route-->>Client: 序列化后的记录
    Client-->>UI: 渲染最新版本号、状态、修订和签名列表

    UI->>Client: transitionRecord(toState, payloadPatch)
    Client->>Route: POST /api/v1/objects/{type}/records/{id}/transition
    Route->>Kernel: check_transition
    Kernel-->>Route: 成功或失败
    Route->>DB: 追加修订和审计记录
    Route-->>Client: 更新后记录

    UI->>Client: esignRecord(password, signingMeaning, toState)
    Client->>Route: POST /api/v1/objects/{type}/records/{id}/esign
    Route->>Kernel: 守卫与签名语义验证
    Kernel-->>Route: 成功或失败
    Route->>DB: 写入签名与新版记录
    Route-->>Client: 签名后的记录
```

**图表来源**
- [objects_route.rs:1-200](file://crates/qms-api/src/routes/objects.rs#L1-L200)
- [objects_client.ts:1-247](file://apps/web/src/shared/api/objects.ts#L1-L247)

### 章节来源

- [objects_route.rs:1-200](file://crates/qms-api/src/routes/objects.rs#L1-L200)
- [objects_client.ts:1-247](file://apps/web/src/shared/api/objects.ts#L1-L247)

## 对象记录模块

### 设计要点

对象记录模块将“对象契约”与“记录持久化”分开：

1. 契约来自 `ObjectContract` 与内核注册表；API 不得把 state、transition 和 required fields 交给调用方决定。
2. 记录存储在 `object_records`，修订历史存储在 `object_record_revisions`。
3. 每个记录的修订版本在 `version` 列上唯一约束，从而实现乐观并发控制。
4. API 使用 `linked_refs`、`payload_patch`、`reason`、`dry_run` 等信封键，但真正落盘的是去掉保留键后的 payload。

### 数据结构

| 字段 | 含义 | 约束 |
|---|---|---|
| `id` | 记录主键 | UUID |
| `tenant_id` | 租户隔离 | 引用 tenants |
| `object_type` | 逻辑对象名 | 必须是内核注册的 14 个之一 |
| `status` | 当前状态 | 必须在契约 states 中 |
| `version` | 当前版本号 | 自增整数 |
| `payload` | 业务字段 | JSONB |
| `linked_refs` | 关联其他对象 | JSON 数组 |
| `source_system` | 可选来源系统 | 来源于契约 |
| `source_record_ref` | 可选来源记录引用 | 字符串 |
| `created_by_actor_id` | 创建者 | 用户 ID |
| `created_by_kind` | 主体类型 | QMS 或 Source |
| `created_at` / `updated_at` | 时间戳 | timestamptz |

### 对外协议语义

| 调用 | 输入语义 | 输出语义 | 主要失败 |
|---|---|---|---|
| `listContracts` | 无业务参数 | 契约名称、版本、所有权、初始状态、转移、必填字段、schema | 注册表问题 |
| `listRecords` | `object_type` | 记录列表，含 status、version、payload、revisions、signatures | 类型不在注册表内 |
| `getRecord` | `object_type`、`record_id` | 单个完整记录 | 记录不存在于当前租户 |
| `createRecord` | `object_type`、payload | 新建记录及首个修订 | 未知对象、必填字段缺失、source binding 失败 |
| `reviseRecord` | `record_id`、`version`、`reason`、可选 `payloadPatch`、`linkedRefs` | 新版本记录 | 版本号冲突、必填字段变化、非法 `linked_refs` |
| `transitionRecord` | `record_id`、`toState`、`reason`、可选 `payloadPatch` | 状态变更后记录 | 不允许的转移、守卫失败 |
| `esignRecord` | `record_id`、`password`、`signingMeaning`、`toState`、`reason`、可选 `payloadPatch` | 带签名的记录 | 守卫要求签名但缺少签名、密码或身份不满足 |

### 错误分类

| 错误来源 | 表现 | 适用场景 |
|---|---|---|
| `UnknownObject` | 未找到对象契约 | 传入不在 OBJECT_NAMES 中的类型 |
| `RequiredFieldsMissing` | 附带缺失字段明细 | create 或 revise 后 payload 不符合契约 schema |
| `SourceBindingRequired` | 无法绑定来源 | 需要来源绑定的对象没有提供来源信息 |
| `GuardFailed` | 前置条件不满足 | 过渡守卫拒绝 |
| `SIGNATURE_REQUIRED` | 需要签名 | esign 流程被契约标记为需要签名 |
| 通用工作流错误 | 冲突 | 其它非预期工作流状态变更 |

### 章节来源

- [objects_route.rs:1-200](file://crates/qms-api/src/routes/objects.rs#L1-L200)
- [objects.rs:1-200](file://crates/qms-kernel/src/objects.rs#L1-L200)
- [object_records_migration.sql:1-52](file://migrations/20261205000003_object_records.sql#L1-L52)

## 批次基因链模块

### 节点与边

节点不使用“批号”作为主键，而是由 `site_id`、`source_system`、`lot_key` 组成。批号只是 `lot_ref` 标签，用于人类可读展示；同一批号在不同工厂或不同来源系统中仍被视为不同物理批次。

| 概念 | 关键字段 | 用途 |
|---|---|---|
| `NodeKey` | `site_id`、`source_system`、`lot_key` | 节点唯一身份 |
| `NodeRef` | `key`、`lot_ref` | 显示节点时同时携带可见批号 |
| `Lot` | `key`、`lot_ref`、`kind`、`material_ref`、`material_version`、`supplier_lot_ref`、`expiry_at` | 登记的批次实体 |
| `Edge` | `from`、`to`、`kind`、`quantity`、`unit`、`occurred_at` | 投入、拆分、混合 |
| `EdgeKind` | CONSUMPTION、SPLIT、MIX | 边的语义 |
| `LotKind` | RAW、INTERMEDIATE、FINISHED | 节点生命周期阶段 |

### 追溯算法

核心入口是 `trace_back` 和 `trace_forward`。二者都复用 `walk`，区别在于遍历方向：

- 上游追溯：以目标节点为根，沿 incoming 边回溯到所有输入。
- 下游追溯：以源节点为根，沿 outgoing 边推进到所有可能影响的完成批次。

`walk` 会做以下检查：

```mermaid
flowchart TD
    Start(["进入 walk"]) --> Visit["取出队列节点"]
    Visit --> CheckKnown{"批次是否已登记？"}
    CheckKnown -->|否| Unknown["记录 LOT_UNKNOWN"]
    CheckKnown -->|是| CheckMaterial{"是否声明物料与物料版本？"}
    CheckMaterial -->|否| MaterialMissing["记录 MATERIAL_VERSION_MISSING"]
    CheckMaterial -->|是| FlowCheck["计算投入与产出流量"]
    FlowCheck --> UnitCheck{"单位可统一吗？"}
    UnitCheck -->|否| UnitBlocker["记录单位未知或不兼容"]
    UnitCheck -->|是| ConservationCheck["比较投入量与产出量"]
    ConservationCheck --> Conserved{"产出是否不超过投入？"}
    Conserved -->|否| QuantityBlocker["记录 QUANTITY_NOT_CONSERVED"]
    Conserved -->|是| Traverse["继续向前或向后遍历"]
    Unknown --> Traverse
    MaterialMissing --> Traverse
    UnitBlocker --> Traverse
    QuantityBlocker --> Traverse
    Traverse --> End(["去重 blocker 后返回"])
```

**图表来源**
- [genealogy.rs:200-648](file://crates/qms-kernel/src/genealogy.rs#L200-L648)

### TraceResult 的输出语义

| 字段 | 含义 |
|---|---|
| `root` | 查询根节点 |
| `nodes` | 到达的节点 |
| `edges` | 经过的边 |
| `inputs` | 可标准化的投入流量 |
| `outputs` | 可标准化的产出流量 |
| `blockers` | 所有影响可信度的原因 |
| `ambiguous_lot_refs` | 当前路径中会导致批号聚合歧义的关键字 |
| `complete` | 是否没有任何 blocker |

API 层还会强制返回 `coverage`，并在任何 tracer 结果中标记 `all_safe_claim_permitted` 为假。也就是说，一条完整链路只能证明覆盖率，绝不能替代“全部安全”的最终决策。

### 常见失败分支

| 失败代码 | 触发场景 |
|---|---|
| GENEALOGY_ROOT_UNKNOWN | 根节点不在已登记批次中 |
| GENEALOGY_LOT_UNKNOWN | 边的 from 或 to 未登记 |
| GENEALOGY_SOURCE_MISSING | 上游追溯没有找到可声明来源 |
| GENEALOGY_EXPIRED_INPUT | 输入批过期后才发生消耗 |
| GENEALOGY_UNIT_UNKNOWN | 边的单位不在受支持质量或体积表中 |
| GENEALOGY_UNIT_INCOMPATIBLE | 同一个节点混合不可互转的单位 |
| GENEALOGY_MATERIAL_VERSION_MISSING | 批次没有同时填写物料号和版本 |
| GENEALOGY_MATERIAL_VERSION_MISMATCH | 同物料号混入不同版本 |
| GENEALOGY_QUANTITY_NOT_CONSERVED | 产出大于投入 |
| GENEALOGY_DOWNSTREAM_UNKNOWN | 中间产物没有下游完成批次 |

### 与对象契约的关系

`LotGenealogy` 是对象契约中的一个基础对象，其必填字段包括 `lot_ref`、`product_ref` 和 `status`。对象记录可以指向批次批号，而精确的物理批次标识落在 `genealogy_lots` 和 `genealogy_edges` 两个表中。

### 章节来源

- [genealogy.rs:1-648](file://crates/qms-kernel/src/genealogy.rs#L1-L648)
- [genealogy_route.rs:1-200](file://crates/qms-api/src/routes/genealogy.rs#L1-L200)
- [genealogy_migration.sql:1-60](file://migrations/20261205000010_genealogy.sql#L1-L60)
- [objects.rs:1-200](file://crates/qms-kernel/src/objects.rs#L1-L200)

## 交付包模块

### 可交付物集合

交付包不是简单的文件打包，而是对六个可交付物的布尔断言：

| 可交付物 | 必须具备的条件 |
|---|---|
| SOURCE_MAPPING | 每个已知来源都有映射行，且包含业务负责人、接口负责人、映射字段 |
| TEST_EVIDENCE | 每个验收门都有测试轮次与证据 |
| RECONCILIATION_REPORT | 每个来源有同步运行记录，且差异已解释 |
| RUN_SOP | 上线签字批准的操作 SOP 存在 |
| ALERT_OWNERS | 健康异常的每个来源至少有人可接收告警 |
| DATA_EXIT | 数据出口包含对象类型、只允许人工导出且启用审计 |

### DeliveryFacts 的作用

`DeliveryFacts` 是 assess 的输入视图。它集中已知来源、来源映射、验收证据、差异、同步执行、不健康来源、告警负责人、运行 SOP 和数据出口配置。deliverable 本身并不直接访问业务库细节；assessment 由事实视图推导。

### assess 的判断流程

```mermaid
flowchart TD
    Facts(["接收 DeliveryFacts"]) --> Known["归一化 known_sources"]
    Known --> Mapping["逐来源检查来源映射"]
    Mapping --> MappingOk{"映射完整？"}
    MappingOk -->|否| MissingMapping["加入 DELIVERY_SOURCE_MAPPING_*"]
    MappingOk -->|是| Reconcile["检查是否存在同步运行记录"]
    MissingMapping --> Reconcile
    Reconcile --> Reconciled{"差异是否已解释？"}
    Reconciled -->|否| Unexplained["加入差异未解释阻止项"]
    Reconciled --> Gate["遍历所有验收门"]
    Unexplained --> Gate
    Gate --> GateOk{"该门有证据？"}
    GateOk -->|否| TestEvidenceMissing["加入 TEST_EVIDENCE_MISSING"]
    GateOk -->|是| Defect["检查高风险未关闭缺陷"]
    TestEvidenceMissing --> Defect
    Defect --> HighRisk{"存在 HIGH 严重度缺陷？"}
    HighRisk -->|是| OpenDefect["加入阻塞项"]
    HighRisk -->|是| SopCheck
    HighRisk -->|否| SopCheck["检查 SOP 是否批准"]
    OpenDefect --> SopCheck
    SopCheck --> SOpApproved{"SOP 已批准？"}
    SOpApproved -->|否| RunSopNotApproved["加入 SOP 未批准"]
    SOpApproved -->|是| AlertOwners["检查异常来源告警负责人"]
    RunSopNotApproved --> AlertOwners
    AlertOwners --> OwnersOk{"有业务和接口负责人？"}
    OwnersOk -->|否| AlertOwnerMissing["加入 ALERT_OWNER_MISSING"]
    OwnersOk -->|是| DataExit["检查数据出口"]
    AlertOwnerMissing --> DataExit
    DataExit --> ExitOk{"对象类型、HUMAN_ONLY、AUDITED 是否齐全？"}
    ExitOk -->|否| DataExitIncomplete["加入 DATA_EXIT_INCOMPLETE"]
    ExitOk -->|是| Result["汇总 deliverables 与 complete"]
    DataExitIncomplete --> Result
```

**图表来源**
- [delivery.rs:200-424](file://crates/qms-kernel/src/delivery.rs#L200-L424)

### 重要约束

1. 即使高风险缺陷被豁免，仍然作为未关闭风险报告。交付包不能因商业让步而掩盖安全风险。
2. `known_sources` 会被归一化，空值和重复值不会影响阻断判断。
3. `blockers` 与 `deliverables` 同源生成，确保任一 blocked 的可交付物都能在列表中呈现 `present: false`。

### 与 genealogy 的引用约束

delivery 并不直接调用 `trace_back` 或 `trace_forward`。两者通过 data contract、同步运行和验收事实形成间接引用约束：

- genealogy 保证批次投入产出守恒和版本一致；
- delivery 保证数据来源有映射、差异已解释、告警有人管、运行 SOP 已批准、数据出口可审计；
- 如果批量数据来自某来源，该来源既要有 genealogy 边界上的正确登记，也要在 delivery package 中体现可审计的数据出入境。

因此，genealogy 表达“这一个批次从哪里来、到哪里去”，delivery 表达“这一整套数据来源和验收结果能否交给外部审阅”。

### 章节来源

- [delivery.rs:1-424](file://crates/qms-kernel/src/delivery.rs#L1-L424)
- [delivery_package_test.rs:1-200](file://crates/qms-api/tests/delivery_package.rs#L1-L200)

## 附件元信息模块

### 元信息与内容的关系

附件采用内容寻址策略：

- 数据库中保存 file_name、content_type、kind、size_bytes、content_hash。
- 二进制字节保存在对象存储中。
- content_hash 由 `content_hash(bytes)` 得到，底层为 SM3 十六进制摘要。
- 读取附件时必须再次调用 `verify_content`，而不是信任磁盘上始终不变的字节。

### 附件元信息字段

| 字段 | 说明 |
|---|---|
| `file_name` | 去两端空白后的文件名称 |
| `content_type` | 去两端空白后的 MIME 类型 |
| `kind` | IMAGE、VIDEO、DOCUMENT 或 OTHER |
| `size_bytes` | 字节长度 |
| `content_hash` | SM3 小写十六进制摘要 |

### build_metadata 输入与失败顺序

`build_metadata(file_name, content_type, kind, bytes, max_bytes)` 按固定顺序验证：

1. `file_name` 为空 → `ATTACHMENT_FILENAME_REQUIRED`
2. `content_type` 为空 → `ATTACHMENT_CONTENT_TYPE_REQUIRED`
3. `kind` 无法解析 → `ATTACHMENT_KIND_UNKNOWN`
4. `bytes` 为空 → `ATTACHMENT_EMPTY`
5. 长度超过 `MAX_ATTACHMENT_BYTES` → `ATTACHMENT_TOO_LARGE`
6. 以上都通过才计算摘要并返回 `AttachmentMetadata`

`MAX_ATTACHMENT_BYTES` 为 4 MiB；请求体的 base64 JSON 由中间件限制为 8 MiB，从而保证原始附件一定小于传输上限。

### verify_content 语义

`verify_content(bytes, expected_hash)` 重新计算摘要：

- 相等则返回成功。
- 不相等返回 `HashMismatch{expected, actual}`。
- 该错误由 API 层提升到 500 Internal Server Error，因为内容哈希不一致意味着证据可能被替换，属于后端保障范围而非正常校验失败。

### API 层的附加约束

`capture_attachment` 额外限制了以下内容：

- `object_type` 仅限于 SOURCE_RECORD、QUALITY_EVENT、CONTAINMENT_ACTION、RECALL、OBJECT_RECORD。
- 行为必须来自人类身份，或通过代理授权的人类代理人身份；纯系统连接器无权捕获证据。
- 必须先确认目标对象存在于当前租户。
- 成功后插入 attachments 表并写入审计记录。

### 章节来源

- [attachment.rs:1-162](file://crates/qms-kernel/src/attachment.rs#L1-L162)
- [attachments_route.rs:1-200](file://crates/qms-api/src/routes/attachments.rs#L1-L200)

## 证据引用模块

### EvidenceRef 的结构

`EvidenceRef` 是一个带版本的证据指针：

| 字段 | 含义 |
|---|---|
| `ref_type` | 引用类型，例如 SourceRecordVersion 或 ControlledDocument |
| `ref_id` | 不可变证据对象的 UUID |
| `version` | 证据的版本标签 |
| `payload_hash` | 可选负载哈希，可用于快速一致性检查 |

`EvidenceRefType` 直接从 `citation::RefType` 导出，因此证据引用类型与工作区中的引用类型保持一致。

### 多证据行的串联方式

一个 quality event 或其他对象可以有多个证据行。前端组件会把每行转换为 `{ refType, refId, version }`，并对值做裁剪和空值过滤。当某行的 `refId` 或 `version` 为空时，整个证据引用集合被视为无效。这个语义在对应前端测试中被显式验证：中英文切换不影响证据转换规则，空白 id 或空白 version 都会导致结果被拒绝。

证据行串起的是一条“证据链视图”，而不是内容副本。实际内容与附件一样，需要通过 `ref_type` 和 `ref_id` 定位具体证据对象；如需读取证据内容，还应配合附件模块中的 `verify_content` 保证字节未被修改。

### 章节来源

- [evidence.rs:1-17](file://crates/qms-kernel/src/evidence.rs#L1-L17)
- [evidence_ref_rows_test.tsx:1-50](file://apps/web/src/features/events/EvidenceRefRows.test.tsx#L1-L50)

## AI 证据模块

### 为什么需要独立约束

AI 生成的证据不是一个普通字符串。为了让审计能够复现当时使用了哪些模型、哪一版 prompt、哪些检索切片，`AiGeneration` 保留了输入事实，而不承诺第二次运行一定产生相同文本。

### AiGeneration 字段

| 字段 | 是否必填 | 语义 |
|---|---:|---|
| `model` | 是 | 使用的模型标识，不能为空 |
| `prompt_version` | 是 | 提示词版本，不能为空 |
| `input` | 是 | 提供给 agent 的输入文本，不能为空 |
| `rag_slices` | 否 | 检索增强返回的片段列表 |

### RagSlice 字段

| 字段 | 是否必填 | 语义 |
|---|---:|---|
| `source` | 是 | 切片来源，不能为空 |
| `text` | 是 | 切片内容，不能为空 |

### validate_ai_generation 的行为

该函数只做有效性检查，不做网络或模型调用：

1. 若 `model` 为空 → 返回 `AI_MODEL_REQUIRED`
2. 若 `prompt_version` 为空 → 返回 `AI_PROMPT_VERSION_REQUIRED`
3. 若 `input` 为空 → 返回 `AI_INPUT_REQUIRED`
4. 对所有 rag_slices 逐项检查 `source` 和 `text` 是否为空 → 分别返回 `AI_RAG_SLICE_SOURCE_REQUIRED` 或 `AI_RAG_SLICE_TEXT_REQUIRED`
5. 全部通过后返回成功

只有校验通过后，agent 的输入事实才能被视为可审计的落地证据。模型再次运行的输出是否相同，不属于模块责任。

### 与证据链的关系

AI 证据最终应成为 work-in-progress 质量事件的 draft 数据或正式记录，并通过 `EvidenceRef` 与其他证据串联。这样评审者既可以打开证据快照，也可以回放 AI generation 的事实。

### 章节来源

- [ai_evidence.rs:1-79](file://crates/qms-kernel/src/ai_evidence.rs#L1-L79)

## 工作流调度关系

quality event 工作流驱动对象创建、状态迁移和签名。六个模块的工作流角色如下：

| 模块 | 在工作流中的作用 |
|---|---|
| objects | 定义 QualityEvent 的状态集合、initial_state 和转移图；create 和 transition 均由内核契约校验 |
| attachment | 捕获图像、视频、文档等物理证据，并由哈希保证读取时的内容完整性 |
| evidence | 将证据快照引用链接进质量事件记录；多个引用形成可评审的证据链 |
| ai_evidence | 让 agent 生成的草稿可审计，避免“黑盒输出”直接进入最终审计链 |
| genealogy | 为产品批次提供追溯图；当质量事件关联 LotGenealogy 时，评审者可沿批次边查找输入与输出 |
| delivery | 不在质量事件内部流转，但在上线、审计和客户交付阶段评估整套来源与证据是否可信 |

```mermaid
stateDiagram-v2
    [*] --> AI_DRAFTED
    AI_DRAFTED --> OPEN : "创建工作流或人工确认后开启"
    OPEN --> CONTAINMENT_IN_PROGRESS : "采取控制措施"
    OPEN --> INVESTIGATION : "开始调查"
    OPEN --> CANCELLED : "取消"
    CONTAINMENT_IN_PROGRESS --> INVESTIGATION : "控制措施可转入调查"
    INVESTIGATION --> CAPA_IN_PROGRESS : "制定纠正预防措施"
    CAPA_IN_PROGRESS --> EFFECTIVENESS_REVIEW : "效果评审"
    EFFECTIVENESS_REVIEW --> CLOSED : "有效关闭"
    EFFECTIVENESS_REVIEW --> INVESTIGATION : "有效性不足时回到调查"
    CLOSED --> [*]
```

**图表来源**
- [objects.rs:1-200](file://crates/qms-kernel/src/objects.rs#L1-L200)

### 典型调度路径

1. AI agent 生成质量事件草稿，并记录 `AiGeneration`。
2. 人或流程将草案转为 OPEN 质量事件，此时 `EvidenceRef` 仍可以是空的或仅包含参考性引用。
3. 调查中上传附件，附件通过 `build_metadata` 和 `verify_content` 建立可验证的证据锚点。
4. 事件通过 `transitionRecord` 依次经历调查、CAPA、效果评审。
5. 若涉及批次，对象记录中的 `LotGenealogy` 提供 `lot_ref`，真正的物理链路则由 genealogy 表的 `genealogy_edges` 展开。
6. 上线或外部审计时，delivery package 决定是否可以把整个数据来源、测试证据和差异解释交出去。

### 章节来源

- [objects.rs:1-200](file://crates/qms-kernel/src/objects.rs#L1-L200)
- [ai_evidence.rs:1-79](file://crates/qms-kernel/src/ai_evidence.rs#L1-L79)
- [attachment.rs:1-162](file://crates/qms-kernel/src/attachment.rs#L1-L162)
- [delivery.rs:200-424](file://crates/qms-kernel/src/delivery.rs#L200-L424)

## 依赖与数据关系分析

### 模块依赖方向

qms-kernel 不依赖 axum、sqlx 或对象存储；这些只在 API 层引入。

```mermaid
graph LR
    api["qms-api 路由"] --> kernel["qms-kernel"]
    kernel --> citation["citation 类型"]
    kernel --> signature["signature 类型"]
    kernel --> gate["gate 类型"]
    api --> database["PostgreSQL 表"]
    api --> store["对象存储"]
    frontend["前端 objects.ts"] --> api
```

**图表来源**
- [qms_kernel_cargo.toml:1-22](file://crates/qms-kernel/Cargo.toml#L1-L22)
- [objects_client.ts:1-247](file://apps/web/src/shared/api/objects.ts#L1-L247)

### 数据库关系

| 表 | 作用 | 关键约束 |
|---|---|---|
| `object_records` | 对象当前记录 | tenant_id、object_type、status、version |
| `object_record_revisions` | 对象历史 | `object_record_id + version` 唯一 |
| `genealogy_lots` | 批次节点 | `(tenant_id, site_id, lot_ref)` 唯一 |
| `genealogy_edges` | 批次边 | from 与 to 索引 |
| `attachments` | 证据元数据 | 按 `content_hash` 作为寻址键写入对象存储 |

```mermaid
erDiagram
    OBJECT_RECORDS {
        uuid id PK
        uuid tenant_id FK
        text object_type
        text status
        integer version
        jsonb payload
        jsonb linked_refs
        text source_system
        text source_record_ref
        uuid created_by_actor_id FK
        text created_by_kind
        timestamptz created_at
        timestamptz updated_at
    }

    OBJECT_RECORD_REVISIONS {
        uuid id PK
        uuid tenant_id FK
        uuid object_record_id FK
        integer version
        text status
        jsonb payload
        text reason
        uuid changed_by_actor_id FK
        text changed_by_kind
        timestamptz created_at
    }

    GENEOLOGY_LOTS {
        uuid id PK
        uuid tenant_id FK
        text site_id
        text lot_ref
        text lot_kind
        text supplier_lot_ref
        timestamptz expiry_at
        text source_system
        uuid recorded_by_actor_id FK
        timestamptz created_at
    }

    GENEOLOGY_EDGES {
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
        uuid recorded_by_actor_id FK
        timestamptz created_at
    }

    ATTACHMENTS {
        uuid id PK
        uuid tenant_id FK
        text object_type
        uuid object_id FK
        text kind
        text file_name
        text content_type
        integer size_bytes
        text content_hash
        uuid captured_by_actor_id FK
        timestamptz captured_at
    }

    OBJECT_RECORDS ||--o{ OBJECT_RECORD_REVISIONS : "history"
    GENEOLOGY_EDGES }o--|| GENEOLOGY_LOTS : "from reference"
    GENEOLOGY_EDGES }o--|| GENEOLOGY_LOTS : "to reference"
```

**图表来源**
- [object_records_migration.sql:1-52](file://migrations/20261205000003_object_records.sql#L1-L52)
- [genealogy_migration.sql:1-60](file://migrations/20261205000010_genealogy.sql#L1-L60)

### 前端与路由对应关系

| 前端方法 | HTTP 端点 | 返回值 | 主要错误 |
|---|---|---|---|
| `listContracts` | `GET /api/v1/objects` | 契约列表 | 注册表错误 |
| `listRecords` | `GET /api/v1/objects/{type}/records?limit=200` | 记录数组 | 租户隔离或类型不存在 |
| `getRecord` | `GET /api/v1/objects/{type}/records/{id}` | 单条记录 | 记录不存在 |
| `createRecord` | `POST /api/v1/objects/{type}/records` | 新记录 | 必填字段或缺少 source binding |
| `reviseRecord` | `PATCH /api/v1/objects/{type}/records/{id}` | 新版本记录 | `If-Match` 版本冲突 |
| `transitionRecord` | `POST /api/v1/objects/{type}/records/{id}/transition` | 状态变更记录 | 禁止转移或守卫失败 |
| `esignRecord` | `POST /api/v1/objects/{type}/records/{id}/esign` | 带签名记录 | 签名语义或守卫失败 |

前端还负责为 create、revise、transition、esign 生成幂等键，使重试不会产生重复记录。

### 章节来源

- [objects_client.ts:1-247](file://apps/web/src/shared/api/objects.ts#L1-L247)
- [objects_route.rs:1-200](file://crates/qms-api/src/routes/objects.rs#L1-L200)
- [object_records_migration.sql:1-52](file://migrations/20261205000003_object_records.sql#L1-L52)
- [genealogy_migration.sql:1-60](file://migrations/20261205000010_genealogy.sql#L1-L60)

## 性能与安全性考虑

| 关注点 | 当前设计 | 建议 |
|---|---|---|
| 对象记录版本控制 | `version` 唯一约束配合 `If-Match` | 保持幂等键+乐观锁，避免并发覆盖 |
| 基因链追溯成本 | walk 使用 BTreeSet、VecDeque，避免环形和重复访问 | 大数据量下优先考虑分页或受限深度查询 |
| 单位换算 | 预置 mg、g、kg、t 与 mL、L、m3 的因子表 | 新增维度应显式处理基单位和容差 |
| 数量守恒 | 使用相对误差容差比较 | 可根据领域选择更严格的 tolerance |
| 附件大小 | 最大 4 MiB 原始附件 | 大视频建议先上传对象存储并回传 content_hash |
| 附件完整性 | 每次读取都应调用 `verify_content` | 不要缓存未经核实的字节 |
| genealogy 身份 | node_key 包含 site_id、source_system、lot_key | 不要用 batch number 作为 join key |
| delivery 阻断 | blockers 可逆推 deliverable | 暴露给审计时不要只显示 complete |
| AI 证据 | 固定检查 model、prompt_version、input、slice 非空 | 不应省略 rag_slices 的 source 和 text |
| 租户隔离 | SQL Row Level Security | 所有查询继续使用 begin_tenant 和 row-level isolation |
| 幂等性 | API 客户端为写操作提供随机 idempotencyKey | 服务端需基于键去重 |

[本节为通用指导，不直接分析具体源码文件，因此不列出章节来源]

## 故障排查指南

### 对象记录常见问题

| 现象 | 可能原因 | 排查方向 |
|---|---|---|
| 创建返回“未知对象” | object_type 不在 14 个内核注册名中 | 先调用 `listContracts` 核对名称 |
| 创建或修订返回必填字段缺失 | 契约 require 字段未传或 payload 被删除 | 查看契约中的 `required_fields` 和 JSON schema |
| 修订返回冲突 | `if-match` 版本不是最新 | 刷新 `getRecord` 的 version 后重试 |
| 状态转移被拒绝 | 转移不在契约 transations 中或 guard 失败 | 检查 from→to 是否在契约里 |
| esign 提示需要签名 | 该转移的 signing_meaning 不为空 | 使用正确的 password 和 signing_meaning |

### 基因链常见问题

| 现象 | 可能原因 | 排查方向 |
|---|---|---|
| root 不存在 | `genealogy_lots` 中没有该 site_id 和 lot_key | 先确认 node_key 三字段完整 |
| 节点未登记 | 边的 from 或 to 未登记为批次 | 先登记 Lot，再登记 Edge |
| 单位未知 | edge.unit 不在质量或体积表中 | 修正 unit 或使用已知 mg/g/kg/t/mL/L/m3 |
| 数量不守恒 | 产出超过投入 | 检查投入边和产出一条或多条边 |
| 物料版本不一致 | 同物料号的不同版本被 split/mix | 分离版本后再合并 |
| 上游来源未知 | 上游追溯没有可声明来源 | 补充 Raw 批次的 supplier_lot_ref |
| 下游未知 | 非 FINISHED 批次没有 downstream | 补全生产链路 |

### 交付包常见问题

| 现象 | 可能原因 | 修复 |
|---|---|---|
| 来源映射缺失 | 有数据但没有 mapping 行 | 为该 source_system 增加映射 |
| 映射不完整 | business_owner、interface_owner 或 mapped_fields 为空 | 补齐所有者和字段 |
| 差异未解释 | sync run 的 reconciled 为假 | 补充差异解释或删除异常记录 |
| 测试证据缺失 | 某个 acceptance gate 没有 round | 提交验收轮次 |
| 高风险缺陷未关闭 | severity 为 HIGH | 即使被豁免也需审计团队明确记录 |
| SOP 未批准 | GO_LIVE_SIGNOFF 未批准运行 SOP | 完成上线审批 |
| 告警负责人缺失 | unhealthy_sources 无人负责 | 完善 alert_owners 的 business_owner 和 interface_owner |
| 数据出口不完整 | 缺少 object_types 或 human_only、audited | 设置可审计的人工导出数据出口 |

### 附件与证据常见问题

| 现象 | 可能原因 | 修复 |
|---|---|---|
| 附件被拒绝 | file_name 或 content_type 为空 | 前端表单强制填写 |
| 附件过大 | 原始字节超过 4 MiB | 改为压缩或分片附件 |
| 类型未知 | kind 不在 IMAGE、VIDEO、DOCUMENT、OTHER | 使用标准类型枚举 |
| 读取时哈希不一致 | `content_hash` 与磁盘字节不符 | 标记为损坏证据并触发数据恢复流程 |
| 证据行无效 | refId 或 version 为空 | 前端应在提交前跳过空白行或拒绝整组 |
| AI 证据不可审计 | 缺少 model、prompt_version、input 或 slice 信息 | 使用 `validate_ai_generation` 拦截 |

### 章节来源

- [objects_route.rs:1-200](file://crates/qms-api/src/routes/objects.rs#L1-L200)
- [genealogy.rs:200-648](file://crates/qms-kernel/src/genealogy.rs#L200-L648)
- [delivery.rs:200-424](file://crates/qms-kernel/src/delivery.rs#L200-L424)
- [attachment.rs:1-162](file://crates/qms-kernel/src/attachment.rs#L1-L162)
- [ai_evidence.rs:1-79](file://crates/qms-kernel/src/ai_evidence.rs#L1-L79)

## 结论

这套模块的价值在于用明确的契约和确定性规则，把对象生命周期、批次溯源、交付可信性和证据完整性彼此解耦又互相印证：

- objects 提供单一对象契约源，确保状态机、转移、必填字段和 schema 不随 API 请求漂移。
- genealogy 用复合 node_key 保证批次不会被批号误合并，并用阻断器拒绝数量不守恒、版本混用和源头缺失。
- delivery 把零散事实汇总成六项可交付断言，明确告诉审阅者“现在能交什么、不能交什么”。
- attachment 把内容地址与数据库摘要配对，并把篡改检测的责任放在每次读取上。
- evidence 用不可变引用串起多个证据，但不复制内容。
- ai_evidence 保证 agent 输出背后至少留有可复现实务事实。

对于使用者而言，最重要的三条经验是：不要拿 `complete: true` 代替“全部安全”；不要相信一次读取的字节而没有重新计算哈希；不要在对象契约或 genealogy 节点缺失的情况下假设数据链条已经闭合。

[本节为总结性内容，不直接分析具体源码文件，因此不列出章节来源]