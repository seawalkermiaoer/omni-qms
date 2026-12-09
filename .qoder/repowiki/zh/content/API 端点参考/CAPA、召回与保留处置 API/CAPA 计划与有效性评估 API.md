# CAPA 计划与有效性评估 API

<cite>
**本文引用的文件**
- [crates/qms-api/src/routes/quality.rs](file://crates/qms-api/src/routes/quality.rs)
- [crates/qms-kernel/src/capa.rs](file://crates/qms-kernel/src/capa.rs)
- [crates/qms-kernel/tests/capa_and_recall.rs](file://crates/qms-kernel/tests/capa_and_recall.rs)
</cite>

## 目录
1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细接口分析](#详细接口分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考虑](#性能考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：curl 示例、错误码表与对象协同顺序](#附录curl-示例错误码表与对象协同顺序)

## 引言

CAPA（纠正预防措施）平台在质量管理系统中提供“计划创建”和“有效性评审”两条核心 API。API 负责解析请求、权限校验、事务编排、审计记录与出站消息投递；内核负责状态机迁移规则、有效性判定和业务约束。该文档以仓库中的实现为依据，逐步说明请求字段、权限要求、错误模型、观察窗口语义、有效性评审流程，以及与事件、过渡签名的协同调用顺序。

## 项目结构

CAPA 能力由两个层次共同构成：

- API 层位于 `crates/qms-api/src/routes/quality.rs`，包含 CAPA 创建、有效性评审以及响应渲染函数。
- 内核层位于 `crates/qms-kernel/src/capa.rs`，定义 CAPA 状态枚举、错误枚举、计划验证函数与有效性应用函数。
- 内核测试位于 `crates/qms-kernel/tests/capa_and_recall.rs`，覆盖计划校验、观察窗口、评审前置条件、有效结果和无效结果的行为。

```mermaid
graph TB
    Client["客户端"]
    Route["质量业务路由<br/>POST /api/v1/capas<br/>POST /api/v1/capas/{id}/effectiveness"]
    Auth["鉴权与授权<br/>Action::WriteRecord<br/>Action::ApproveEffectiveness"]
    Kernel["CAPA 内核<br/>validate_plan<br/>apply_effectiveness"]
    DB["PostgreSQL<br/>capas 表"]
    Audit["审计事件<br/>CAPA_CREATED<br/>CAPA_EFFECTIVENESS_REVIEWED"]
    Outbox["出站消息<br/>qms.capa.created<br/>qms.capa.effectiveness_reviewed"]

    Client --> Route
    Route --> Auth
    Route --> Kernel
    Kernel --> Route
    Route --> DB
    Route --> Audit
    Route --> Outbox
```

**图表来源**
- [crates/qms-api/src/routes/quality.rs:898-1217](file://crates/qms-api/src/routes/quality.rs#L898-L1217)
- [crates/qms-kernel/src/capa.rs:1-269](file://crates/qms-kernel/src/capa.rs#L1-L269)

**小节来源**
- [crates/qms-api/src/routes/quality.rs:898-1217](file://crates/qms-api/src/routes/quality.rs#L898-L1217)
- [crates/qms-kernel/src/capa.rs:1-269](file://crates/qms-kernel/src/capa.rs#L1-L269)

## 核心组件

CAPA 的核心数据结构包括：

| 类型 | 职责 | 关键字段或行为 |
|---|---|---|
| `CapaState` | CAPA 生命周期状态 | `OPEN → IN_PROGRESS → EFFECTIVENESS_REVIEW → EFFECTIVE | INEFFECTIVE | REOPENED → CLOSED`；`is_reviewable()` 仅允许 `IN_PROGRESS` 或 `EFFECTIVENESS_REVIEW` |
| `CapaPlan` | CAPA 计划值对象 | 根因、根因证据列表、有效性标准、指标、观察窗口起止、负责人、评审者、到期日 |
| `EffectivenessInput` | 有效性评审输入 | 评审结果、证据、评审者、评审时间、指标结果 |
| `EffectivenessResult` | 有效性结果 | 最终状态、是否重开、是否需要升级 |
| `CapaError` | 校验错误模型 | 按 `code()` 输出 `CAPA_PLAN_INVALID`、`CAPA_EFFECTIVENESS_INVALID`、`CAPA_INVALID_TRANSITION` |

`validate_plan(plan)` 会依次检查有效性标准、指标、根因、根因证据、评审者和观察窗口排序，同时校验评审者与负责人不得相同。

`apply_effectiveness(state, plan, input)` 会检查状态是否可评审、有效性证据是否缺失、评审时间是否在观察窗结束之前，然后根据结果计算目标状态。

**小节来源**
- [crates/qms-kernel/src/capa.rs:10-70](file://crates/qms-kernel/src/capa.rs#L10-L70)
- [crates/qms-kernel/src/capa.rs:72-150](file://crates/qms-kernel/src/capa.rs#L72-L150)
- [crates/qms-kernel/src/capa.rs:198-227](file://crates/qms-kernel/src/capa.rs#L198-L227)
- [crates/qms-kernel/src/capa.rs:227-260](file://crates/qms-kernel/src/capa.rs#L227-L260)

## 架构总览

```mermaid
classDiagram
    class CapaState {
        +Open()
        +InProgress()
        +EffectivenessReview()
        +Effective()
        +Ineffective()
        +Reopened()
        +Closed()
        +is_reviewable() bool
        +as_str() string
        +parse(value) CapaState
    }

    class CapaPlan {
        +root_cause : string
        +root_cause_evidence : EvidenceRef[]
        +criteria : string
        +metric : string
        +observation_window_start : DateTime
        +observation_window_end : DateTime
        +owner_actor_id : Uuid
        +reviewer_actor_id : Uuid
        +due_date : DateTime
    }

    class EffectivenessInput {
        +outcome : EffectivenessOutcome
        +evidence : EvidenceRef[]
        +reviewer_actor_id : Uuid
        +reviewed_at : DateTime
        +metric_result : string
    }

    class EffectivenessResult {
        +resulting_state : CapaState
        +reopen : bool
        +escalate : bool
    }

    class CapaError {
        +MissingCriteria
        +MissingMetric
        +MissingRootCause
        +MissingEvidence
        +MissingReviewer
        +InvalidObservationWindow(start, end)
        +ReviewerEqualsOwner
        +ReviewBeforeWindowEnd(reviewed_at, window_end)
        +MissingEffectivenessEvidence
        +NotInReviewableState(state)
        +InvalidTransition(from, to)
        +code() string
        +message() string
    }

    CapaPlan --> EffectivenessResult : "apply_effectiveness 使用"
    CapaPlan --> EffectivenessInput : "validate_plan 和 apply_effectiveness 使用"
    EffectivenessInput --> EffectivenessResult : "产生"
    CapaError <-- CapaPlan : "校验失败时返回"
    CapaError <-- EffectivenessInput : "评审失败时返回"
    CapaState <.. EffectivenessResult : "target state"
```

**图表来源**
- [crates/qms-kernel/src/capa.rs:10-269](file://crates/qms-kernel/src/capa.rs#L10-L269)

## 详细接口分析

### POST /api/v1/capas

该接口用于创建 CAPA 计划。

#### 请求体字段

| 字段 | 类型 | 必填 | 语义 |
|---|---|---|---|
| `event_id` | UUID | 可选 | 关联已有事件；若提供，系统会先校验事件存在 |
| `title` | 字符串 | 必填 | CAPA 标题 |
| `root_cause` | 字符串 | 必填 | 根本原因描述 |
| `root_cause_evidence` | EvidenceRef 数组 | 必填 | 根因证据引用，至少一条 |
| `criteria` | 字符串 | 必填 | 有效性评价标准 |
| `metric` | 字符串 | 必填 | 有效性度量名称 |
| `observation_window_start` | ISO 时间 | 必填 | 观察窗口开始时间 |
| `observation_window_end` | ISO 时间 | 必填 | 观察窗口结束时间 |
| `owner_actor_id` | UUID | 必填 | 执行负责人 |
| `reviewer_actor_id` | UUID | 必填 | 独立评审者 |
| `due_date` | ISO 时间 | 可选 | 到期时间；未提供时使用观察窗结束时间 |

#### 权限要求

- 动作：`Action::WriteRecord`
- 对象类型：`CAPA`

#### 业务校验顺序

1. 将请求体解析为参数值。
2. 构建 `CapaPlan`。
3. 调用内核 `validate_plan(plan)`。
4. 若请求携带 `event_id`，则调用事件存在性检查。
5. 若在 dry_run 模式，提交前回滚事务并返回预览对象。
6. 写入 `capas` 表，初始状态为 `IN_PROGRESS`。
7. 插入审计事件 `CAPA_CREATED`。
8. 插入出站消息 `qms.capa.created`。
9. 查询已写入行并渲染 JSON。
10. 提交事务，返回 HTTP 201。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Route as "create_capa 路由"
    participant Kernel as "validate_plan"
    participant DB as "capas 表"
    participant Audit as "审计"
    participant Outbox as "出站消息"

    Client->>Route: "POST /api/v1/capas"
    Route->>Route: "解析请求体并鉴权"
    Route->>Kernel: "validate_plan(plan)"
    alt "dry_run 模式"
        Kernel-->>Route: "校验通过"
        Route-->>Client: "HTTP 200，包含 dry_run=true"
    else "真实创建"
        Kernel-->>Route: "校验通过"
        Route->>DB: "INSERT capas"
        DB-->>Route: "完成"
        Route->>Audit: "append_audit CAPA_CREATED"
        Audit-->>Route: "完成"
        Route->>Outbox: "insert_outbox qms.capa.created"
        Outbox-->>Route: "完成"
        Route-->>Client: "HTTP 201，status=IN_PROGRESS"
    end
```

**图表来源**
- [crates/qms-api/src/routes/quality.rs:898-1040](file://crates/qms-api/src/routes/quality.rs#L898-L1040)
- [crates/qms-kernel/src/capa.rs:198-227](file://crates/qms-kernel/src/capa.rs#L198-L227)

#### 响应字段

成功响应包含以下字段：

| 字段 | 说明 |
|---|---|
| `id` | 新创建的 CAPA 标识 |
| `status` | `IN_PROGRESS` |
| `reopened_count` | 初始为 0 |
| `dry_run` | dry_run 模式下为 `true` |
| 其他字段 | 请求中渲染的计划字段及数据库返回的时间戳、审计信息 |

#### Dry run 预览行为

当请求包含 dry run 指示时，路由会在事务提交前返回预览对象，不会写入数据库；响应的 `dry_run` 为 `true`，`reopened_count` 在创建路径中固定为 0。

**小节来源**
- [crates/qms-api/src/routes/quality.rs:898-1040](file://crates/qms-api/src/routes/quality.rs#L898-L1040)
- [crates/qms-api/src/routes/quality.rs:105-135](file://crates/qms-api/src/routes/quality.rs#L105-L135)
- [crates/qms-kernel/src/capa.rs:198-227](file://crates/qms-kernel/src/capa.rs#L198-L227)
- [crates/qms-kernel/tests/capa_and_recall.rs:52-97](file://crates/qms-kernel/tests/capa_and_recall.rs#L52-L97)

### POST /api/v1/capas/{id}/effectiveness

该接口用于对已完成观察的 CAPA 进行有效性评审。

#### 请求体字段

| 字段 | 类型 | 必填 | 语义 |
|---|---|---|---|
| `outcome` | 字符串 | 必填 | 取值 `EFFECTIVE` 或 `INEFFECTIVE` |
| `evidence` | EvidenceRef 数组 | 必填 | 评审证据 |
| `reviewer_actor_id` | UUID | 必填 | 实际记录评审的 actor |
| `reviewed_at` | ISO 时间 | 必填 | 评审时间 |
| `metric_result` | 字符串 | 可选 | 有效性指标的实际观测结果 |

#### 权限要求

- 动作：`Action::ApproveEffectiveness`
- 对象类型：`CAPA`，并传入具体对象 ID。

#### 有效性状态机迁移

```mermaid
stateDiagram-v2
    [*] --> Open
    Open --> InProgress : "创建 CAPA"
    InProgress --> EffectivenessReview : "进入有效性评审阶段"
    EffectivenessReview --> Effective : "EFFECTIVE"
    EffectivenessReview --> Reopened : "INEFFECTIVE"
    Reopened --> InProgress : "重新处理"
    Effective --> Closed : "仅可关闭已生效的 CAPA"
    Closed --> [*]
```

内核层 `apply_effectiveness` 的规则如下：

- 若当前状态不可评审，返回 `CAPA_EFFECTIVENESS_INVALID`。
- 若有效性证据为空，返回 `CAPA_EFFECTIVENESS_INVALID`。
- 若评审时间早于观察窗结束时间，返回 `CAPA_EFFECTIVENESS_INVALID`。
- `EFFECTIVE`：目标状态为 `EFFECTIVE`，`reopen=false`，`escalate=false`。
- `INEFFECTIVE`：目标状态为 `REOPENED`，`reopen=true`，`escalate=true`。

API 层会根据 `reopen` 递增 `reopened_count`，然后执行数据库更新、审计写入与出站消息写入。

```mermaid
flowchart TD
    Start(["进入有效性评审"]) --> Load["加载 CAPA 行"]
    Load --> Current["解析当前状态"]
    Current --> Build["构造 CapaPlan 与 EffectivenessInput"]
    Build --> Validate["内核 apply_effectiveness"]
    Validate --> CheckState{"状态可评审？"}
    CheckState -->|否| ErrReviewable["CAPA_EFFECTIVENESS_INVALID"]
    CheckState -->|是| CheckEvidence{"有效性证据非空？"}
    CheckEvidence -->|否| ErrEvidence["CAPA_EFFECTIVENESS_INVALID"]
    CheckEvidence -->|是| CheckWindow{"评审时间 >= 观察窗结束？"}
    CheckWindow -->|否| ErrEarly["CAPA_EFFECTIVENESS_INVALID"]
    CheckWindow -->|是| Decision{"outcome 取值"}
    Decision -->|EFFECTIVE| Effective["target=EFFECTIVE<br/>reopen=false<br/>escalate=false"]
    Decision -->|INEFFECTIVE| Ineffective["target=REOPENED<br/>reopen=true<br/>escalate=true"]
    Effective --> Update["更新 CAPA 表"]
    Ineffective --> Update
    Update --> Audit["写入审计事件"]
    Audit --> Outbox["写入出站消息"]
    Outbox --> End(["返回更新后结果"])
```

**图表来源**
- [crates/qms-api/src/routes/quality.rs:1040-1217](file://crates/qms-api/src/routes/quality.rs#L1040-L1217)
- [crates/qms-kernel/src/capa.rs:227-260](file://crates/qms-kernel/src/capa.rs#L227-L260)

#### 成功响应字段

| 字段 | 说明 |
|---|---|
| `id` | CAPA 标识 |
| `status` | 新状态：`EFFECTIVE` 或 `REOPENED` |
| `outcome` | 原始评审结果 |
| `reopen` | 是否触发重开 |
| `escalate` | 是否需要升级 |
| `reopened_count` | 原计数加上本次 reopen 后的计数 |
| `evidence` | 有效性评审证据 |
| `reviewer_actor_id` | 评审者 |
| `reviewed_at` | 评审时间 |
| `metric_result` | 指标结果 |

Dry run 下响应额外包含 `dry_run=true`，且不更新数据库。

**小节来源**
- [crates/qms-api/src/routes/quality.rs:1040-1217](file://crates/qms-api/src/routes/quality.rs#L1040-L1217)
- [crates/qms-kernel/src/capa.rs:227-260](file://crates/qms-kernel/src/capa.rs#L227-L260)
- [crates/qms-kernel/tests/capa_and_recall.rs:104-167](file://crates/qms-kernel/tests/capa_and_recall.rs#L104-L167)

## 依赖关系分析

CAPA API 对外暴露两条端点，对内依赖鉴权扩展、数据库访问、审计写入、出站消息注入以及内核 CAPA 逻辑。

```mermaid
graph LR
    Create["POST /api/v1/capas"]
    Effectiveness["POST /api/v1/capas/{id}/effectiveness"]
    Authorize["Action::WriteRecord / Action::ApproveEffectiveness"]
    Validate["validate_plan"]
    Apply["apply_effectiveness"]
    AppendAudit["append_audit"]
    InsertOutbox["insert_outbox"]
    Table["capas 表"]

    Create --> Authorize
    Create --> Validate
    Create --> AppendAudit
    Create --> InsertOutbox
    Create --> Table

    Effectiveness --> Authorize
    Effectiveness --> Apply
    Effectiveness --> AppendAudit
    Effectiveness --> InsertOutbox
    Effectiveness --> Table

    Validate --> Table
    Apply --> Table
```

**图表来源**
- [crates/qms-api/src/routes/quality.rs:898-1217](file://crates/qms-api/src/routes/quality.rs#L898-L1217)

**小节来源**
- [crates/qms-api/src/routes/quality.rs:898-1217](file://crates/qms-api/src/routes/quality.rs#L898-L1217)

## 性能考虑

- CAPA 创建和有效性评审均在一个租户事务内执行：数据写入、审计日志和出站消息写入在同一事务边界内。
- 有效性评审会加锁读取 CAPA 行后进行状态计算；若并发评审同一 CAPA，事务串行化可避免重复计数问题。
- Dry run 分支提前返回，不调用写库操作，可降低批量测试成本。
- 评审结果只增加一个整数字段 `reopened_count`，不需要复杂重算，属于 O(1) 写代价。

[本节不直接分析具体代码片段，因此不提供小节来源]

## 故障排查指南

常见 CAPA 错误如下表：

| 错误场景 | 内核错误 | HTTP 错误码 | 错误代码 | 用户提示要点 |
|---|---|---|---|---|
| 缺少有效性标准 | `MissingCriteria` | 422 | `CAPA_PLAN_INVALID` | CAPA 必须声明有效性标准 |
| 缺少指标 | `MissingMetric` | 422 | `CAPA_PLAN_INVALID` | CAPA 必须声明有效性度量 |
| 缺少根因 | `MissingRootCause` | 422 | `CAPA_PLAN_INVALID` | CAPA 必须声明根因 |
| 缺少根因证据 | `MissingEvidence` | 422 | `CAPA_PLAN_INVALID` | CAPA 必须引用至少一项根因证据 |
| 缺少评审者 | `MissingReviewer` | 422 | `CAPA_PLAN_INVALID` | CAPA 必须指定独立评审者 |
| 观察窗口结束早于开始 | `InvalidObservationWindow` | 422 | `CAPA_PLAN_INVALID` | 观察窗口起止时间必须有序 |
| 评审者与负责人相同 | `ReviewerEqualsOwner` | 422 | `CAPA_PLAN_INVALID` | 评审者必须独立于负责人 |
| 不在可评审状态 | `NotInReviewableState` | 422 | `CAPA_EFFECTIVENESS_INVALID` | 只有 `IN_PROGRESS` 或 `EFFECTIVENESS_REVIEW` 可记录有效性 |
| 有效性证据为空 | `MissingEffectivenessEvidence` | 422 | `CAPA_EFFECTIVENESS_INVALID` | 有效性评审必须引用证据 |
| 评审时间早于观察窗结束 | `ReviewBeforeWindowEnd` | 422 | `CAPA_EFFECTIVENESS_INVALID` | 有效性不可在观察窗结束前评审 |
| 尝试关闭非生效 CAPA | `InvalidTransition` | 422 | `CAPA_INVALID_TRANSITION` | 只有 `EFFECTIVE` 状态的 CAPA 可关闭 |

此外，有效性 `outcome` 不是已知取值时，API 层会返回校验错误；创建接口中，`due_date` 未提供时会退化为观察窗结束时间。

**小节来源**
- [crates/qms-kernel/src/capa.rs:72-150](file://crates/qms-kernel/src/capa.rs#L72-L150)
- [crates/qms-kernel/src/capa.rs:198-260](file://crates/qms-kernel/src/capa.rs#L198-L260)
- [crates/qms-api/src/routes/quality.rs:205-210](file://crates/qms-api/src/routes/quality.rs#L205-L210)
- [crates/qms-api/src/routes/quality.rs:1048-1058](file://crates/qms-api/src/routes/quality.rs#L1048-L1058)

## 结论

CAPA 计划与有效性评审由 API 层负责任务编排和领域交互，由内核层承担状态规则和错误分类。创建接口支持 dry run 预览，并在真实创建后生成 `CAPA_CREATED` 审计事件和 `qms.capa.created` 出站消息。有效性接口严格限制观察窗结束前的评审，保证独立性、证据充分性和状态机正确性；无效评审会通过 `reopen` 与 `escalate` 标志驱动后续整改闭环。

[本节不直接分析具体代码片段，因此不提供小节来源]

## 附录：curl 示例、错误码表与对象协同顺序

### curl 示例

以下示例仅展示请求结构与典型参数。实际时间戳应使用 ISO 格式，UUID 需替换为真实值。

创建 CAPA 计划：

```bash
curl --request POST \
  --header "Content-Type: application/json" \
  --data '{
    "event_id": "<事件 UUID>",
    "title": "批间杂质异常",
    "root_cause": "原料供应商变更导致波动",
    "root_cause_evidence": [{"id":"<证据 UUID>","type":"LAB_RESULT"}],
    "criteria": "连续三批杂质不超过限度",
    "metric": "impurity_count",
    "observation_window_start": "2026-01-01T00:00:00Z",
    "observation_window_end": "2026-02-01T00:00:00Z",
    "owner_actor_id": "<负责人 UUID>",
    "reviewer_actor_id": "<评审者 UUID>"
  }' \
  http://localhost:8080/api/v1/capas?_dry_run=true
```

评审 CAPA 有效性：

```bash
curl --request POST \
  --header "Content-Type: application/json" \
  --data '{
    "outcome": "EFFECTIVE",
    "evidence": [{"id":"<证据 UUID>","type":"LAB_SUMMARY"}],
    "reviewer_actor_id": "<评审者 UUID>",
    "reviewed_at": "2026-02-05T10:00:00Z",
    "metric_result": "0 次超标"
  }' \
  http://localhost:8080/api/v1/capas/<CAPA UUID>/effectiveness?_dry_run=true
```

### 错误码汇总表

| 错误代码 | 对应场景 |
|---|---|
| `CAPA_PLAN_INVALID` | 缺少标准、指标、根因、证据或评审者，观察窗口无序，或评审者等于负责人 |
| `CAPA_EFFECTIVENESS_INVALID` | 不在可评审状态、缺乏有效性证据、或在观察窗结束前评审 |
| `CAPA_INVALID_TRANSITION` | 非 `EFFECTIVE` 状态尝试关闭 |
| `CAPA_CLOSED_ONLY_AFTER_EFFECTIVE` | 业务规则禁止非生效 CAPA 关闭（关闭规则来自内核 `can_close`） |

**小节来源**
- [crates/qms-kernel/src/capa.rs:97-150](file://crates/qms-kernel/src/capa.rs#L97-L150)
- [crates/qms-kernel/src/capa.rs:260-269](file://crates/qms-kernel/src/capa.rs#L260-L269)

### 与对象 transition、esign 的协同调用顺序

推荐调用顺序为：

1. 创建 CAPA：`POST /api/v1/capas`，获得 `id`、`status=IN_PROGRESS`。
2. 执行纠正措施并等待观察窗结束。
3. 评审有效性：`POST /api/v1/capas/{id}/effectiveness`。
   - 结果为 `EFFECTIVE`：CAPA 变为 `EFFECTIVE`，可以随事件过渡到关闭阶段。
   - 结果为 `INEFFECTIVE`：CAPA 变为 `REOPENED`，`reopen=true`，`escalate=true`，`reopened_count` 递增；应继续整改后再评审。
4. 当事件具备关闭条件且 CAPA 为 `EFFECTIVE` 时，再执行事件的 `transition`。
5. 如关闭步骤需要电子签名，应在确认所有证据、评审结果与关闭条件满足之后调用 `esign`。

CAPA 创建后会自动写入：

- 审计事件 `CAPA_CREATED`。
- 出站消息 `qms.capa.created`。

有效性评审后会自动写入：

- 审计事件 `CAPA_EFFECTIVENESS_REVIEWED`。
- 出站消息 `qms.capa.effectiveness_reviewed`。

**小节来源**
- [crates/qms-api/src/routes/quality.rs:986-1040](file://crates/qms-api/src/routes/quality.rs#L986-L1040)
- [crates/qms-api/src/routes/quality.rs:1129-1176](file://crates/qms-api/src/routes/quality.rs#L1129-L1176)