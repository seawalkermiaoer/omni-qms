# 供应方准入与合约关系（Contract / Contract Manufacturing / Responsibility）

<cite>
**本文引用的文件**
- [contract.rs](file://crates/qms-kernel/src/contract.rs)
- [contract_manufacturing.rs](file://crates/qms-kernel/src/contract_manufacturing.rs)
- [responsibility.rs](file://crates/qms-kernel/src/responsibility.rs)
- [routes/contract.rs](file://crates/qms-api/src/routes/contract.rs)
- [routes/contract_manufacturing.rs](file://crates/qms-api/src/routes/contract_manufacturing.rs)
- [routes/responsibility.rs](file://crates/qms-api/src/routes/responsibility.rs)
- [routes/mod.rs](file://crates/qms-api/src/routes/mod.rs)
- [lib.rs](file://crates/qms-api/src/lib.rs)
- [routes/source.rs](file://crates/qms-api/src/routes/source.rs)
- [routes/sync.rs](file://crates/qms-api/src/routes/sync.rs)
- [routes/delivery.rs](file://crates/qms-api/src/routes/delivery.rs)
</cite>

## 目录

1. [文档定位](#文档定位)
2. [模块与数据模型概览](#模块与数据模型概览)
3. [核心数据结构与校验规则](#核心数据结构与校验规则)
4. [对外接口契约](#对外接口契约)
5. [供应链责任判定流程](#供应链责任判定流程)
6. [委托制造场景下的三方协同](#委托制造场景下的三方协同)
7. [模块依赖图与数据流](#模块依赖图与数据流)
8. [前端界面与后端路由映射](#前端界面与后端路由映射)
9. [错误类型与常见问题](#错误类型与常见问题)
10. [性能特征与优化建议](#性能特征与优化建议)
11. [使用检查清单](#使用检查清单)
12. [结论](#结论)

## 文档定位

这三个模块共同描述供应链上游的“准入—委托制造—责任归属”关系：

| 模块 | 解决的问题 | 责任主体视角 |
|---|---|---|
| `qms-kernel::contract` | 定义上游数据必须满足的完整性、字段类型、同步延迟和历史信息范围 | 租户作为数据消费者与数据提供方之间的契约制定者 |
| `qms-kernel::contract_manufacturing` | 记录委托方与受托方各自的保留职责、合规报告期限、标签依据与召回法定归属 | 委托方与受托方各自保留一份可审计的记录 |
| `qms-kernel::responsibility` | 把源系统数据集映射到业务所有者、接口所有者、权限范围、质量用途、留存要求与风险等级 | 平台需要明确“谁为这个数据源负责” |

它们不是独立的配置表，而是质量事件的输入前件。一个对象的质量决策，通常必须先通过来源数据合同就绪性检查；而在发生偏差时，责任矩阵决定向哪些人升级，委托制造条款则说明该批次应由哪一方向监管机构承担相应义务。

## 模块与数据模型概览

```mermaid
graph TB
    Contract["数据契约<br/>DataContract"]
    Assessment["契约评估结果<br/>ContractAssessment"]
    Responsibility["来源责任矩阵<br/>SourceResponsibility"]
    Escalation["升级责任<br/>Escalation"]
    Agreement["委托制造协议<br/>PartyRole / ReportObligation"]

    Responsibility --> Escalation
    Contract --> Assessment
    Assessment --> Escalation
    Agreement --> Responsibility

    Contract -. "readiness 诊断" .-> Contract
    Responsibility -. "owner 查询" .-> Contract
```

**图表来源**
- [contract.rs:60-93](file://crates/qms-kernel/src/contract.rs#L60-L93)
- [contract.rs:425-575](file://crates/qms-kernel/src/contract.rs#L425-L575)
- [responsibility.rs:49-90](file://crates/qms-kernel/src/responsibility.rs#L49-L90)
- [responsibility.rs:201-257](file://crates/qms-kernel/src/responsibility.rs#L201-L257)
- [contract_manufacturing.rs:22-40](file://crates/qms-kernel/src/contract_manufacturing.rs#L22-L40)

### DataContract：对象契约声明

`DataContract` 声明某一套上游数据来源必须满足的最小条件。关键字段包括：

| 字段 | 含义 | 约束要点 |
|---|---|---|
| `source_system` | 来源系统标识 | 必填，不能为空 |
| `dataset` | 数据集名称 | 必填，不能为空 |
| `risk_level` | 数据风险等级 | LOW、MEDIUM、HIGH、CRITICAL |
| `required_fields` | 必须存在的字段路径 | 至少一项，路径不可重复且不能为空 |
| `mapped_fields` | 映射能解释的负载路径 | 至少一项，路径不可重复且不能为空 |
| `denominator` | 完整度比率分母口径 | DECLARED_RECORDS 或 INGESTED_RECORDS |
| `minimum_completeness_bps` | 最低完整度，基点单位 | 取值范围为 1 到 10 000 |
| `max_age_seconds` | 最大允许数据延迟 | HIGH/Critical 风险时必须提供，且必须为正数 |
| `history_from`、`history_to` | 历史数据覆盖范围 | `history_to` 不能早于 `history_from` |
| `version_scheme` | 变更识别方案 | 默认 SOURCE_VERSION；若为 PAYLOAD_DIGEST，则表明来源无版本 |

验证器还会强制“必需字段必须存在于 mapped_fields 中”。这是一个有意的设计：如果某个字段是质量决策所需，但当前映射无法产生它，则契约本身就不被接受，而不是在入库后再静默失败。

### DataContract 校验流程

```mermaid
flowchart TD
    Start(["接收 DataContract"]) --> CheckSource["校验 source_system"]
    CheckSource --> CheckDataset["校验 dataset"]
    CheckDataset --> CheckRequiredFields["校验 required_fields 非空"]
    CheckRequiredFields --> CheckMappedFields["校验 mapped_fields 非空"]
    CheckMappedFields --> MapPathCheck["逐个校验映射路径<br/>唯一性与非空"]
    MapPathCheck --> RequiredPathCheck["逐个校验必填路径<br/>唯一性与非空"]
    RequiredPathCheck --> RequiredFieldMapped{"必填字段<br/>是否在映射字段中？"}
    RequiredFieldMapped -->|否| RejectNotMapped["拒绝并返回未映射错误"]
    RequiredFieldMapped -->|是| CompletenessThreshold{"完整度阈值<br/>是否在 1 到 10000 之间？"}
    CompletenessThreshold -->|否| RejectCompleteness["拒绝并返回阈值错误"]
    CompletenessThreshold --> LatencyCheck{"延迟是否合法？"}
    LatencyCheck --> HistoryRangeCheck["校验历史范围顺序"]
    HistoryRangeCheck --> Valid(["校验通过"])
    RejectNotMapped --> End(["结束"])
    RejectCompleteness --> End
```

**图表来源**
- [contract.rs:208-290](file://crates/qms-kernel/src/contract.rs#L208-L290)

### ContractManufacturing：委托制造协议

`contract_manufacturing.rs` 没有使用单一大对象代表整个商业协议，而是按职责拆解：

| 概念 | 结构或函数 | 语义 |
|---|---|---|
| 协议双方角色 | `PartyRole` | PRINCIPAL 或 CONTRACTOR |
| 工作日判断 | `is_working_day` | 周一到周五，除非日期被列入假日 |
| 报告期限计算 | `working_day_deadline` | 从变化发生时间起计算 n 个工作日截止时间 |
| 合规报告状态 | `ReportStatus` | Pending、Reported、Overdue |
| 报告义务 | `ReportObligation` | 记录监管方引用、变化时间、到期时间和上报时间 |
| 双方确认 | `both_parties_confirmed` | 委托方与受托方都必须确认 |
| 法定召回归属 | `recall_party` | 法定召回责任始终归委托方 |
| 标签责任依据 | `label_duty_basis` | 依据时间选择 113 号令或 113 号+100 号令 |

其中最重要的法规约束由 `recall_party` 表达：即使协议写明由受托方承担召回配合义务，法定的召回责任也不能通过合同转移。同样地，标签义务也不得延后到较晚的法规依据。

### Responsibility：来源责任矩阵

`SourceResponsibility` 描述某个数据源的最终责任人。它的每个字段都是质量决策的基础：

| 字段 | 用途 |
|---|---|
| `source_system` | 来源系统 |
| `dataset` | 数据集 |
| `master_system` | 主数据所属系统 |
| `business_owner` | 业务所有者 |
| `interface_owner` | 接口所有者 |
| `access_scope` | 数据访问范围 |
| `quality_purpose` | 用于什么质量目的 |
| `retention_requirement` | 保存期要求 |
| `risk_level` | 风险等级 |

`validate_responsibility` 会检查所有字段去掉空白后都不为空。其原因是：一条没有明确负责人的记录不能被用来证明质量决策有效，也没有人可以升级。

### Escalation：故障升级目标

当来源健康出现问题时，平台不能只记录仪表盘告警，而应能给出具体升级对象。`EscalationReason` 支持以下原因：

| 原因 | 触发条件 |
|---|---|
| UNRECONCILED_RUN | 存在未对账同步任务 |
| NEVER_SYNCED | 从未同步 |
| EVIDENCE_STALE | 证据超过约定年龄 |
| CONTRACT_NOT_READY | 已接入数据不满足数据契约 |

`escalation_for` 的输入是一个来源同步健康状况和可选的责任记录。如果没有责任记录，函数返回 `None`；调用方因此知道“没有负责人可升级”，而不是得到一个空的负责人列表。

**本节来源**
- [contract.rs:18-93](file://crates/qms-kernel/src/contract.rs#L18-L93)
- [contract.rs:208-290](file://crates/qms-kernel/src/contract.rs#L208-L290)
- [contract_manufacturing.rs:17-153](file://crates/qms-kernel/src/contract_manufacturing.rs#L17-L153)
- [responsibility.rs:12-90](file://crates/qms-kernel/src/responsibility.rs#L12-L90)
- [responsibility.rs:190-257](file://crates/qms-kernel/src/responsibility.rs#L190-L257)

## 核心数据结构与校验规则

### 关键字段分组

```mermaid
classDiagram
    class SourceResponsibility {
        +String source_system
        +String dataset
        +String master_system
        +String business_owner
        +String interface_owner
        +String access_scope
        +String quality_purpose
        +String retention_requirement
        +RiskLevel risk_level
    }

    class DataContract {
        +String source_system
        +String dataset
        +RiskLevel risk_level
        +Vec~RequiredField~ required_fields
        +Vec~String~ mapped_fields
        +CompletenessDenominator denominator
        +i64 minimum_completeness_bps
        +Option~i64~ max_age_seconds
        +Option~DateTime~ history_from
        +Option~DateTime~ history_to
        +ChangeScheme version_scheme
    }

    class ContractAssessment {
        +CompletenessDenominator denominator_basis
        +Option~i64~ denominator
        +i64 assessed_records
        +i64 complete_records
        +Option~i64~ completeness_bps
        +Vec~FieldAnomaly~ field_anomalies
        +Vec~String~ unmapped_fields
        +Vec~ReadinessGap~ gaps
        +is_ready() bool
    }

    class SourceSyncHealth {
        +FreshnessStatus freshness
        +Vec~String~ unreconciled_runs
        +Vec~ReadinessGap~ contract_gaps
    }

    SourceResponsibility --> RiskLevel
    DataContract --> RiskLevel
    ContractAssessment --> DataContract
    SourceSyncHealth --> ContractAssessment
```

**图表来源**
- [responsibility.rs:49-90](file://crates/qms-kernel/src/responsibility.rs#L49-L90)
- [contract.rs:60-93](file://crates/qms-kernel/src/contract.rs#L60-L93)
- [contract.rs:340-375](file://crates/qms-kernel/src/contract.rs#L340-L375)

### 校验规则对照表

| 校验点 | 位置 | 失败后果 |
|---|---|---|
| 来源系统为空 | `validate_contract`、`validate_responsibility` | 对应 REQUIREMENT 类错误 |
| 数据集为空 | `validate_contract`、`validate_responsibility` | 对应 REQUIREMENT 类错误 |
| 必填字段为空数组 | `validate_contract` | CONTRACT_REQUIRED_FIELDS_REQUIRED |
| 映射字段为空数组 | `validate_contract` | CONTRACT_MAPPED_FIELDS_REQUIRED |
| 字段路径为空 | `validate_contract` | CONTRACT_FIELD_PATH_REQUIRED / CONTRACT_MAPPED_FIELD_PATH_REQUIRED |
| 字段路径重复 | `validate_contract` | CONTRACT_FIELD_DUPLICATED / CONTRACT_MAPPED_FIELD_DUPLICATED |
| 必填字段未在映射中出现 | `validate_contract` | CONTRACT_REQUIRED_FIELD_NOT_MAPPING 错误 |
| 完整度阈值不在 1–10000 | `validate_contract` | CONTRACT_COMPLETENESS_THRESHOLD_INVALID |
| HIGH/Critical 风险缺少 `max_age_seconds` | `validate_contract` | CONTRACT_LATENCY_REQUIRED |
| 延迟为非正数 | `validate_contract` | CONTRACT_LATENCY_INVALID |
| `history_to` 早于 `history_from` | `validate_contract` | CONTRACT_HISTORY_RANGE_INVERTED |
| 版本方案非法 | API 层解析阶段 | CONTRACT_VERSION_SCHEME_INVALID |
| 风险等级非法 | 多个模块 | 各自对应的 INVALID 错误 |
| 数据契约不满足 | `assess_contract` | ReadinessGap 不表示契约错误，表示未就绪 |

### 契约就绪性评估

`assess_contract` 的输入是被评估的来源负载记录集合、可选的申报记录数和实际时间覆盖范围。输出不是简单布尔值，而是带细节的 `ContractAssessment`：

- `denominator_basis` 显示完整度以哪种口径计算。
- `denominator` 可能为空；未指定同步任务时使用申报记录数口径时，该值为空，此时 readiness 会返回分母未知缺口。
- `complete_records` 统计的是所有必填字段都没有异常的记录数量。
- `field_anomalies` 包含缺失、空值和类型错误三类异常样例。
- `unmapped_fields` 列出负载中存在但未被映射声明的字段路径。
- `gaps` 汇总当前不满足的条件；`is_ready()` 只在缺口为空时返回真。

### 字段值解析算法

`resolve` 会把字符串路径拆成段并逐层进入负载对象。它还支持形如 `items[].name` 的数组展开形式：当路径末尾为 `[]` 且对应值是长度大于零的数组时，会为数组每一项继续向下匹配；空数组会被视为缺失值。这一处理直接影响了“字段缺失 vs 字段为空 vs 类型错误”的判断分支。

### 完整度计算

对于 INGESTED_RECORDS 口径，分母是实际取到的记录数量；对于 DECLARED_RECORDS 口径，只有成功读取到同步任务中的申报行数时才使用它。完整度按比例转换为基点：`完整记录数 × 10 000 ÷ 分母`，并被限制在 10 000 以内。

**本节来源**
- [contract.rs:208-290](file://crates/qms-kernel/src/contract.rs#L208-L290)
- [contract.rs:425-575](file://crates/qms-kernel/src/contract.rs#L425-L575)
- [responsibility.rs:190-257](file://crates/qms-kernel/src/responsibility.rs#L190-L257)

## 对外接口契约

### 数据契约端点

| 方法 | 路由 | 授权动作 | 行为 |
|---|---|---|---|
| GET | `/api/v1/source-contracts` | SOURCE_CONTRACT 读取 | 返回租户内全部数据契约 |
| PUT | `/api/v1/source-contracts/{source_system}` | SOURCE_CONTRACT 写记录 | 创建或覆盖契约 |
| GET | `/api/v1/source-contracts/{source_system}/readiness` | SOURCE_CONTRACT 读取 | 评估契约就绪性 |

`set_source_contract` 有两个重要安全特性：

1. 只有人类身份可以设置数据契约。Agent 或连接器只能触发安全审计日志，而不能写入。
2. 请求可以包含 dry_run 标记，仅返回渲染后的契约形状而不持久化。

读健康诊断支持可选 `sync_run_id`。当省略它时，评估会扫描该系统下所有已导入记录；同时由于无法确定真实申报行数，分母会显示为未知。

### 来源责任端点

| 方法 | 路由 | 授权动作 | 行为 |
|---|---|---|---|
| GET | `/api/v1/source-responsibilities` | SOURCE_RESPONSIBILITY 读取 | 列出租户内的来源责任矩阵 |
| PUT | `/api/v1/source-responsibilities/{source_system}` | SOURCE_RESPONSIBILITY 写记录 | 创建或覆盖责任矩阵条目 |

同样强制人类身份，并先做参数校验再通过 `validate_responsibility`。

### 委托制造端点

`contract_manufacturing.rs` 暴露的主要操作集中在协议生命周期上：

| 方法 | 路由 | 授权动作 | 主要输入 |
|---|---|---|---|
| POST | `/api/v1/contract-manufacturing/agreements` | ManagePartyBinding | agreement_ref、quality_agreement_ref、contracted_at、principal、contractor、可选 product_ref 与 contractual_recall_party |
| GET | `/api/v1/contract-manufacturing/agreements` | 读取相关权限 | limit 分页 |
| GET | `/api/v1/contract-manufacturing/agreements/{id}` | 读取相关权限 | 协议详情 |
| POST | `/api/v1/contract-manufacturing/agreements/{id}/confirmations` | 协议确认 | party_role、actor_id、retained_copy_ref、confirmed_at |
| POST | `/api/v1/contract-manufacturing/agreements/{id}/evidence` | 上传证据 | evidence_kind、ref_id、version、party_role |
| POST | `/api/v1/contract-manufacturing/agreements/{id}/report-obligations` | 创建报告义务 | regulator_ref、change_kind、holidays、change_at |
| GET | `/api/v1/contract-manufacturing/report-obligations` | 读取相关权限 | 分页查看合规报告义务 |
| POST | `/api/v1/contract-manufacturing/report-obligations/{id}/submit` | 提交报告 | reported_at、report_ref |

协议创建时会校验：

- principal 与 contractor 必须是 tenant 内真实存在的 active actor。
- 同一 actor 不得同时代表协议两侧。
- agent 不能作为 party。
- 冲突的业务标识会返回冲突错误，而不是静默覆盖。

协议响应中的 `recall_responsible_party` 永远基于 `recall_party` 计算，因此即使请求传入了其他契约方主张，API 仍然统一返回委托方。

### 责任归属读取函数

除了 HTTP 端点，`load_responsibility` 是模块内部的共享查询能力。它由 sync、delivery 等其它 route 调用，根据 `tenant_id` 和 `source_system` 查回 `SourceResponsibility`。

**本节来源**
- [routes/contract.rs:140-210](file://crates/qms-api/src/routes/contract.rs#L140-L210)
- [routes/contract.rs:300-400](file://crates/qms-api/src/routes/contract.rs#L300-L400)
- [routes/contract.rs:445-492](file://crates/qms-api/src/routes/contract.rs#L445-L492)
- [routes/responsibility.rs:67-120](file://crates/qms-api/src/routes/responsibility.rs#L67-L120)
- [routes/responsibility.rs:120-231](file://crates/qms-api/src/routes/responsibility.rs#L120-L231)
- [routes/contract_manufacturing.rs:245-400](file://crates/qms-api/src/routes/contract_manufacturing.rs#L245-L400)

## 供应链责任判定流程

### 三层前置关系

```mermaid
graph LR
    SubA["责任矩阵"]
    SubB["来源数据契约"]
    SubC["委托制造协议"]

    QualityEvent["质量事件或放行决策"]
    Owners["业务所有者<br/>接口所有者"]
    Regulator["监管机构<br/>报告义务"]
    ProductLot["产品批号<br/>来源记录"]

    Responsibility --> Ownership["负责人查找"]
    Contract --> Readiness["数据就绪性"]
    Agreement --> Obligations["合规报告"]

    Ownership --> QualityEvent
    Readiness --> QualityEvent
    Obligations --> Regulator
    Responsibility --> ProductLot
    Agreement --> ProductLot
```

**图表来源**
- [routes/sync.rs:512-556](file://crates/qms-api/src/routes/sync.rs#L512-L556)
- [routes/sync.rs:943-956](file://crates/qms-api/src/routes/sync.rs#L943-L956)
- [routes/responsibility.rs:67-120](file://crates/qms-api/src/routes/responsibility.rs#L67-L120)
- [routes/contract.rs:445-492](file://crates/qms-api/src/routes/contract.rs#L445-L492)

### 责任归属判定的决策序列

1. **确定数据来源：** 质量事件通常附带来源系统、批号或源记录标识。这些标识需要先落到责任矩阵上。
2. **查责任矩阵：** 使用 `source_system` 查询 `SourceResponsibility`。若不存在，`escalation_for` 返回 `None`，调用方不能假装找到负责人。
3. **查数据契约：** 用同一个 `source_system` 查 `DataContract`。若不存在，来源就绪性查询应先返回 NOT_FOUND。
4. **评估契约就绪性：** 评估器统计必填字段异常、未映射字段、历史覆盖范围和完整度缺口。
5. **合并来源健康：** 未对账任务、从未同步、证据过期以及契约缺口会被合成 `EscalationReason`。
6. **生成升级对象：** 只有存在至少一个原因时，才包装进 `Escalation`，并带入 `business_owner` 与 `interface_owner`。
7. **决定放行结果：** 如果契约不准备就绪，对象不应获得正向质量放行；后续质量事件应引用这些缺口，而不是静默接受该批数据。

### 责任矩阵如何把特定 lot/source 记录归因到实际主体

当前实现并未在 `SourceResponsibility` 中建立“每条记录”的直接所有权索引；归属是通过 `(tenant_id, source_system)` 完成的粗粒度声明。也就是说：

| 维度 | 归因方式 |
|---|---|
| 数据来源 | `source_system` + `dataset` |
| 业务归属 | `business_owner` |
| 系统集成责任 | `interface_owner` |
| 质量用途 | `quality_purpose` |
| 风险影响 | `risk_level` |
| 保存期要求 | `retention_requirement` |
| 主数据边界 | `master_system` |

因此，“特定批号”的责任主体首先要能落入该来源系统的业务边界；然后由该平台的质量或合规流程，结合 `quality_purpose`、`retention_requirement` 与业务上下文进一步决定该批号的处置。若未来需要更细粒度的产品级责任人，应在维护来源责任矩阵的职责之上扩展独立的产品责任绑定层，而不是在 `SourceResponsibility` 中塞入难以索引的批号数组。

### 委托制造如何影响合规报告与标签依据

委托制造不负责改写法律上的召回主体，但它会影响：

- 哪个监管方收到报告。
- 报告截止日期的计算方式。
- 标签审核版本。
- 委托方的生产监督、受托方的出厂检验证据要求。
- 双方在同一协议下各自保留副本并提交确认。

`label_duty_basis` 会按时间点判断适用依据。2026年12月1日之前没有任何标签依据；自该日期起使用第113号令；自2027年3月16日起合并为第113号令加第100号令。这意味着不能通过协议提前把现有标签责任推迟到较晚的依据。

### 质量事件如何引用责任归属

质量事件的创建与流转不会直接修改这三个领域对象，但它们必须消费其结果：

| 阶段 | 数据来源 | 产物 |
|---|---|---|
| 同步与健康诊断 | 来源记录、契约、责任矩阵 | 契约缺口与升级目标 |
| 交付与来源健康 | 来源系统、契约就绪性 | 含 `responsibility` 和升级信息 |
| 委托制造协议变更 | `ReportObligation.change_at` | 新增待上报、逾期或缺失的义务 |
| 质量问题追溯 | `product_ref`、来源批号 | 委托方、受托方及报告义务 |
| 合规报告 | `regulator_ref`、`report_ref`、`reported_at` | 报告状态 Pending／Reported／Overdue |

**本节来源**
- [responsibility.rs:201-257](file://crates/qms-kernel/src/responsibility.rs#L201-L257)
- [contract.rs:425-575](file://crates/qms-kernel/src/contract.rs#L425-L575)
- [contract_manufacturing.rs:41-153](file://crates/qms-kernel/src/contract_manufacturing.rs#L41-L153)
- [routes/sync.rs:943-956](file://crates/qms-api/src/routes/sync.rs#L943-L956)
- [routes/delivery.rs:56-72](file://crates/qms-api/src/routes/delivery.rs#L56-L72)

## 委托制造场景下的三方协同

### 三方角色

```mermaid
sequenceDiagram
    participant Principal as "委托方 actor"
    participant Contractor as "受托方 actor"
    participant Api as "委托制造 API"
    participant Kernel as "qms-kernel"
    participant Regulator as "监管机构"

    Api->>Kernel: validate_party_actor(principal)
    Api->>Kernel: validate_party_actor(contractor)
    Api->>Api: 防止同一 actor 代表两边
    Api->>Kernel: insert contract_agreement
    Kernel-->>Api: agreement_id
    Api->>Api: insert principal binding
    Api->>Api: insert contractor binding
    Api->>Kernel: create report obligations per party
    Note over Api,Kernel: 报告截止日期按工作日计算
    Contractor->>Api: POST confirmations
    Principal->>Api: POST confirmations
    Api->>Kernel: both_parties_confirmed
    Kernel-->>Api: true or false
    Api->>Regulator: submit report obligation
    Regulator-->>Api: report_ref
    Note over Principal,Regulator: 法定召回责任仍为委托方
```

**图表来源**
- [routes/contract_manufacturing.rs:245-400](file://crates/qms-api/src/routes/contract_manufacturing.rs#L245-L400)
- [routes/contract_manufacturing.rs:745-833](file://crates/qms-api/src/routes/contract_manufacturing.rs#L745-L833)
- [contract_manufacturing.rs:99-153](file://crates/qms-kernel/src/contract_manufacturing.rs#L99-L153)

### 委托制造的三个关键规则

| 规则 | 实现位置 | 为什么需要 |
|---|---|---|
| 一方确认不代表另一方确认 | `both_parties_confirmed` | 避免某一方替对方背书 |
| 法定召回责任不可通过合同转移 | `recall_party` | 法规义务必须由委托方承担 |
| 标签责任不可延后至较晚法规 | `label_duty_basis` | 已生效义务的效力不受事后协议拖延 |

### 工作日历与报告截止日

`working_day_deadline` 每天递增一天，只对工作日计数，并考虑外部传入的假日列表。循环上限为 4000，这是为了覆盖长期假日安排的情况，而非固定天数。这避免了在未确认监管机构日历时自行缩短法定时限。

### 委托制造与质量事件的关系

当一批商品属于委托制造协议时，质量事件应记录：

- `agreement_ref` 或 `product_ref`。
- 创建事件时的责任委托方。
- 是否存在未履行或未过期的报告义务。
- 事件是否涉及标签内容。
- 是否需要向两个不同监管方分别报告。

注意代码注释明确指出：协议中的召回责任主张只是可追溯记录，不会改变法定主体。这是 API 层显式遵守的行为，而不是测试期望。

**本节来源**
- [contract_manufacturing.rs:41-153](file://crates/qms-kernel/src/contract_manufacturing.rs#L41-L153)
- [routes/contract_manufacturing.rs:245-400](file://crates/qms-api/src/routes/contract_manufacturing.rs#L245-L400)

## 模块依赖图与数据流

```mermaid
graph TB
    subgraph ApiLayer["API 路由层"]
        ContractRoute["contract.rs"]
        CMRoute["contract_manufacturing.rs"]
        RespRoute["responsibility.rs"]
        SyncRoute["sync.rs"]
        DeliveryRoute["delivery.rs"]
        SourceRoute["source.rs"]
    end

    subgraph Kernel["qms-kernel"]
        Contract["contract"]
        CM["contract_manufacturing"]
        Resp["responsibility"]
    end

    ContractRoute --> Contract
    ContractRoute --> Resp
    CMRoute --> CM
    SyncRoute --> Resp
    SyncRoute --> Contract
    DeliveryRoute --> Resp
    DeliveryRoute --> Contract

    Contract --> Resp
    CM --> Resp
```

**图表来源**
- [routes/contract.rs:33-38](file://crates/qms-api/src/routes/contract.rs#L33-L38)
- [routes/responsibility.rs:12-25](file://crates/qms-api/src/routes/responsibility.rs#L12-L25)
- [routes/contract_manufacturing.rs:12-18](file://crates/qms-api/src/routes/contract_manufacturing.rs#L12-L18)
- [routes/sync.rs:27-29](file://crates/qms-api/src/routes/sync.rs#L27-L29)
- [routes/delivery.rs:27-29](file://crates/qms-api/src/routes/delivery.rs#L27-L29)
- [lib.rs:37-40](file://crates/qms-api/src/lib.rs#L37-L40)
- [mod.rs:10-27](file://crates/qms-api/src/routes/mod.rs#L10-L27)

### API 路由注册

`routes/mod.rs` 通过 `pub mod` 显式声明 `contract`、`contract_manufacturing` 和 `responsibility`。`lib.rs` 再把这些模块挂载到 Axum Router，并为 responsibility 挂载列表与设置路由。

### 数据流顺序

1. 上游系统导入记录，形成 `source_records` 和 `source_record_versions`。
2. 同步运行写入 `source_sync_runs`，其中可能携带 `declared_record_count`。
3. `GET /source-contracts` 读取租户声明的数据契约。
4. `GET /source-contracts/{source_system}/readiness` 读取契约、加载最新记录、拉取申报数并调用 `assess_contract`。
5. 同步健康检查读取责任矩阵，并调用 `escalation_for` 生成升级目标。
6. 委托制造协议创建后，为每方生成报告义务，并由各自 actor 提交确认和监管报告。
7. 质量事件和对象放行链路消费这些结果，不得绕过契约就绪性或责任人缺失的检查。

**本节来源**
- [routes/contract.rs:140-180](file://crates/qms-api/src/routes/contract.rs#L140-L180)
- [routes/contract.rs:445-492](file://crates/qms-api/src/routes/contract.rs#L445-L492)
- [routes/sync.rs:943-956](file://crates/qms-api/src/routes/sync.rs#L943-L956)
- [routes/responsibility.rs:67-120](file://crates/qms-api/src/routes/responsibility.rs#L67-L120)

## 前端界面与后端路由映射

| 前端功能域 | 推荐页面位置 | 后端路由 | 输入键或参数 | 输出重点 |
|---|---|---|---|---|
| 来源数据契约列表 | contracts | `GET /api/v1/source-contracts` | 无 | items 与 total |
| 设置数据契约 | contracts/:name | `PUT /api/v1/source-contracts/{source_system}` | dataset、risk_level、required_fields、mapped_fields、denominator、minimum_completeness_bps、max_age_seconds、history_from、history_to | dry_run 标志与契约 JSON |
| 契约就绪性检查 | contracts/:name 的健康区 | `GET /api/v1/source-contracts/{source_system}/readiness` | optional `sync_run_id` | gaps、failure_samples、ready |
| 来源责任矩阵 | documents 或 source-responsories 页面 | `GET /api/v1/source-responsibilities` | 无 | 所有来源的 owner 与风险等级 |
| 维护来源责任 | documents 或 source-responsories/:system | `PUT /api/v1/source-responsibilities/{source_system}` | dataset、master_system、business_owner、interface_owner、access_scope、quality_purpose、retention_requirement、risk_level | human_only 与 dry_run 保护 |
| 委托制造协议 | contracts / contract-manufacturing | `POST /api/v1/contract-manufacturing/agreements` | principal、contractor、agreement_ref、quality_agreement_ref、contracted_at | agreement_id、status、recalls_responsible_party |
| 协议确认 | contract-manufacturing | `POST /api/v1/contract-manufacturing/agreements/{id}/confirmations` | party_role、actor_id | both_parties_confirmed |
| 证据管理 | contract-manufacturing | `POST /api/v1/contract-manufacturing/agreements/{id}/evidence` | evidence_kind、party_role | duty_basis |
| 合规报告义务 | contract-manufacturing | `POST /api/v1/contract-manufacturing/agreements/{id}/report-obligations` | change_at、regulator_ref、holidays | due_at、status |
| 报告提交 | contract-manufacturing | `POST /api/v1/contract-manufacturing/report-obligations/{id}/submit` | reported_at、report_ref | Updated status |

### objects/:name 的定位

仓库中 `objects` 路由主要负责对象类型、记录与审批流。`/api/v1/contracts/objects/{name}` 出现在 platform 路由的 OpenAPI 注释中，但目前可见的实现侧重健康与文档，并非本专题中的三个内核对象主 CRUD 入口。因此建议在 UI 中：

- 把 `/api/v1/contracts/objects/{name}` 视为契约相关元数据的平台聚合点。
- 把实际的契约写入放入 `/api/v1/source-contracts/:name`。
- 把委托制造协议单独放在 `/api/v1/contract-manufacturing/agreements`。
- 把责任矩阵放在 `/api/v1/source-responsibilities`。

这样既保留 platform 聚合命名空间，又避免三个语义不同的领域共用同一个模糊对象名。

**本节来源**
- [routes/mod.rs:76-86](file://crates/qms-api/src/routes/mod.rs#L76-L86)
- [lib.rs:37-40](file://crates/qms-api/src/lib.rs#L37-L40)
- [routes/platform.rs:79](file://crates/qms-api/src/routes/platform.rs#L79)
- [routes/platform.rs:128](file://crates/qms-api/src/routes/platform.rs#L128)

## 错误类型与常见问题

### 契约相关错误

| 错误码 | 来源 | 修复建议 |
|---|---|---|
| CONTRACT_SOURCE_SYSTEM_REQUIRED | 契约验证器 | 填写有效的来源系统 |
| CONTRACT_DATASET_REQUIRED | 契约验证器 | 填写数据集名称 |
| CONTRACT_RISK_LEVEL_INVALID | 契约验证器 | 使用 LOW、MEDIUM、HIGH 或 CRITICAL |
| CONTRACT_REQUIRED_FIELDS_REQUIRED | 契约验证器 | 至少声明一个必填字段 |
| CONTRACT_FIELD_PATH_REQUIRED | 契约验证器 | 必填字段路径不可为空 |
| CONTRACT_FIELD_KIND_INVALID | 契约验证器 | TEXT、NUMBER、TIMESTAMP、BOOLEAN |
| CONTRACT_FIELD_DUPLICATED | 契约验证器 | 移除重复必填字段 |
| CONTRACT_MAPPED_FIELDS_REQUIRED | 契约验证器 | 声明能解释的负载字段 |
| CONTRACT_MAPPED_FIELD_PATH_REQUIRED | 契约验证器 | 映射字段路径不可为空 |
| CONTRACT_MAPPED_FIELD_DUPLICATED | 契约验证器 | 移除重复映射字段 |
| CONTRACT_REQUIRED_FIELD_NOT_MAPPING | 契约验证器 | 让契约能产生的字段包含所有必填字段 |
| CONTRACT_DENOMINATOR_INVALID | 契约验证器 | DECLARED_RECORDS 或 INGESTED_RECORDS |
| CONTRACT_COMPLETENESS_THRESHOLD_INVALID | 契约验证器 | 设置为 1 到 10000 之间的基点 |
| CONTRACT_LATENCY_REQUIRED | 契约验证器 | HIGH 或 Critical 必须提供 `max_age_seconds` |
| CONTRACT_LATENCY_INVALID | 契约验证器 | `max_age_seconds` 必须为正数 |
| CONTRACT_HISTORY_RANGE_INVERTED | 契约验证器 | `history_from` 必须早于 `history_to` |
| CONTRACT_VERSION_SCHEME_INVALID | API 解析器 | SOURCE_VERSION 或 PAYLOAD_DIGEST |

### 责任归属错误

| 错误码 | 来源 | 含义 |
|---|---|---|
| RESPONSIBILITY_SOURCE_SYSTEM_REQUIRED | 责任验证器 | 来源系统必填 |
| RESPONSIBILITY_DATASET_REQUIRED | 责任验证器 | 数据集必填 |
| RESPONSIBILITY_MASTER_SYSTEM_REQUIRED | 责任验证器 | 主系统必填 |
| RESPONSIBILITY_BUSINESS_OWNER_REQUIRED | 责任验证器 | 必须有业务所有者 |
| RESPONSIBILITY_INTERFACE_OWNER_REQUIRED | 责任验证器 | 必须有接口所有者 |
| RESPONSIBILITY_ACCESS_SCOPE_REQUIRED | 责任验证器 | 必须有访问范围 |
| RESPONSIBILITY_QUALITY_PURPOSE_REQUIRED | 责任验证器 | 必须有质量用途 |
| RESPONSIBILITY_RETENTION_REQUIREMENT_REQUIRED | 责任验证器 | 必须有保存期要求 |
| RESPONSIBILITY_RISK_LEVEL_INVALID | 责任验证器 | 风险等级非法 |

### 委托制造常见错误

| 现象 | 根因 | 处理方式 |
|---|---|---|
| ACTOR_NOT_BOUND | actor 未绑定到协议任一方 | 先用协议绑定将 actor 关联到委托方或受托方 |
| PARTY_ROLE_NOT_BOUND | actor 绑定了错误角色 | 委托方只能以委托方角色确认 |
| PARTY_ACTOR_NOT_FOUND | actor 不存在 | 使用 tenant 内真实 actor |
| PARTY_ACTOR_NOT_PERMITTED | actor 是 agent 或非 active | 改用 active human 或 source-system actor |
| PARTY_ACTOR_CONFLICT | 同一 actor 代表两边 | 为协议两侧分配不同 actor |
| CONTRACT_AGREEMENT_REF_EXISTS | 协议标识重复 | 更换协议引用或删除冲突记录 |
| CONTRACT_AGREEMENT_NOT_FOUND | 协议不在当前租户 | 检查 tenant_id 和协议 ID |

### 合同过期导致放行阻断的问题

当前契约模型没有单一的“contract_expires”布尔开关。真正阻止放行的是就绪性检查失败，常见情况包括：

- 同步任务未更新，`freshness` 变为 Stale。
- 已导入记录未达到 `minimum_completeness_bps`。
- 必填字段出现缺失、空值或类型错误。
- 历史范围没有覆盖 `history_from` 或 `history_to`。
- 未指明声明行数时，DECLARED_RECORDS 口径使分母保持未知。
- HIGH 或 Critical 风险来源缺少 `max_age_seconds`。
- 报告义务长期处于 Overdue。

这类问题不应以“许可证过期”概括，而应该暴露具体的 `gaps` 与 `EscalationReason`，因为每个缺口对应不同的改进动作。

### 责任未分配问题

`SourceResponsibility` 缺失不会引发契约验证错误，但它会让升级对象无法构造。正确的调用方式是：

1. 调用 `escalation_for(health, Option<&SourceResponsibility>)`。
2. 如果返回 `None`，说明缺少负责人，调用方必须上报数据治理缺口。
3. 如果有结果，再按 `risk_level` 决定升级优先级。
4. 不要降级为“无人负责所以自动放行”。

**本节来源**
- [contract.rs:94-206](file://crates/qms-kernel/src/contract.rs#L94-L206)
- [responsibility.rs:58-90](file://crates/qms-kernel/src/responsibility.rs#L58-L90)
- [routes/contract_manufacturing.rs:201-245](file://crates/qms-api/src/routes/contract_manufacturing.rs#L201-L245)
- [routes/contract_manufacturing.rs:180-245](file://crates/qms-api/src/routes/contract_manufacturing.rs#L180-L245)
- [routes/contract.rs:445-492](file://crates/qms-api/src/routes/contract.rs#L445-L492)

## 性能特征与优化建议

### 数据契约评估成本

`assess_contract` 会对每条记录的每个必填字段执行路径解析，并对整条负载做一次完整字段采集，再用 BTreeSet 去重未映射字段。复杂度近似为：

| 步骤 | 时间复杂度 |
|---|---|
| 必填字段路径解析 | O(records × fields × path_depth) |
| 负载字段遍历 | O(records × payload_size) |
| 未映射字段去重 | O(payload_paths × log payload_paths) |
| 完整度统计 | O(records) |
| 历史范围比较 | O(1) 次跨记录极值计算 |
| 总体 | O(records × (fields × depth + payload_paths)) |

对于大数据集，这种全量评估可能是同步健康诊断中的最重部分。

### 已有优化措施

| 措施 | 作用 |
|---|---|
| failure_samples 最多返回 50 条 | 避免把海量字段异常一次性返回给前端 |
| 分母可能为 None | 明确区分“未知”和“达到最小值” |
| 未完成记录立即累加 | 无需二次收集即可得到 `complete_records` |
| 历史范围仅维护上下界 | 不需要对记录排序 |
| 使用 BTreeSet 对字段路径去重 | 避免前端收到重复未映射字段 |
| 并发安全的数据结构 | `DataContract`、`ContractError`、`ResponbilityError` 使用 Copy / Clone，便于传递 |
| 契约行按 tenant_id、source_system 唯一 | 避免重复写入 |

### 优化建议

1. **异步健康诊断。** 如果 `assess_system_contract` 需要扫描大量 record，可考虑后台 job 输出快照，再由 readiness 接口读取，而不是每次读取都实时聚合全部 payload。
2. **分库或分区扫描。** 按 `tenant_id` 和 `source_system` 扫描已在 SQL 中限定，但如果单个系统记录数很大，应考虑同步任务范围的精确扫描。
3. **缓存责任矩阵。** 高频同步检查可直接缓存 `SourceResponsibility`，减少重复 join。
4. **批量未映射字段采样。** 如果负载非常深或非常大，可以先对样本做深度遍历，必要时再退回全量。
5. **契约就绪性增量更新。** 只在 `sync_run_id` 变化的范围内重新评估，而不是反复重放历史。
6. **委托制造协议查询拆分。** 协议、绑定、证据、义务、确认分表设计有利于隔离访问模式，但也要求在展示层进行必要的 JOIN 或多次查询。
7. **避免在 readiness 接口返回完整负载。** 当前只返回字段异常元数据，这是合理的；应保持这一收敛。

**本节来源**
- [contract.rs:425-575](file://crates/qms-kernel/src/contract.rs#L425-L575)
- [routes/contract.rs:37-39](file://crates/qms-api/src/routes/contract.rs#L37-L39)
- [routes/contract.rs:340-400](file://crates/qms-api/src/routes/contract.rs#L340-L400)

## 使用检查清单

在上线一个涉及委托制造的新数据来源前，建议按以下顺序完成配置：

| 序号 | 检查项 | 预期结果 |
|---|---|---|
| 1 | 是否已在 `source_responsibilities` 登记业务、接口和权限负责人 | 不为空 |
| 2 | 风险等级是否合理 | HIGH/Critical 时必须配齐延迟和历史范围 |
| 3 | 是否已通过 `validate_responsibility` | 无 REQUIRED 错误 |
| 4 | 是否已通过 `validate_contract` | 必填字段都在映射字段中 |
| 5 | 是否明确了 `denominator` | 不要用空分母做放行决策 |
| 6 | 是否设置了 `minimum_completeness_bps` | 不低于质量门槛 |
| 7 | 是否设置了 `max_age_seconds` | HIGH/Critical 不可缺省 |
| 8 | 历史范围是否合法且不颠倒 | from 早于 to |
| 9 | 是否创建了委托制造协议 | principal 和 contractor 都已绑定 |
| 10 | 协议是否取得 `both_parties_confirmed` | 两侧都确认 |
| 11 | 是否已计算报告义务到期日 | due_at 不晚于工作日截止 |
| 12 | 是否已提交监管报告 | Reported，否则为 Overdue |
| 13 | readiness 是否返回 ready | gaps 为空 |
| 14 | escalation 是否有明确 owner | 非空 |
| 15 | 质量事件是否引用了协议、来源系统和责任方 | 可在审查链中看到追溯依据 |

## 结论

这三个模块分别回答供应链上游的三个基础问题：

- 数据来源是否满足已声明的质量契约。
- 委托方与受托方分别承担哪些可审计、可追索的职责。
- 当一个来源数据出现问题时，平台能否指出明确的业务与接口负责人。

它们的协作关系是：`responsibility` 提供“谁负责”，`contract` 提供“数据是否可用”，`contract_manufacturing` 提供“法规、报告和标签责任如何落在哪一方”。`QualityEvent` 不应只看单一布尔开关，而应消费契约缺口与升级目标，并把来源系统与委托制造协议作为可追溯引用。

最值得坚持的两条设计原则已经体现在代码中：一是契约校验必须在入库前捕获建模错误；二是法定召回责任和标签责任不能通过协议逻辑改写。前者避免把脏契约变成黑盒运行时缺陷，后者保证合规判定不会被商业声明篡改。