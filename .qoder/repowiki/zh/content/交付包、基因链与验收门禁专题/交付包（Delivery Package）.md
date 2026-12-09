# 交付包（Delivery Package）

<cite>
**本文档引用的文件**
- [delivery.rs](file://crates/qms-kernel/src/delivery.rs)
- [routes/delivery.rs](file://crates/qms-api/src/routes/delivery.rs)
- [tests/delivery_package.rs](file://crates/qms-api/tests/delivery_package.rs)
- [delivery-package.spec.ts](file://apps/web/e2e/delivery-package.spec.ts)
- [sync.rs](file://crates/qms-api/src/routes/sync.rs)
- [acceptance_gate.rs](file://apps/web/e2e/acceptance-gates.spec.ts)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构定位](#项目结构定位)
3. [六个交付工件](#六个交付工件)
4. [内核结构与判定规则](#内核结构与判定规则)
5. [API 路由与辅助函数](#api-路由与辅助函数)
6. [协作关系](#协作关系)
7. [阻断项处理策略](#阻断项处理策略)
8. [调用序列示例](#调用序列示例)
9. [常见问题排查](#常见问题排查)
10. [性能与扩展建议](#性能与扩展建议)
11. [结论](#结论)

## 引言

交付包是 QMS 对外提供的一次性验收证据集合：租户或下游系统不能只拿到一批导入记录，还必须能够证明数据进入平台的路径、验收测试、源数据与平台记录的差异以及运营责任。该能力位于 API 路由层和内核模块中：API 层负责读取源映射、对账运行、验收证据等业务数据；内核层的 `assess()` 则把这些“事实”转换为“能否交付”的判定结果。

对于初学者，核心边界是：**QMS 不直接写入外部源数据库**。交付包的价值恰恰在于把“我们看到了什么”“谁负责”“差异是否解释清楚”写成可审计证据。因此，未映射的源系统、缺少业务负责人、未解释的差异或缺少签批都会成为阻断项，而不是被静默跳过。

**本节为总体说明，不分析具体代码文件。**

## 项目结构定位

交付包能力由以下部分共同组成：

| 层级 | 职责 | 关键位置 |
|---|---|---|
| API 路由 | 接收请求、权限校验、加载六类事实、生成交付包响应并记录审计日志 | `crates/qms-api/src/routes/delivery.rs` |
| API 同步辅助 | 获取对账报告、同步健康状态 | `crates/qms-api/src/routes/sync.rs` |
| 责任归属辅助 | 按源系统加载责任人定义，供源映射与告警归属使用 | `crates/qms-api/src/routes/responsibility.rs` |
| 内核模型 | 定义交付工件、事实、阻断原因和最终评估 | `crates/qms-kernel/src/delivery.rs` |
| E2E 验收测试 | 断言缺失映射、未解释差异与无责任人告警必须形成阻断 | `apps/web/e2e/delivery-package.spec.ts` |
| Rust 集成测试 | 通过真实路由器与数据库验证交付包输出 | `crates/qms-api/tests/delivery_package.rs` |

```mermaid
graph TB
    subgraph "客户端"
        Web["Web 应用"]
        Test["自动化测试"]
    end

    subgraph "API 层"
        Delivery["交付包路由<br/>GET /api/v1/delivery/package"]
        SyncHealth["同步健康查询"]
        Responsibility["责任归属加载"]
        Contract["合同契约加载"]
        Exports["数据出口定义"]
    end

    subgraph "内核层"
        Assess["assess() 判定"]
        Facts["DeliveryFacts"]
        Blockers["DeliveryBlocker"]
    end

    subgraph "数据存储"
        Records["source_records"]
        Runs["source_sync_runs"]
        Rounds["acceptance_rounds"]
        Defects["acceptance_defects"]
        SignOff["acceptance_sign_offs"]
        ResponsibilityTable["source_responsibilities"]
        Contracts["source_contracts"]
    end

    Web --> Delivery
    Test --> Delivery
    Delivery --> SyncHealth
    Delivery --> Responsibility
    Delivery --> Contract
    Delivery --> Exports
    Delivery --> Assess
    Assess --> Facts
    Assess --> Blockers
    Responsibility --> ResponsibilityTable
    Contract --> Contracts
    SyncHealth --> Records
    SyncHealth --> Runs
    Delivery --> Records
    Delivery --> Runs
    Delivery --> Rounds
    Delivery --> Defects
    Delivery --> SignOff
```

**图示来源**
- [routes/delivery.rs:320-342](file://crates/qms-api/src/routes/delivery.rs#L320-L342)
- [delivery.rs:106-160](file://crates/qms-kernel/src/delivery.rs#L106-L160)
- [delivery.rs:320-424](file://crates/qms-kernel/src/delivery.rs#L320-L424)
- [sync.rs:220-417](file://crates/qms-api/src/routes/sync.rs#L220-L417)

**本节为结构概览，具体实现见后续章节。**

## 六个交付工件

交付包围绕最终计划第 3 节第 12 项展开。每个工件对应一个 `Deliverable` 枚举值，`assess()` 会逐一判断其是否满足“可以移交”的条件。

| 工件 | 含义 | 判定要点 |
|---|---|---|
| 源映射 | 外部系统如何映射到平台字段、谁负责该数据集 | 需要找到对应源系统的责任人定义及合同字段 |
| 测试证据 | 所有验收门至少有一次记录 | 遍历全部门 ID，要求存在证据条目 |
| 对账报告 | 声明记录数、实收记录数和数量维度是否与声明一致 | 每笔同步运行必须有记录，差异必须合理解释 |
| 运行 SOP | 上线签批是否批准了操作程序 | 必须存在目标签批条目的 `approved` 状态 |
| 告警所有者 | 数据流中断时，应向谁发出告警 | 未健康且无法确定业务负责人和接口负责人时会阻断 |
| 数据出口 | 记录如何离开平台，是否仅人工导出且可审计 | `object_types` 不能为空，且必须仅人工访问、已审计 |

**本节为概念说明，具体类型定义在后续章节引用。**

## 内核结构与判定规则

### Deliverable 与交付状态

`Deliverable` 描述六个工件，并提供完整列表、字符串表示和归属映射。`DeliverableStatus` 记录单个工件是否可见，`DeliveryAssessment` 汇总所有工件状态、阻断原因和整体完整性。

| 结构 | 作用 |
|---|---|
| `Deliverable` | 枚举六种工件及其序列化键名 |
| `DeliverableStatus` | 某个工件是否具备提交条件 |
| `DeliveryAssessment` | 整个交付包的判定结果 |

### DeliveryFacts：交付决策的事实底座

`DeliveryFacts` 是 `assess()` 的唯一输入。它不是直接返回用户视图，而是保存“平台确实能确认”的事实：已知源系统、源映射、测试证据、开放缺陷、对账运行、不健康源、告警责任人、运行 SOP 和数据出口。

| 字段 | 类型 | 说明 |
|---|---|---|
| `known_sources` | 源系统名称列表 | 来自源记录与同步运行的真实数据 |
| `mappings` | 源映射条目列表 | 每个源系统的责任人、契约与字段约定 |
| `evidence` | 测试证据条目列表 | 各验收门的版本、环境、样本与结论 |
| `open_defects` | 开放缺陷列表 | 仍未解决的验收问题，含高严重度条目 |
| `reconciliation` | 对账条目列表 | 每条声明运行的记录数与数量差异 |
| `unhealthy_sources` | 不健康源系统列表 | 当前存在断流或未解释问题的源系统 |
| `alert_owners` | 告警所有者列表 | 面向未健康源系统的升级责任人 |
| `run_sop` | 运行 SOP | 是否已被上线签批批准 |
| `data_exit` | 数据出口 | 导出对象类型、是否仅人工访问和是否审计 |

**本节来源**
- [delivery.rs:106-160](file://crates/qms-kernel/src/delivery.rs#L106-L160)

### SourceMappingEntry：来源映射条目

源映射不是简单的“字段对照表”，而是质量数据治理的基础：它回答“谁回答这个数据集、风险等级、保留期以及哪些字段是合同必需的”。

| 字段 | 类型 | 用途 |
|---|---|---|
| `source_system` | 源系统名 | 关联责任人与同步运行 |
| `dataset` | 数据集名 | 向使用者说明数据来源的业务内容 |
| `master_system` | 主系统 | 数据域的主系统 |
| `business_owner` | 业务负责人 | 空值会导致 `DELIVERY_SOURCE_MAPPING_INCOMPLETE` |
| `interface_owner` | 接口负责人 | 空值同样属于不完整 |
| `access_scope` | 访问范围 | 限制数据的适用范围 |
| `quality_purpose` | 质量用途 | 解释为什么需要这些数据 |
| `retention_requirement` | 保留要求 | 决定留存期限 |
| `risk_level` | 风险等级 | HIGH 风险缺陷即使豁免也不能放行 |
| `mapped_fields` | 已映射字段 | 空值属于不完整 |
| `required_fields` | 契约必需字段 | 由源合同提供路径列表 |
| `denominator` | 归一化分母 | 用于数量维度比较 |
| `minimum_completeness_bps` | 最低完整率 | 与合同质量指标相关 |
| `max_age_seconds` | 最大延迟秒数 | 反映数据新鲜度约束 |
| `history_from` / `history_to` | 历史窗口 | 控制可导出的时间范围 |

### TestEvidenceEntry：测试证据条目

每次验收轮次都必须写明门、版本号、环境、样本和负责人，并附带证据数量。`assess()` 的验证并不依赖证据内容是否逻辑正确，而是检查该门是否存在一条记录。

| 字段 | 说明 |
|---|---|
| `gate` | 验收门 |
| `round_no` | 轮次编号 |
| `version_text` | 版本文本 |
| `environment` | 运行环境 |
| `sample_ref` | 样本引用 |
| `owner_name` | 负责人姓名 |
| `passed` | 本轮是否通过 |
| `evidence_count` | 证据元素数量 |

### ReconciliationEntry 与 ExplanationEntry：对账行与差异解释

对账包含两个维度：记录数量和业务数量。`ReconciliationEntry::reconciled` 表示整条对账是否仍存未解释差异；任何未对账运行都会产生 `DELIVERY_RECONCILIATION_UNEXPLAINED` 阻断。`ExplanationEntry` 用“维度 + 差异 + 原因 + 具名负责人”描述单项差异。

| 结构 | 关键字段 |
|---|---|
| `ReconciliationEntry` | 对账 ID、声明记录数、实收记录数、差异、声明数量、实收数量、数量差异、状态、是否已对账 |
| `ExplanationEntry` | 维度、差额、原因说明、具名责任人 |

### OpenDefect：尚未关闭的缺陷

开放缺陷包括已经豁免的记录。但内核明确：**HIGH 严重度的缺陷无论是否豁免都不能让交付通过**。这体现了合规门槛高于商业豁免的原则。

| 字段 | 说明 |
|---|---|
| `gate` | 所属门 |
| `defect_ref` | 缺陷引用 |
| `severity` | 严重级别 |
| `owner_name` | 责任人 |
| `waived` | 是否已豁免 |

### AlertOwnerEntry：告警责任人

`alert_owners` 不是从一份静态通讯录中拷贝而来，而是根据同步健康问题与责任归属计算得出。如果源系统进入不健康状态，但无法确定业务负责人与接口负责人，就会产生 `DELIVERY_ALERT_OWNER_MISSING`。

| 字段 | 说明 |
|---|---|
| `source_system` | 需要告警的源系统 |
| `risk_level` | 风险等级 |
| `business_owner` | 业务负责人 |
| `interface_owner` | 接口负责人 |
| `reasons` | 触发告警的具体原因列表 |

### RunSop：运行程序签批

运行 SOP 的可用性取决于目标验收门中是否有一条已批准的签批。若不存在或 `approved` 为假，运行 SOP 工件不可移交，并生成 `DELIVERY_RUN_SOP_NOT_APPROVED`。

| 字段 | 说明 |
|---|---|
| `approved` | 是否已完成上线签批 |
| `statement` | 获批的操作说明 |
| `approved_at` | 签批时间 |

### DataExit：数据出口

数据出口由 API 层的导出模块提供固定策略，而不是运行时拼凑。交付包只能报告该平台允许的导出方式：对象类型、是否限人工、是否审计。

| 字段 | 说明 |
|---|---|
| `object_types` | 允许导出的对象类型 |
| `human_only` | 是否只能人工导出 |
| `audited` | 导出是否留痕 |

### DeliveryBlocker：阻断分类器

`DeliveryBlocker` 是交付规则的核心表达。每种情况都自带错误码、人类可读消息以及所属工件。这样前端或下游系统可以同时使用结构化判定与展示文本。

| 阻断原因 | 所属工件 | 含义 |
|---|---|---|
| `SourceMappingMissing` | 源映射 | 有数据但没有来源映射 |
| `SourceMappingIncomplete` | 源映射 | 缺少业务负责人、接口负责人或映射字段 |
| `TestEvidenceMissing` | 测试证据 | 某验收门没有任何记录 |
| `HighRiskDefectOpen` | 测试证据 | HIGH 缺陷仍未闭环 |
| `ReconciliationMissing` | 对账报告 | 某个已知源没有同步运行 |
| `ReconciliationUnexplained` | 对账报告 | 同步运行未对账 |
| `RunSopNotApproved` | 运行 SOP | 上线签批未批准 |
| `AlertOwnerMissing` | 告警所有者 | 数据流出问题却找不到告警人 |
| `DataExitIncomplete` | 数据出口 | 导出对象类型为空、非仅人工或未审计 |

### assess()：交付决策引擎

`assess()` 接受 `DeliveryFacts`，返回 `DeliveryAssessment`。它的流程如下：

```mermaid
flowchart TD
    Start(["开始：接收交付事实"]) --> Normalize["规范化已知源系统"]
    Normalize --> ForEachSource["逐个已知源系统"]
    ForEachSource --> HasMapping{"是否存在源映射？"}
    HasMapping -->|否| MissingMapping["加入源映射缺失阻断"]
    HasMapping -->|是| CheckFields{"业务负责人、接口负责人<br/>和映射字段是否完整？"}
    CheckFields -->|否| IncompleteMapping["加入源映射不完整阻断"]
    CheckFields -->|是| ReconcileCheck["检查是否存在同步运行"]
    MissingMapping --> ReconcileCheck
    ReconcileCheck -->|无| ReconcileMissing["加入对账缺失阻断"]
    ReconcileCheck -->|有| NextSource["进入下一个源系统"]
    NextSource --> EndSources{"所有源系统已处理？"}
    EndSources -->|否| ForEachSource
    EndSources -->|是| ReconcileRuns["检查每个对账运行"]
    ReconcileRuns --> Unexplained{"是否已对账？"}
    Unexplained -->|否| AddUnexplained["加入未解释差异阻断"]
    Unexplained -->|是| CheckGates["检查全部验收门"]
    AddUnexplained --> CheckGates
    CheckGates --> GateHasEvidence{"对应门是否有证据？"}
    GateHasEvidence -->|否| AddEvidenceMissing["加入测试证据缺失阻断"]
    GateHasEvidence -->|是| CheckDefects["检查开放缺陷"]
    AddEvidenceMissing --> CheckDefects
    CheckDefects --> HighDefect{"是否存在 HIGH 严重度缺陷？"}
    HighDefect -->|是| AddDefect["加入高风险缺陷开放阻断"]
    HighDefect -->|是| CheckSop["检查运行 SOP"]
    AddDefect --> CheckSop
    CheckSop --> SopApproved{"运行 SOP 是否已批准？"}
    SopApproved -->|否| AddSopMissing["加入运行 SOP 未批准阻断"]
    SopApproved -->|是| CheckOwners["检查不健康源的告警责任人"]
    AddSopMissing --> CheckOwners
    CheckOwners --> OwnerMissing{"断流源是否有具名责任人？"}
    OwnerMissing -->|否| AddOwnerMissing["加入告警所有者缺失阻断"]
    OwnerMissing -->|是| CheckExit["检查数据出口"]
    AddOwnerMissing --> CheckExit
    CheckExit --> ExitOk{"对象类型、仅人工、审计是否齐全？"}
    ExitOk -->|否| AddExitMissing["加入数据出口不完整阻断"]
    ExitOk -->|是| Assemble["组装交付物状态与完整结论"]
    AddExitMissing --> Assemble
    Assemble --> End(["返回交付评估"])
```

**图示来源**
- [delivery.rs:292-424](file://crates/qms-kernel/src/delivery.rs#L292-L424)

`assess()` 的行为细节如下：

1. **已知源系统去重**：使用空白裁剪和重复排除策略构造检查列表。
2. **源映射检查**：未知源系统产生“缺失”阻断；已有映射却缺少业务负责人、接口负责人或映射字段时产生“不完整”阻断。
3. **同步运行检查**：任何已知源系统若无对应对账运行，都会产生 `ReconciliationMissing`。
4. **差异解释检查**：只要对账条目处于未对账状态，就产生 `ReconciliationUnexplained`。
5. **验收证据检查**：遍历内核定义的验收门 ID，缺门即阻断。
6. **高风险缺陷检查**：仅当 `severity == HIGH` 时才阻断，`waived` 不改变此行为。
7. **运行 SOP 检查**：`run_sop.approved` 为假时阻断。
8. **告警责任人检查**：针对 `unhealthy_sources`，只有能找到既非空业务负责人又非空接口负责人时才可放行。
9. **数据出口检查**：`object_types` 为空、`human_only` 为假或 `audited` 为假都会加入阻断。
10. **最终判定**：只要存在阻断，`complete` 为假；每个工件的 `present` 由其是否有阻断决定。

**本节来源**
- [delivery.rs:201-282](file://crates/qms-kernel/src/delivery.rs#L201-L282)
- [delivery.rs:292-424](file://crates/qms-kernel/src/delivery.rs#L292-L424)

## API 路由与辅助函数

### 路由总览

| 路径 | 方法 | 返回值 | 权限 |
|---|---|---|---|
| `/api/v1/delivery/package` | GET | 交付包 JSON | 读取 `DELIVERY_PACKAGE` |
| POST 变体 | — | — | 本模块未注册写入端点 |

文档目标提到“POST `/delivery/package`”，但当前路由实际暴露的是只读 GET。调用方应把该入口理解为**一次性取证接口**，而不是创建或更新交付包的接口。交付物本身来自其他资源：源责任、源契约、同步运行、验收回合、开放缺陷、签批记录和导出配置。

### 路由处理流程

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Router as "交付包路由"
    participant Tx as "租户事务"
    participant Knowledge as "同步健康与对账"
    participant Responsibility as "责任归属"
    participant Kernel as "assess() 内核"
    participant Audit as "审计写入"

    Client->>Router: "GET /api/v1/delivery/package"
    Router->>Router: "校验读取权限"
    Router->>Tx: "开启租户事务"
    Router->>Knowledge: "已知源系统、同步健康、对账报告"
    Router->>Responsibility: "加载责任人定义"
    Router->>Router: "加载验收证据、开放缺陷与运行 SOP"
    Router->>Kernel: "交付事实 + assess()"
    Kernel-->>Router: "阻断项与完整结论"
    Router->>Audit: "记录 DELIVERY_PACKAGE_ISSUED"
    Router-->>Client: "200 交付包响应"
```

**图示来源**
- [routes/delivery.rs:299-342](file://crates/qms-api/src/routes/delivery.rs#L299-L342)
- [delivery.rs:292-424](file://crates/qms-kernel/src/delivery.rs#L292-L424)

### known_sources：真实数据驱动源清单

`known_sources` 不从映射表取源系统，而是从 `source_records` 与 `source_sync_runs` 中提取。原因在于：如果某个源系统产生了数据却始终无人认领，这种“沉默缺口”正是交付包必须暴露的问题。

SQL 采用 `UNION` 合并两套数据源并按字母序排序，再配合 `DISTINCT` 消除重复。

### mappings：责任人加契约联合拼装

`mappings` 会逐源查询责任归属，再通过合同装载字段契约。如果没有责任记录，则该源系统不会出现在 `mappings` 列表中；但它仍可能出现在 `known_sources` 中，从而触发 `DELIVERY_SOURCE_MAPPING_MISSING`。

| 取值来源 | 字段类别 |
|---|---|
| 责任人表 | 源系统、数据集、主系统、业务负责人、接口负责人、访问范围、质量用途、保留要求、风险等级 |
| 合同表 | 映射字段、必需字段、分母、最低完整率、最大延迟、历史窗口 |

### test_evidence：验收轮次与证据计数

`test_evidence` 直接扫描 `acceptance_rounds`，并根据 `evidence` JSONB 是否为数组来计算长度。该查询同时承担“门是否存在”这一交付判定的底层事实基础。

### open_defects：仍开放的缺陷

查询条件明确过滤掉已解决缺陷，并从 `waived_at` 是否为空导出布尔标志。注意：**开放缺陷列表只是事实，真正阻止交付的是 `assess()` 中对 `severity == HIGH` 的判断**。

### reconciliation：统一复用同步对账报告

`reconciliation` 不重复统计，而是调用 `crate::routes::sync::reconciliation_report()`，再把通用结果转换成 `ReconciliationEntry` 和 `ExplanationEntry`。同步对账仍承担记录数量与业务数量的双维度计算。

### alert_owners：同步健康与升级负责人的结合点

`alert_owners` 是交付包与同步模块交互最紧密的地方：

1. 调用同步健康查询得到每个源系统的健康状况。
2. 使用 `escalation_for` 将健康信息与责任人组合。
3. 若能确定升级责任人，则加入告警所有者。
4. 若无法确定升级责任人，则依据是否存在未对账运行、新鲜度是否为 `FRESH`、是否存在合同缺口判断是否进入 `unhealthy_sources`。
5. 最终返回 `(unhealthy_sources, alert_owners)`，供内核进行 `AlertOwnerMissing` 检查。

### run_sop：上线签批中的运行 SOP

`run_sop` 查找 `acceptance_sign_offs` 中目标为 `GO_LIVE_SIGNOFF` 且项目为 `OPERATING_SOP` 的行。找到且可解析即为批准，否则未批准。

### delivery_package：打包与审计

主路由完成以下工作：

1. 以读取动作授权 `DELIVERY_PACKAGE`。
2. 使用当前 UTC 时间作为快照点。
3. 加载已知源、映射、证据、缺陷、对账、健康、责任人、运行 SOP、数据出口。
4. 构造 `DeliveryFacts`。
5. 调用内核 `assess()`。
6. 在租户事务内追加 `DELIVERY_PACKAGE_ISSUED` 审计。
7. 提交事务后返回 `issued_at`、`complete`、`deliverables`、`blockers` 以及六大工件。

每个阻断项都会被转换为带 `code`、`message`、`deliverable` 结构的 JSON，以便上层做差异化显示。

**本节来源**
- [routes/delivery.rs:27-186](file://crates/qms-api/src/routes/delivery.rs#L27-L186)
- [routes/delivery.rs:188-297](file://crates/qms-api/src/routes/delivery.rs#L188-L297)
- [routes/delivery.rs:299-342](file://crates/qms-api/src/routes/delivery.rs#L299-L342)

## 协作关系

交付包不是独立功能，而是验收门禁、责任归属、数据契约和对账能力的聚合点。

```mermaid
graph LR
    Responsibility["责任归属"]
    Contract["数据契约"]
    Acceptance["验收门禁"]
    Sync["同步对账"]
    Exports["数据出口"]
    Package["交付包"]
    Assessment["assess() 内核"]

    Responsibility --> Package
    Contract --> Package
    Acceptance --> Package
    Sync --> Package
    Exports --> Package
    Package --> Assessment
    Assessment --> Package
```

**图示来源**
- [routes/delivery.rs:320-342](file://crates/qms-api/src/routes/delivery.rs#L320-L342)
- [delivery.rs:292-424](file://crates/qms-kernel/src/delivery.rs#L292-L424)

### 与责任归属的关系

`responsible` 数据决定来源映射的关键责任人字段。同步健康也依赖同一份责任定义执行 `escalation_for`。因此，责任缺失会形成两种影响：

- 映射不完整：`business_owner` 或 `interface_owner` 为空。
- 告警所有者缺失：源系统不健康且无法升级到具名责任人。

### 与合同契约的关系

合同提供契约字段、分母、完整率阈值、延迟上限和历史窗口。`mappings()` 把责任人的业务描述与合同的字段契约合并成一行源映射。若未建立契约，映射仍可存在，但契约相关字段会使用默认或空值。

### 与同步对账的关系

对账报告由 `sync.rs` 统一定义，并在交付包、同步监控等多个场景复用。交付包不需要重新发明比对逻辑，只需要把运行事实和解释条目包装进 `ReconciliationEntry`。

### 与验收门禁的关系

门禁控制验收门的创建、轮次、缺陷、豁免与签批。交付包读取：

- `acceptance_rounds`：每项门是否存在轮次。
- `acceptance_defects`：开放且高危的缺陷。
- `acceptance_sign_offs`：运行 SOP 是否批准。

**本节来源**
- [routes/delivery.rs:52-186](file://crates/qms-api/src/routes/delivery.rs#L52-L186)
- [routes/delivery.rs:200-284](file://crates/qms-api/src/routes/delivery.rs#L200-L284)

## 阻断项处理策略

### 未映射源系统

只要 `known_sources` 中存在某源系统而 `mappings` 没有匹配记录，就产生 `SourceMappingMissing`。这是故意设计：数据进入平台本身就构成了问责起点，不能因为没人创建映射行就让它消失。

### 缺失业务负责人

一旦找到映射，仍需检查三个关键字段：

- `business_owner`
- `interface_owner`
- `mapped_fields`

任一为空都会产生 `SourceMappingIncomplete`，其中 `missing` 字段列出缺失项。

### 未解释差异

只要 `reconciliation.reconciled` 为假，就对应当前运行产生 `ReconciliationUnexplained`，并携带 `source_system`、`sync_run_id` 与当前状态。解决方式不是删除运行，而是补充同步业务事实或提供带责任人的差异解释。

### 缺少签名

运行 SOP 的批准来源于 `acceptance_sign_offs` 中的 `OPERATING_SOP` 条目。没有记录或 `approved` 为假时，`complete` 为假且阻断类型是 `RunSopNotApproved`。

### 无人可告警的数据流

不健康源分为两类：

1. 已通过 `escalation_for` 确定升级责任人的源：直接进入告警所有者。
2. 未确定责任人但未健康：进入 `unhealthy_sources`。若这些源没有找到非空的业务负责人和接口负责人，则阻断。

### 数据出口不完整

数据出口的三种要求是并列的：

| 要求 | 阻断键 | 语义 |
|---|---|---|
| 至少导出一种对象类型 | `OBJECT_TYPES` | 禁止发布“无对象类型”的导出策略 |
| 仅人工访问 | `HUMAN_ONLY` | 不允许自动化批量直写外部系统 |
| 审计 | `AUDITED` | 导出数据必须可追溯 |

### 整体阻塞原则

`complete` 为真的前提是 `blockers` 为空。即使只有一个未解释差异、一个未批准 SOP 或一个高危缺陷，整体也不能标记为完整。

**本节来源**
- [delivery.rs:201-282](file://crates/qms-kernel/src/delivery.rs#L201-L282)
- [delivery.rs:292-424](file://crates/qms-kernel/src/delivery.rs#L292-L424)

## 调用序列示例

### 示例一：初始调用发现全部阻断

```mermaid
sequenceDiagram
    participant Tester as "端到端测试"
    participant Api as "交付包路由"
    participant Db as "PostgreSQL"
    participant Kernel as "assess()"

    Tester->>Api: "读取交付包"
    Api->>Db: "扫描 source_records 与 source_sync_runs"
    Db-->>Api: "返回 HR 等未知映射源"
    Api->>Db: "查询验收证据、缺陷、对账与签批"
    Db-->>Api: "返回缺失的门、未解释差异与未完成签批"
    Api->>Kernel: "传入 DeliveryFacts"
    Kernel-->>Api: "六个工件加上多条阻断"
    Api-->>Tester: "complete 为 false 的交付包"
```

**图示来源**
- [routes/delivery.rs:320-342](file://crates/qms-api/src/routes/delivery.rs#L320-L342)
- [delivery.rs:292-424](file://crates/qms-kernel/src/delivery.rs#L292-L424)
- [tests/delivery_package.rs:80-92](file://crates/qms-api/tests/delivery_package.rs#L80-L92)

端到端测试明确要求：HR 始终是一个未被映射的源系统；写入源记录与同步运行后，交付包必须包含 `DELIVERY_SOURCE_MAPPING_MISSING`、`DELIVERY_RECONCILIATION_UNEXPLAINED` 和 `DELIVERY_ALERT_OWNER_MISSING`。测试还断言：对账报告中必须列出对应批次、差额为 1、`reconciled` 为 false，同时数据出口必须保持可用。

### 示例二：补齐后解除该源系统阻断

测试的第二阶段为 DMS 写入源记录、声明同步运行，再补齐责任人和契约。完成后，对应源系统不再产生未映射阻断，且可通过同步与解释使对账闭合。

### 示例三：API 调用链

| 调用层次 | 步骤 | 关键结构 |
|---|---|---|
| HTTP 层 | 路由匹配 `GET /api/v1/delivery/package` | `State<AppState>`、`ReqCtx` |
| 鉴权层 | 校验读取 `DELIVERY_PACKAGE` | `AuthorizeExt` |
| 数据层 | 加载已知源系统 | `known_sources` |
| 数据层 | 拼接责任与契约 | `mappings` |
| 数据层 | 加载验收轮次 | `test_evidence` |
| 数据层 | 加载开放缺陷 | `open_defects` |
| 数据层 | 生成对账报告 | `reconciliation` |
| 数据层 | 计算不健康源与告警者 | `alert_owners` |
| 数据层 | 读取运行 SOP | `run_sop` |
| 数据层 | 读取数据出口定义 | `exports::data_exit` |
| 内核层 | `assess(DeliveryFacts)` | `DeliveryAssessment` |
| 审计层 | 追加 `DELIVERY_PACKAGE_ISSUED` | `append_audit` |

**本节来源**
- [routes/delivery.rs:299-342](file://crates/qms-api/src/routes/delivery.rs#L299-L342)
- [delivery-package.spec.ts:78-160](file://apps/web/e2e/delivery-package.spec.ts#L78-L160)
- [delivery-package.spec.ts:160-220](file://apps/web/e2e/delivery-package.spec.ts#L160-L220)

## 常见问题排查

| 现象 | 优先检查 | 常见根因 |
|---|---|---|
| 某源系统不在 `source_mapping` 却仍在阻断列表 | 先看 `known_sources` 是否命中该源 | 已写入 `source_records` 或声明过同步运行 |
| 阻断是 `SOURCE_MAPPING_INCOMPLETE` | 检查 `business_owner`、`interface_owner`、`mapped_fields` | 责任人定义或契约未完整填写 |
| 一直出现 `RECONCILIATION_MISSING` | 查看目标源是否已有同步运行 | 仅有源记录但没有 `sync-runs` 声明 |
| 一直出现 `RECONCILIATION_UNEXPLAINED` | 核对 `reconciled`、`status`、`difference` 和解释 | 差异未对齐或未登记具名原因 |
| 某验收门一直报 `TEST_EVIDENCE_MISSING` | 检查 `acceptance_rounds` 中是否有该门记录 | 未提交验收轮次或门 ID 不匹配 |
| HIGH 缺陷即使豁免仍然阻断 | 查看开放缺陷的 `severity` | 高严重度缺陷不能因豁免而关闭 |
| `RUN_SOP` 持续阻断 | 检查 `acceptance_sign_offs` 的 `OPERATING_SOP` | 缺少上线签批记录或 `approved` 为假 |
| `ALERT_OWNER_MISSING` 不断现 | 检查同步健康与 `escalation_for` | 断流源没有业务或接口负责人 |
| `DATA_EXIT_INCOMPLETE` | 检查导出对象类型、仅人工和审计标志 | 导出策略不符合交付安全要求 |

### 排查顺序建议

1. 先确认 `complete` 是否为 `false`，并提取 `blockers[].code`。
2. 使用 `deliverable` 快速定位是哪个工件失败。
3. 从 `SOURCE_MAPPING` 与 `RECONCILIATION_REPORT` 入手，这两者最容易暴露外部系统接入问题。
4. 再检查五个验收门是否都有轮次。
5. 然后确认运行 SOP 是否批准。
6. 最后确认断流源是否有人可告警、导出策略是否安全。
7. 修改数据后再次调用 GET 接口，而不是尝试 POST 写入。

**本节来源**
- [delivery.rs:201-282](file://crates/qms-kernel/src/delivery.rs#L201-L282)
- [routes/delivery.rs:320-342](file://crates/qms-api/src/routes/delivery.rs#L320-L342)
- [delivery-package.spec.ts:78-220](file://apps/web/e2e/delivery-package.spec.ts#L78-L220)

## 性能与扩展建议

### 性能特征

| 调用 | 复杂度 | 关注点 |
|---|---|---|
| `known_sources` | 按租户去重扫描两张表 | 索引应覆盖 `tenant_id`、`source_system` |
| `mappings` | 对每个已知源一次责任人加载 | 若源数量较大，应考虑批量加载而非循环单次查询 |
| `test_evidence` | 单表扫描 | 已有 `tenant_id` 过滤 |
| `open_defects` | 单表扫描 | 已过滤未解决行 |
| `reconciliation` | 复用同步对账查询 | 由 sync 模块负责统计效率 |
| `alert_owners` | 同步健康后逐源加载责任人 | 健康查询与责任人加载可能形成 N+1 访问 |
| `assess` | 线性扫描多个事实列表 | 正常规模下开销低，但若源系统很多应注意上游 I/O |

### 扩展方向

对于有经验的开发者，建议在保持现有边界的前提下做渐进式增强：

1. **降低 N+1 风险**：将 `mappings` 和 `alert_owners` 内的责任人加载改为批量查询，再按 `source_system` 关联。
2. **细化阻断粒度**：`SourceMappingIncomplete` 已经携带缺失字段列表，可在前端按字段给出修复指引。
3. **增加变更追踪**：每次调用都写入审计，适合追加变更记录，例如哪些阻断随数据刷新而被清除。
4. **稳定扩展工件**：新增交付工件时应优先扩展 `Deliverable` 和 `DeliveryBlocker`，再在 `assess()` 末尾添加判定分支，最后更新 API 输出。
5. **避免引入直写外部库的能力**：导出策略应继续停留在 `DataExit` 只读声明和审计层面，不要把它升级为“可写回外部系统”的执行通道。

**本节为一般性建议，不依赖特定源码片段。**

## 结论

交付包是 QMS 对外承诺的一部分：它证明连接是可审计、可解释、有责任人且受约束的。API 层负责收集事实，内核层负责拒绝模糊结论。未映射的源、无人负责的告警、未解释的差异、缺少的验收证据和未批准的运行 SOP，都会在 `assess()` 中被显式化为阻断项，而不是静默忽略。

对于初学者，记住两条基本原则：第一，QMS 不应直接写外部源库，它只能读取租户范围内的数据和业务声明；第二，交付包的正确性比速度更重要，缺失的责任和差异比暂时失败更危险。对于资深开发者，重点应放在减少同步查询的 N+1 访问、扩大 `DeliveryBlocker` 的结构化信息、以及在不破坏合规门槛的前提下优化用户体验。

**本节为总结，不分析具体代码文件。**