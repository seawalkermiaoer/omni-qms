# CAPA 与有效性评估专题

<cite>
**本文档引用的文件**
- [crates/qms-kernel/src/capa.rs](file://crates/qms-kernel/src/capa.rs)
- [crates/qms-api/src/routes/quality.rs](file://crates/qms-api/src/routes/quality.rs)
- [apps/web/src/features/capa/CapaPanel.tsx](file://apps/web/src/features/capa/CapaPanel.tsx)
- [apps/web/src/features/capa/CapaPlanForm.tsx](file://apps/web/src/features/capa/CapaPlanForm.tsx)
- [apps/web/src/features/capa/CapaSection.tsx](file://apps/web/src/features/capa/CapaSection.tsx)
- [apps/web/src/features/capa/CapaPanel.test.tsx](file://apps/web/src/features/capa/CapaPanel.test.tsx)
- [apps/web/src/features/capa/CapaPlanForm.test.tsx](file://apps/web/src/features/capa/CapaPlanForm.test.tsx)
- [apps/web/src/features/capa/CapaSection.test.tsx](file://apps/web/src/features/capa/CapaSection.test.tsx)
- [crates/qms-kernel/tests/capa_and_recall.rs](file://crates/qms-kernel/tests/capa_and_recall.rs)
- [apps/web/src/shared/api/data.ts](file://apps/web/src/shared/api/data.ts)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介

本专题聚焦质量管理系统（QMS）中的 CAPA（纠正预防措施）能力，覆盖以下内容：

- **CAPA 计划表单与分段编辑**：前端 `CapaPlanForm` 负责字段收集与本地校验，`CapaSection` 作为容器协调“创建计划”和“有效性评审”两个阶段。
- **CAPA 有效性评估接口与闭环判定**：后端 `create_capa` / `capa_effectiveness` 路由承载业务逻辑，内核层 `crates/qms-kernel/src/capa.rs` 提供可重用的状态机、验证函数与错误类型。
- **CAPA 面板与质量事件、缺陷解决的联动**：`CapaSection` 以 `eventId` 为上下文嵌入工作区，通过 API 把 CAPA 关联到质量事件对象。
- **服务端 quality 路由中的 CAPA 处理能力**：质量模块统一处理拦截、CAPA、召回数量对账等能力。
- **与保留、召回等其他能力的组合场景**：内核测试 `capa_and_recall.rs` 验证 CAPA 有效性判定与召回数量平衡的组合行为。

本文从用户可见的界面，逐层向下到服务层与领域内核，给出字段定义、状态流转与调用链示例。

## 项目结构

CAPA 相关代码分布在三个层次，分层清晰：

```mermaid
graph TB
    subgraph "Web 前端"
        CF["CapaPlanForm.tsx<br/>计划表单"]
        CP["CapaPanel.tsx<br/>有效性评审面板"]
        CS["CapaSection.tsx<br/>区块容器"]
    end

    subgraph "API 路由层"
        QRS["routes/quality.rs<br/>create_capa<br/>capa_effectiveness"]
    end

    subgraph "领域内核"
        KC["capa.rs<br/>CapaState / validate_plan<br/>apply_effectiveness / can_close"]
    end

    subgraph "数据持久化"
        SQL[("PostgreSQL<br/>plan / status / evidence")]
    end

    CF --> CS
    CP --> CS
    CS --> QRS
    QRS --> KC
    QRS --> SQL
```

**图表来源**
- [apps/web/src/features/capa/CapaSection.tsx:1-75](file://apps/web/src/features/capa/CapaSection.tsx#L1-L75)
- [apps/web/src/features/capa/CapaPlanForm.tsx:1-165](file://apps/web/src/features/capa/CapaPlanForm.tsx#L1-L165)
- [apps/web/src/features/capa/CapaPanel.tsx:1-128](file://apps/web/src/features/capa/CapaPanel.tsx#L1-L128)
- [crates/qms-api/src/routes/quality.rs:900-1191](file://crates/qms-api/src/routes/quality.rs#L900-L1191)
- [crates/qms-kernel/src/capa.rs:1-269](file://crates/qms-kernel/src/capa.rs#L1-L269)

**本节来源**
- [apps/web/src/features/capa/CapaSection.tsx:1-75](file://apps/web/src/features/capa/CapaSection.tsx#L1-L75)
- [crates/qms-kernel/src/capa.rs:1-269](file://crates/qms-kernel/src/capa.rs#L1-L269)
- [crates/qms-api/src/routes/quality.rs:900-1191](file://crates/qms-api/src/routes/quality.rs#L900-L1191)

## 核心组件

### 领域内核层：状态机与验证

内核层是 CAPA 的权威模型，定义了所有状态、输入结构和验证规则：

| 名称 | 类型 | 说明 |
| --- | --- | --- |
| `CapaState` | 枚举（SCREAMING_SNAKE_CASE） | `OPEN` → `IN_PROGRESS` → `EFFECTIVENESS_REVIEW` → `EFFECTIVE` / `INEFFECTIVE` → `REOPENED` → `CLOSED` |
| `CapaPlan` | 结构体 | 根因、根因证据、判定标准 `criteria`、度量指标 `metric`、观察窗口起止、责任人、审核人、到期日 |
| `EffectivenessInput` | 结构体 | 有效性结论 `outcome`、有效性证据列表、审核人、评审时间 `reviewed_at`、指标结果 `metric_result` |
| `EffectivenessResult` | 结构体 | 产生状态 `resulting_state`、是否重新打开 `reopen`、是否需要升级 `escalate` |
| `validate_plan` | 函数 | 验证计划全部必填与约束 |
| `apply_effectiveness` | 函数 | 应用有效性评审，返回新的状态与动作标志 |
| `can_close` | 函数 | 仅当 CAPA 处于 `Effective` 时允许关闭 |
| `CapaError` | 枚举 | 分类错误码 `CAPA_PLAN_INVALID`、`CAPA_EFFECTIVENESS_INVALID`、`CAPA_INVALID_TRANSITION` |

其中 `is_reviewable()` 限定只有 `IN_PROGRESS` 与 `EFFECTIVENESS_REVIEW` 两个状态可以记录有效性评审；`as_str()` / `parse()` 负责前后端字符串往返。

**本节来源**
- [crates/qms-kernel/src/capa.rs:1-269](file://crates/qms-kernel/src/capa.rs#L1-L269)
- [crates/qms-kernel/tests/capa_and_recall.rs:1-200](file://crates/qms-kernel/tests/capa_and_recall.rs#L1-L200)

### 服务端 quality 路由：创建 CAPA 与有效性评审

质量路由 `routes/quality.rs` 暴露两个 REST 端点：

- **创建 CAPA**（`POST create_capa`）：解析请求体 → 构造 `CapaPlan` → 调用 `validate_plan` → 写入数据库 → 以 `IN_PROGRESS` 状态返回完整的 `Capa` 对象。
- **提交有效性评审**（`POST capa_effectiveness`）：按路径参数取 `capa_id` → 读取当前状态与计划 → 构造 `EffectivenessInput` → 调用 `apply_effectiveness` → 更新状态并返回 `EffectivenessResult`。

响应序列化由 `capa_json` 完成，包含 `id`、`event_id`、`title`、`root_cause`、`root_cause_evidence`、`criteria`、`metric`、观察窗口、责任人、审核人、`due_date`、`status`、`reopened_count`、`effectiveness_outcome` 等字段。错误由 `capa_error` 映射为 HTTP 错误响应。

前端通过 `QmsDataApi` 暴露两个方法：`createCapa(input)` 和 `submitCapaEffectiveness(input)`。

**本节来源**
- [crates/qms-api/src/routes/quality.rs:1-200](file://crates/qms-api/src/routes/quality.rs#L1-L200)
- [crates/qms-api/src/routes/quality.rs:900-1191](file://crates/qms-api/src/routes/quality.rs#L900-L1191)
- [apps/web/src/shared/api/data.ts:54-66](file://apps/web/src/shared/api/data.ts#L54-L66)

### 前端：分段式编辑的两段式界面

前端将 CAPA 编辑拆分为两段：

1. **计划表单** `CapaPlanForm.tsx`：在 CAPA 未创建前显示。字段包括标题、根因、判定标准、度量指标、观察窗口起止、责任人、审核人、到期日，以及根因证据行。本地校验失败时展示多类中文提示文案。
2. **有效性评审面板** `CapaPanel.tsx`：在计划成功后显示。展示根因、判定标准、度量指标、观察窗口、责任人，并提供有效性结论（有效 / 无效）、有效性证据、审核人、评审时间、指标结果的输入与校验。
3. **区块容器** `CapaSection.tsx`：通过 `useState` 管理 `capa`、`result`、`error` 三个状态，使用 `useMutation` 分别绑定 `api.createCapa` 与 `api.submitCapaEffectiveness`；成功或失败后切换 UI 分支。

错误消息统一通过 `translateError` 结合错误 code（例如 `CAPA_PLAN_INVALID`）生成可读文本。

**本节来源**
- [apps/web/src/features/capa/CapaPlanForm.tsx:1-165](file://apps/web/src/features/capa/CapaPlanForm.tsx#L1-L165)
- [apps/web/src/features/capa/CapaPanel.tsx:1-128](file://apps/web/src/features/capa/CapaPanel.tsx#L1-L128)
- [apps/web/src/features/capa/CapaSection.tsx:1-75](file://apps/web/src/features/capa/CapaSection.tsx#L1-L75)

## 架构总览

下图展示一次完整的有效性评审调用的调用链：从用户点击按钮到数据库落盘再到状态反馈。

```mermaid
sequenceDiagram
    participant User as "用户"
    participant Panel as "CapaPanel.tsx"
    participant Section as "CapaSection.tsx"
    participant DataApi as "QmsDataApi"
    participant Route as "routes/quality.rs capa_effectiveness"
    participant Kernel as "capa.rs apply_effectiveness"
    participant DB as "PostgreSQL"

    User->>Panel: 选择结论、填写证据、审核人、时间、指标结果
    Panel->>Panel: 本地校验（证据非空/时间>=窗口结束）
    Panel->>Section: onSubmitEffectiveness(input)
    Section->>DataApi: submitCapaEffectiveness(input)
    DataApi->>Route: POST capa_effectiveness (body, path id)
    Route->>DB: 读取 CAPA 状态与 plan
    Route->>Kernel: apply_effectiveness(state, plan, input)
    Kernel-->>Route: EffectivenessResult{resulting_state, reopen, escalate}
    Route->>DB: 更新 CAPA 状态
    Route-->>DataApi: 返回值包含 new status/reopen/escalate
    DataApi-->>Section: 成功回调
    Section-->>Panel: result 状态
    Panel-->>User: 展示结论、重新打开计数、升级提示
```

**图表来源**
- [apps/web/src/features/capa/CapaPanel.tsx:20-52](file://apps/web/src/features/capa/CapaPanel.tsx#L20-L52)
- [apps/web/src/features/capa/CapaSection.tsx:38-52](file://apps/web/src/features/capa/CapaSection.tsx#L38-L52)
- [crates/qms-api/src/routes/quality.rs:1039-1191](file://crates/qms-api/src/routes/quality.rs#L1039-L1191)
- [crates/qms-kernel/src/capa.rs:226-246](file://crates/qms-kernel/src/capa.rs#L226-L246)

## 详细组件分析

### 计划表单字段与本地校验

`CapaPlanForm` 提交的字段集合对应内核 `CapaPlan`：

| 字段 | 类型 | 校验规则 | 对应内核错误 |
| --- | --- | --- | --- |
| `title` | 字符串 | 非空 | 无（仅前端提示） |
| `rootCause` | 字符串 | 非空 | `MissingRootCause` |
| `criteria` | 字符串 | 非空 | `MissingCriteria` |
| `metric` | 字符串 | 非空 | `MissingMetric` |
| `observationWindowStart` / `observationWindowEnd` | ISO 日期 | 均非空且 `end > start` | `InvalidObservationWindow` |
| `ownerActorId` | 字符串 | 非空 | 无（仅前端提示） |
| `reviewerActorId` | 字符串 | 非空且 ≠ owner | `ReviewerEqualsOwner` |
| `dueDate` | 字符串 | 非空 | 无（仅前端提示） |
| `rootCauseEvidence` | EvidenceRef 数组 | 至少一行有效引用 | `MissingEvidence` |

注意：前端校验是双重保护——`CapaPlanForm` 做体验友好的即时校验，后端 `validate_plan` 再次执行同样的语义校验，保证即使绕过前端也能被拒绝。

**本节来源**
- [apps/web/src/features/capa/CapaPlanForm.tsx:18-73](file://apps/web/src/features/capa/CapaPlanForm.tsx#L18-L73)
- [crates/qms-kernel/src/capa.rs:200-225](file://crates/qms-kernel/src/capa.rs#L200-L225)

### 有效性评审面板字段与校验

`CapaPanel` 接收一个只读的 `capa` 对象以及可选的 `result`，提交时为 `EffectivenessInput`：

| 字段 | 说明 | 校验规则 |
| --- | --- | --- |
| `capaId` | 来自传入的 `capa.id` | — |
| `outcome` | `EFFECTIVE` / `INEFFECTIVE` | 必填 |
| `evidence` | EvidenceRef 数组 | 非空 |
| `reviewerActorId` | 审核人标识 | 非空 |
| `reviewedAt` | 评审时间 | 非空且 ≥ `capa.observationWindowEnd` |
| `metricResult` | 指标结果 | 非空 |

当结果为 `INEFFECTIVE` 时，面板会提示“无效结论会重新打开 CAPA”；若收到后端已执行的 `result.reopen` 与 `result.escalate`，则显示“CAPA 已重新打开”和“需要升级处理”。

**本节来源**
- [apps/web/src/features/capa/CapaPanel.tsx:20-52](file://apps/web/src/features/capa/CapaPanel.tsx#L20-L52)
- [apps/web/src/features/capa/CapaPanel.test.tsx:1-130](file://apps/web/src/features/capa/CapaPanel.test.tsx#L1-L130)

### CAPA 区块容器与联动

`CapaSection` 是 CAPA 在工作区中的挂载点：

- 接受 `api: QmsDataApi` 与 `eventId: string | null`。
- `createMutation.onSuccess` 保存创建的 `Capa` 对象并清除 `result` 与 `error`，从而切换到有效性评审面板。
- `effectivenessMutation.onSuccess` 保存后端返回的 `EffectivenessResult`，用于渲染结论区域。
- `errorMessage` 从异常中取出 `code` 并拼接详情，使错误信息可本地化。

这意味着：CAPA 的生命周期完全内聚于该区块，外部只需要把 API 注入进来，就能获得“先计划、后评审”的分段式编辑体验。

**本节来源**
- [apps/web/src/features/capa/CapaSection.tsx:1-75](file://apps/web/src/features/capa/CapaSection.tsx#L1-L75)
- [apps/web/src/features/capa/CapaSection.test.tsx:1-145](file://apps/web/src/features/capa/CapaSection.test.tsx#L1-L145)

### 有效性评估流程图

```mermaid
flowchart TD
    Start(["提交有效性评审"]) --> Read["读取 CAPA 当前状态与计划"]
    Read --> Reviewable{"当前状态可评审？<br/>IN_PROGRESS 或 EFFECTIVENESS_REVIEW"}
    Reviewable -->|否| ErrState["返回 NotInReviewableState"]
    Reviewable -->|是| HasEvid["有效性证据非空？"]
    HasEvid -->|否| ErrEvid["返回 MissingEffectivenessEvidence"]
    HasEvid -->|是| TimeOk{"评审时间 >= 观察窗口结束？"}
    TimeOk -->|否| ErrTime["返回 ReviewBeforeWindowEnd"]
    TimeOk -->|是| Decide{"结论 = Effective 还是 Ineffective？"}
    Decide -->|Effective| StateEff["new state = EFFECTIVE<br/>reopen=false, escalate=false"]
    Decide -->|Ineffective| StateReop["new state = REOPENED<br/>reopen=true, escalate=true"]
    StateEff --> Persist["写入数据库并重放 outbox"]
    StateReop --> Persist
    Persist --> Done(["返回 EffectivenessResult"])
```

**图表来源**
- [crates/qms-kernel/src/capa.rs:226-246](file://crates/qms-kernel/src/capa.rs#L226-L246)
- [crates/qms-api/src/routes/quality.rs:1039-1191](file://crates/qms-api/src/routes/quality.rs#L1039-L1191)

**本节来源**
- [crates/qms-kernel/src/capa.rs:200-269](file://crates/qms-kernel/src/capa.rs#L200-L269)
- [crates/qms-api/src/routes/quality.rs:1039-1191](file://crates/qms-api/src/routes/quality.rs#L1039-L1191)

### 状态流转图

```mermaid
stateDiagram-v2
    [*] --> Open
    Open --> InProgress : "create_capa 成功"
    InProgress --> EffectivenessReview : "进入评审状态"
    EffectivenessReview --> Effective : "应用 Effective"
    EffectivenessReview --> Reopened : "应用 Ineffective"
    Ineffective --> Reopened : "重新回到 REOPENED"
    Effective --> Closed : "can_close 允许关闭"
    Reopened --> InProgress : "重新执行纠正措施"
    Closed --> [*]
```

**图表来源**
- [crates/qms-kernel/src/capa.rs:10-50](file://crates/qms-kernel/src/capa.rs#L10-L50)
- [crates/qms-kernel/src/capa.rs:246-269](file://crates/qms-kernel/src/capa.rs#L246-L269)
- [crates/qms-kernel/tests/capa_and_recall.rs:170-200](file://crates/qms-kernel/tests/capa_and_recall.rs#L170-L200)

**本节来源**
- [crates/qms-kernel/src/capa.rs:1-269](file://crates/qms-kernel/src/capa.rs#L1-L269)
- [crates/qms-kernel/tests/capa_and_recall.rs:150-200](file://crates/qms-kernel/tests/capa_and_recall.rs#L150-L200)

### 与保留、召回的组合场景

CAPA 并非孤立能力，它与召回（recall）共享同一套质量数据模型。内核测试 `capa_and_recall.rs` 同时覆盖了：

- **CAPA 完整性校验**：缺失判定标准、度量、根因、证据或审核人都会触发相应 `CapaError`。
- **观察窗口顺序校验**：结束时间早于开始时间时报错。
- **审核人独立性校验**：审核人等于责任人时报错。
- **有效性评审时机校验**：观察窗口结束前提交评审报 `ReviewBeforeWindowEnd`。
- **有效性结论语义**：有效 → `Effective`；无效 → `Reopened` + `reopen` + `escalate`。
- **关闭约束**：仅 `Effective` 状态可通过 `can_close`。
- **召回数量对账**：受影响总量必须等于 `inventory_held + recovered_pending_disposal + disposed + in_transit_controlled + unrecovered`，每项差额都需要命名解释。

这些测试表明：失效 CAPA 会导致对象进入 `REOPENED` 并标记升级（`escalate`），从而可能驱动召回流程继续推进，而不会静默停留在中间态。

**本节来源**
- [crates/qms-kernel/tests/capa_and_recall.rs:1-200](file://crates/qms-kernel/tests/capa_and_recall.rs#L1-L200)

## 依赖关系分析

```mermaid
graph LR
    CapaSection["CapaSection.tsx"] --> CapaPlanForm["CapaPlanForm.tsx"]
    CapaSection --> CapaPanel["CapaPanel.tsx"]
    CapaPlanForm --> EvidenceRefRows["shared/components/EvidenceRefRows"]
    CapaPanel --> EvidenceRefRows
    CapaSection --> DataApi["shared/api/data.ts"]
    DataApi --> QualityRoute["routes/quality.rs"]
    QualityRoute --> KernelCapa["kernel/capa.rs"]
    QualityRoute --> Database["PostgreSQL"]
    KernelCapa --> ErrorType["CapaError / CapaState"]
```

**图表来源**
- [apps/web/src/features/capa/CapaSection.tsx:1-75](file://apps/web/src/features/capa/CapaSection.tsx#L1-L75)
- [apps/web/src/features/capa/CapaPlanForm.tsx:1-165](file://apps/web/src/features/capa/CapaPlanForm.tsx#L1-L165)
- [apps/web/src/features/capa/CapaPanel.tsx:1-128](file://apps/web/src/features/capa/CapaPanel.tsx#L1-L128)
- [apps/web/src/shared/api/data.ts:54-66](file://apps/web/src/shared/api/data.ts#L54-L66)
- [crates/qms-api/src/routes/quality.rs:900-1191](file://crates/qms-api/src/routes/quality.rs#L900-L1191)
- [crates/qms-kernel/src/capa.rs:1-269](file://crates/qms-kernel/src/capa.rs#L1-L269)

关键依赖特征：

- **单向耦合**：前端只依赖 `QmsDataApi` 接口，不感知后端实现细节；路由层依赖内核不可变验证函数，便于单测复用。
- **错误向上冒泡**：`CapaError.code()` 输出稳定的短码，前端据此拼接本地化提示。
- **内核可重入性**：`validate_plan` / `apply_effectiveness` / `can_close` 均为纯函数签名，既被服务层调用，也被集成测试直接断言。

**本节来源**
- [crates/qms-kernel/src/capa.rs:50-120](file://crates/qms-kernel/src/capa.rs#L50-L120)
- [crates/qms-api/src/routes/quality.rs:205-266](file://crates/qms-api/src/routes/quality.rs#L205-L266)

## 性能考量

- **前端局部状态**：`CapaSection` 用 React `useState` 维护单个 CAPA 对象，不引入额外全局查询缓存；计划创建成功后立即置入状态树，避免二次网络请求。
- **服务端一次性加载**：`capa_effectiveness` 在事务内读取一次 CAPA 行后再写入，避免竞态下的状态回退。
- **验证零拷贝**：`validate_plan` 与 `apply_effectiveness` 均为值拷贝与比较操作，不涉及 I/O，适合在服务层快速短路失败。
- **可扩展点**：若未来需要批量评审，当前函数签名天然支持循环调用，无需重构业务逻辑。

## 故障排查指南

常见错误及其定位方式如下表：

| 现象 | 可能的原因 | 定位位置 |
| --- | --- | --- |
| 表单无法提交，提示“缺少判定标准” | `criteria` 为空串 | `CapaPlanForm.tsx` 的 `handleSubmit` |
| 后端返回 `CAPA_PLAN_INVALID` | 任意一项 `validate_plan` 失败 | `routes/quality.rs` 的 `capa_error` |
| 后端返回 `CAPA_EFFECTIVENESS_INVALID` | 评审时间过早或缺少有效性证据 | `apply_effectiveness` |
| 后端返回 `CAPA_INVALID_TRANSITION` | 在非 `Effective` 状态下尝试关闭 | `can_close` |
| “审核人必须独立于责任人” | 前端与后端均校验 `reviewer == owner` | `validate_plan`、`CapaPlanForm` |
| “评审时间不得早于观察窗口结束” | `reviewed_at < observation_window_end` | `apply_effectiveness`、`CapaPanel` |

排查建议：

1. 先观察前端 `errors` 数组内容，确认是否为纯前端校验失败。
2. 若通过了前端校验，查看网络响应的错误 body 中的 `code` 字段。
3. 根据 code 定位对应的 `CapaError` 变体，再检查输入数据是否满足 `validate_plan` / `apply_effectiveness` / `can_close` 的约束。
4. 对状态问题，使用 `Crates/qms-kernel/tests/capa_and_recall.rs` 中的测试用例思路进行复现。

**本节来源**
- [apps/web/src/features/capa/CapaPanel.tsx:20-52](file://apps/web/src/features/capa/CapaPanel.tsx#L20-L52)
- [apps/web/src/features/capa/CapaPlanForm.tsx:18-73](file://apps/web/src/features/capa/CapaPlanForm.tsx#L18-L73)
- [apps/web/src/features/capa/CapaSection.tsx:16-36](file://apps/web/src/features/capa/CapaSection.tsx#L16-L36)
- [crates/qms-kernel/src/capa.rs:50-120](file://crates/qms-kernel/src/capa.rs#L50-L120)

## 结论

CAPA 专题展现了典型的“三层解耦 + 双层校验”设计：

- **内核层**提供唯一真实的状态机、验证与转换函数，`CapaState`、`validate_plan`、`apply_effectiveness`、`can_close` 四者构成完整闭环。
- **服务层**通过 quality 路由把 HTTP 契约与领域模型对接，并把错误收敛为带 code 的统一格式。
- **前端**把复杂生命周期折叠为“计划 → 评审”两段式界面，用 `useState` + `useMutation` 串联两次远程调用，并在失败时展示可本地化的错误信息。

在组合场景上，失效 CAPA 的 `reopen` / `escalate` 标志会向召回、保留、拦截等下游能力发出信号，形成从事件发现到纠正措施、再到有效性验证的端到端质量闭环。