# 围堵措施（Containment）

<cite>
**本文引用的文件**   
- [containment.rs](file://crates/qms-kernel/src/containment.rs)
- [fsm.rs](file://crates/qms-kernel/src/fsm.rs)
- [quality.rs](file://crates/qms-api/src/routes/quality.rs)
- [events.rs](file://crates/qms-api/src/routes/events.rs)
- [ContainmentForm.tsx](file://apps/web/src/features/containment/ContainmentForm.tsx)
- [ContainmentPanel.tsx](file://apps/web/src/features/containment/ContainmentPanel.tsx)
- [qmsData.ts](file://apps/web/src/shared/api/qmsData.ts)
- [wire.ts](file://apps/web/src/shared/api/wire.ts)
- [types.ts](file://apps/web/src/shared/types.ts)
- [containment-receipts.spec.ts](file://apps/web/e2e/containment-receipts.spec.ts)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构与职责边界](#项目结构与职责边界)
3. [核心概念与状态机设计](#核心概念与状态机设计)
4. [来源回执校验流程](#来源回执校验流程)
5. `ReportedStatus` 与 `ActualState` 的组合语义](#reportedstatus-与-actualstate-的组合语义)
6. [错误码对照表](#错误码对照表)
7. [前端表单字段与本地校验规则](#前端表单字段与本地校验规则)
8. [控制面板渲染逻辑](#控制面板渲染逻辑)
9. [REST API 路由衔接点](#rest-api-路由衔接点)
10. [依赖关系分析](#依赖关系分析)
11. [性能与幂等性考虑](#性能与幂等性考虑)
12. [常见问题排查](#常见问题排查)
13. [总结](#总结)

## 引言

围堵措施用于在对质量事件进行进一步调查或纠正预防措施之前，阻止受影响产品继续流转。该文档聚焦以下关键能力：

- 围堵动作的生命周期从“待处理”进入“已确认”，再根据上游回执进入“已核实”或“失败”。
- 上游系统回传的“来源回执”必须通过命令 ID、源系统与实际状态的三重校验。
- “正在核实”的判定需要回执状态为接受或已验证、实际物理状态为“被隔离”，并至少提供一条证据引用。
- 前端表单对必填项、数量和日期做本地校验，后端路由把回执映射回内核的状态转移函数。
- 升级由截止时间驱动，手动回退是绕过无法联系的上游系统的受控途径。
- 已核实的冻结不可降级，重复回执在幂等键保护下可以安全重试。

## 项目结构与职责边界

```mermaid
graph TB
    subgraph "前端"
        form["ContainmentForm<br/>本地表单校验"]
        panel["ContainmentPanel<br/>状态面板渲染"]
        wire["wire.ts<br/>JSON Schema 校验"]
        data["qmsData.ts<br/>REST 调用与数据映射"]
        types["types.ts<br/>TypeScript 类型"]
    end

    subgraph "API 层"
        quality["routes/quality.rs<br/>围堵 REST 路由"]
        events["routes/events.rs<br/>结案阻塞检查"]
    end

    subgraph "内核"
        fsm["fsm.rs<br/>QualityEvent 状态机"]
        containment["containment.rs<br/>状态机与回执规则"]
    end

    source["源系统"]

    form --> data
    panel --> data
    data --> quality
    quality --> containment
    quality --> events
    events --> fsm
    quality --> containment
    source --> quality
    containment --> fsm
```

**图示来源**  
- [ContainmentForm.tsx:1-200](file://apps/web/src/features/containment/ContainmentForm.tsx#L1-L200)
- [ContainmentPanel.tsx:1-50](file://apps/web/src/features/containment/ContainmentPanel.tsx#L1-L50)
- [qmsData.ts:1-200](file://apps/web/src/shared/api/qmsData.ts#L1-L200)
- [quality.rs:305-872](file://crates/qms-api/src/routes/quality.rs#L305-L872)
- [events.rs:308-458](file://crates/qms-api/src/routes/events.rs#L308-L458)
- [fsm.rs:1-200](file://crates/qms-kernel/src/fsm.rs#L1-L200)
- [containment.rs:1-300](file://crates/qms-kernel/src/containment.rs#L1-L300)

前端负责交互和轻量校验；API 路由负责参数解析、事务与审计；内核负责纯函数式的状态转移、回执规则和升级计算。

**小节来源**  
- [ContainmentForm.tsx:1-200](file://apps/web/src/features/containment/ContainmentForm.tsx#L1-L200)
- [ContainmentPanel.tsx:1-50](file://apps/web/src/features/containment/ContainmentPanel.tsx#L1-L50)
- [qmsData.ts:1-200](file://apps/web/src/shared/api/qmsData.ts#L1-L200)
- [wire.ts:58-81](file://apps/web/src/shared/api/wire.ts#L58-L81)
- [types.ts:118-149](file://apps/web/src/shared/types.ts#L118-L149)

## 核心概念与状态机设计

### 生命周期状态

围堵动作有四个业务状态，全部使用大写蛇形命名传输。

| 状态 | 含义 | 典型触发 |
|---|---|---|
| `PENDING` | 命令已经下发，但尚未收到上游回执 | 创建围堵动作 |
| `ACKNOWLEDGED` | 上游表示收到指令，但未证明已被隔离 | 回执中的实际状态为 `UNKNOWN` |
| `VERIFIED` | 上游证明了产品在物理上处于被隔离状态 | 状态为接受或已验证、实际状态为 `HELD`、且有证据 |
| `FAILED` | 上游拒绝、未实现隔离，或者人工判断实际未隔离 | `REJECTED`、`FAILED`、`NOT_HELD` 或手工回退判定未隔离 |

创建围堵时，`initial_state()` 返回 `PENDING`。发送 Outbox 命令本身不等同于物理冻结。

### 初始态与不可降级约束

当前状态已经是 `VERIFIED` 时：

- 如果新回执仍然处于“正在核实”条件，则作为幂等操作保持 `VERIFIED`。
- 任何其他回执都会返回 `CONTAINMENT_ALREADY_VERIFIED`。

这条规则保证一旦上游提供了被隔离证据，后续不同实际状态的命令不得把冻结降级。

### 应用回执的状态转移

```mermaid
flowchart TD
    start(["apply_source_ack 入口"]) --> checkCommand["校验命令 ID"]
    checkCommand --> cmdOK{"命令 ID 匹配？"}
    cmdOK -->|否| cmdMismatch["返回 CONTAINMENT_COMMAND_MISMATCH"]
    cmdOK -->|是| checkSource["校验源系统"]
    checkSource --> sourceOK{"源系统匹配？"}
    sourceOK -->|否| sourceMismatch["返回 CONTAINEMENT_SOURCE_SYSTEM_MISMATCH"]
    sourceOK -->|是| isVerified{"当前是否为 VERIFIED？"}
    isVerified -->|是| verifyIdem{"回执仍可证明已隔离？"}
    verifyIdem -->|是| keepVerified["保持 VERIFIED"]
    verifyIdem -->|否| alreadyVerified["返回 CONTAINMENT_ALREADY_VERIFIED"]
    isVerified -->|否| rejectFailed{"状态为 REJECTED 或 FAILED？"}
    rejectFailed -->|是| failed["转移到 FAILED"]
    rejectFailed -->|否| verifiedCheck{"状态为 VERIFIED？"}
    verifiedCheck -->|是| heldEvidenceHeld["要求 actual_state=HELD 且存在 evidence"]
    verifiedCheck -->|否| byActual["按实际状态转换"]
    heldEvidenceHeld --> verifiedOk["转移到 VERIFIED"]
    byActual --> notHeld["NOT_HELD → FAILED"]
    byActual --> unknown["UNKNOWN → ACKNOWLEDGED"]
    byActual --> heldEvidence["HELD + 证据 → VERIFIED"]
    byActual --> heldNoEvidence["HELD 无证据 → CONTAINMENT_VERIFIED_REQUIRES_EVIDENCE"]
```

**图示来源**  
- [containment.rs:120-237](file://crates/qms-kernel/src/containment.rs#L120-L237)

### 升级超时

| 截止时间前 | 当前状态 | 升级级别 |
|---|---|---|
| 未到过期时间 | 任一非终态 | `NONE` |
| 已过过期时间 | `PENDING` | `DIRECTOR` |
| 已过过期时间 | `ACKNOWLEDGED` | `OWNER` |
| 已过过期时间 | `VERIFIED` 或 `FAILED` | `NONE` |

因此，升级到更高级别并不改变业务状态，而是作为告警和调度信号暴露给上层展示与通知。

**小节来源**  
- [containment.rs:10-117](file://crates/qms-kernel/src/containment.rs#L10-L117)
- [containment.rs:120-300](file://crates/qms-kernel/src/containment.rs#L120-L300)

## 来源回执校验流程

来源回执必须携带五项要素：命令 ID、目标源系统、报告状态、实际物理状态以及证据列表。API 路由在事务内先锁定当前围堵行，再调用内核的 `apply_source_ack`。

### 三要素校验顺序

1. **命令 ID 匹配**：回执必须属于刚刚下发的命令，否则返回 `CONTAINMENT_COMMAND_MISMATCH`。
2. **源系统匹配**：回执必须由命令指定的目标源系统回传，否则返回 `CONTAINMENT_SOURCE_SYSTEM_MISMATCH`。
3. **幂等与不可降级**：当前已经是 `VERIFIED` 时，只有“可继续证明已隔离”的回执才重复生效。

随后，内核按报告状态决定分支：

- `REJECTED` 或 `FAILED` 直接转到 `FAILED`。
- `VERIFIED` 要求 `actual_state = HELD` 且证据非空。
- 普通回执依据 `actual_state` 转换为 `FAILED`、`ACKNOWLEDGED` 或 `VERIFIED`。
- `HELD` 分支在没有证据时也会失败，避免仅声明“已隔离”而无法佐证。

```mermaid
sequenceDiagram
    participant Frontend as "前端"
    participant Api as "routes/quality.rs"
    participant Db as "数据库"
    participant Kernel as "containment.rs"
    participant Source as "源系统"

    Source->>Api: POST /api/v1/containment-actions/{id}/source-ack
    Api->>Db: FOR UPDATE 获取围堵动作
    Api->>Kernel: apply_source_ack(current, command, ack)
    Kernel-->>Api: 新状态或 ContainmentError
    Api->>Db: 插入 containment_acks
    Api->>Db: 更新 status、verification_kind、verified_at
    Api->>Db: 追加审计记录
    Api-->>Frontend: 新状态及完整 JSON
```

**图示来源**  
- [quality.rs:565-747](file://crates/qms-api/src/routes/quality.rs#L565-L747)
- [containment.rs:181-237](file://crates/qms-kernel/src/containment.rs#L181-L237)

**小节来源**  
- [containment.rs:82-237](file://crates/qms-kernel/src/containment.rs#L82-L237)
- [quality.rs:565-747](file://crates/qms-api/src/routes/quality.rs#L565-L747)
- [containment-receipts.spec.ts:1-164](file://apps/web/e2e/containment-receipts.spec.ts#L1-L164)

## `ReportedStatus` 与 `ActualState` 的组合语义

`ReportedStatus` 表示上游对命令的处理结果，`ActualState` 表示上游所看到的物理世界真实情况。

| ReportedStatus | ActualState | 组合语义 |
|---|---|---|
| `ACCEPTED` | `HELD` + 证据 | 正在核实，状态应推进到 `VERIFIED` |
| `ACCEPTED` | `HELD` 无证据 | 无法确认是否真隔离，报错并要求补充证据 |
| `ACCEPTED` | `NOT_HELD` | 下游仍未隔离，转入失败路径 |
| `ACCEPTED` | `UNKNOWN` | 命令被理解，但现场情况未知，转为 `ACKNOWLEDGED` |
| `VERIFIED` | `HELD` + 证据 | 正式转入 `VERIFIED` |
| `VERIFIED` | `NOT_HELD` | 不符合“已核实必须被隔离”的前提，报 `CONTAINMENT_VERIFIED_REQUIRES_HELD_STATE` |
| `VERIFIED` | 其他无证据场景 | 报 `CONTAINMENT_VERIFIED_REQUIRES_EVIDENCE` |
| `REJECTED` | 任意 | 立即 `FAILED`，阻断结案 |
| `FAILED` | 任意 | 立即 `FAILED`，阻断结案 |

### `is_verifying` 判定

`is_verifying` 是幂等与降级保护的共享判定条件，它同时满足：

1. 回执状态为 `ACCEPTED` 或 `VERIFIED`；
2. `actual_state` 为 `HELD`；
3. 证据列表非空。

只有该判定为真时，重复提交才允许保持 `VERIFIED`；否则视为可能的降级尝试。

**小节来源**  
- [containment.rs:53-80](file://crates/qms-kernel/src/containment.rs#L53-L80)
- [containment.rs:167-237](file://crates/qms-kernel/src/containment.rs#L167-L237)

## 错误码对照表

| `ContainmentError` 变体 | `code()` | `message()` 语义 |
|---|---|---|
| `CommandMismatch { expected, received }` | `CONTAINMENT_COMMAND_MISMATCH` | 回执的命令 ID 与本次动作发出的命令不一致 |
| `SourceSystemMismatch { expected, received }` | `CONTAINMENT_SOURCE_SYSTEM_MISMATCH` | 回执来自其他源系统 |
| `VerifiedRequiresHeldState` | `CONTAINMENT_VERIFIED_REQUIRES_HELD_STATE` | 声称已验证但实际未被隔离 |
| `VerifiedRequiresEvidence` | `CONTAINMENT_VERIFIED_REQUIRES_EVIDENCE` | 缺少至少一条证据引用 |
| `AlreadyVerified` | `CONTAINMENT_ALREADY_VERIFIED` | 已核实冻结不可降级 |
| `FallbackRequiresReason` | `CONTAINMENT_FALLBACK_REQUIRES_REASON` | 手工回退缺少原因 |
| `UnknownStateTransition` | `CONTAINMENT_UNKNOWN_STATE_TRANSITION` | 回执描述的转移不属于已知路径 |

API 侧通过 `containment_error` 把这些内核错误统一转成带错误码的 `ApiError`，方便日志、测试与前端识别。

**小节来源**  
- [containment.rs:119-165](file://crates/qms-kernel/src/containment.rs#L119-L165)
- [quality.rs:196-209](file://crates/qms-api/src/routes/quality.rs#L196-L209)

## 前端表单字段与本地校验规则

`ContainmentDraft` 定义了提交入参，提交按钮触发的 `submit()` 按以下顺序检查。

| 字段 | 类型 | 本地校验规则 | 失效提示 key |
|---|---|---|---|
| `actionType` | 枚举 | 由下拉选项限定 | 无单独提示 |
| `holdReason` | 字符串 | 去除空白后非空 | `containment.validation.holdReason` |
| `targetSourceSystem` | 字符串 | 去除空白后非空 | `containment.validation.targetSystem` |
| `targetRef` | 字符串 | 去除空白后非空 | `containment.validation.targetRef` |
| `targetVersion` | 字符串 | 去除空白后非空 | `containment.validation.targetVersion` |
| `authorizationKind` | 枚举 | 由下拉选项限定 | 无单独提示 |
| `authorizationReference` | 字符串 | 去除空白后非空 | `containment.validation.authorizationReference` |
| `quantity` | 数字 | 必须为有限数且大于零 | `containment.validation.quantity` |
| `unit` | 字符串 | 去除空白后非空 | `containment.validation.unit` |
| `deadlineAt` | 字符串 | 去除空白后非空 | `containment.validation.deadline` |

前端提交的是截断后的字符串值，并由服务层承担持久化格式与合法性责任。文档对象模型中的截止日期通常以 ISO datetime 形式处理，但本组件未进行字符串日期解析；因此空串会在本地直接拦截，而非法 ISO 字符串会交由服务层或外层 Wire Schema 校验。

**小节来源**  
- [ContainmentForm.tsx:1-200](file://apps/web/src/features/containment/ContainmentForm.tsx#L1-L200)
- [types.ts:137-149](file://apps/web/src/shared/types.ts#L137-L149)

## 控制面板渲染逻辑

`ContainmentPanel` 接收单个 `ContainmentAction`，并按以下顺序渲染：

1. 使用 `instruction` 显示动作标题。
2. 显示 `status`，翻译 key 为 `containment.status.{status}`。
3. 显示 `commandId`。
4. 显示 `sourceSystem`。
5. 当 `actualState` 为空时，显示“未收到回执”。
6. 若 `verificationKind` 为 `MANUAL_FALLBACK`，使用 fallback 专用文本；否则使用普通实际状态文本。
7. 当 `verifiedAt` 不为空时，格式化后显示核实时间。
8. 当 `escalation` 为 `OWNER` 或 `DIRECTOR` 时，显示升级角色。
9. 若证据列表非空，逐项输出 `ref_type · ref_id · v{version}`。

```mermaid
flowchart LR
    action["ContainmentAction"] --> instruction["instruction"]
    action --> status["status"]
    action --> commandId["commandId"]
    action --> sourceSystem["sourceSystem"]
    action --> actualState["actualState"]
    action --> verificationKind["verificationKind"]
    action --> verifiedAt["verifiedAt"]
    action --> escalation["escalation"]
    action --> evidence["evidence"]
```

**图示来源**  
- [ContainmentPanel.tsx:1-50](file://apps/web/src/features/containment/ContainmentPanel.tsx#L1-L50)

Wire 映射会把后端结构转为前端视图：

| 后端字段 | 前端字段 | 说明 |
|---|---|---|
| `command_id` | `commandId` | 原始 Outbox 命令 ID |
| `target_source_system` | `sourceSystem` | 目标源系统 |
| `actual_state` | `actualState` | 可能为 null |
| `verification_kind` | `verificationKind` | 例如 MANUAL_FALLBACK |
| `escalation` | `escalation` | NONE、OWNER、DIRECTOR 等 |
| `verified_at` | `verifiedAt` | 可能为 null |
| `evidence[]` | `evidence[]` | 每个元素格式化为三段式描述 |

**小节来源**  
- [ContainmentPanel.tsx:1-50](file://apps/web/src/features/containment/ContainmentPanel.tsx#L1-L50)
- [qmsData.ts:88-106](file://apps/web/src/shared/api/qmsData.ts#L88-L106)
- [wire.ts:58-81](file://apps/web/src/shared/api/wire.ts#L58-L81)
- [types.ts:123-135](file://apps/web/src/shared/types.ts#L123-L135)

## REST API 路由衔接点

### 创建围堵动作

POST `/api/v1/containment-actions`

请求体字段与服务层预期对应如下：

| 请求字段 | 用途 |
|---|---|
| `event_id` | 关联质量事件 |
| `action_type` | 如 `LOT_HOLD`、`LINE_STOP`、`SHIPMENT_BLOCK`、`RETEST` |
| `hold_reason` | 冻结原因 |
| `target_source_system` | 目标源系统 |
| `target_ref` | 目标批号或物料标识 |
| `target_version` | 目标记录版本 |
| `authorization_basis.kind` | `G3_SIGNATURE`、`POLICY`、`DELEGATION`、`HUMAN_DECISION` |
| `authorization_basis.reference` | 授权参考号 |
| `quantity` | 参与围堵的数量 |
| `unit` | 单位 |
| `deadline_at` | 升级截止时间 |
| `dry_run` | 干跑模式开关 |

响应中包含 `command_id` 与 `outbox_message_id`。此时动作状态为 `PENDING`，仅写入计划阶段；实体冻结仍需上游执行。

**小节来源**  
- [quality.rs:307-494](file://crates/qms-api/src/routes/quality.rs#L307-L494)
- [ContainmentForm.tsx:1-200](file://apps/web/src/features/containment/ContainmentForm.tsx#L1-L200)

### 上报来源回执

POST `/api/v1/containment-actions/{id}/source-ack`

| 字段 | 约束 |
|---|---|
| `command_id` | 必须等于 `create_containment` 返回的 `command_id` |
| `source_system` | 必须等于 `target_source_system` |
| `status` | `ACCEPTED`、`REJECTED`、`FAILED`、`VERIFIED` |
| `actual_state` | `HELD`、`NOT_HELD`、`UNKNOWN` |
| `evidence` | `is_verifying` 需要非空 |
| `idempotencyKey` | 允许安全重试相同回执 |

成功时返回动作的新状态。重复回执使用同一个幂等键时，可以返回成功并可附加重放标记；同一命令再传入能产生降级的回执时会返回 `409` 与 `CONTAINMENT_ALREADY_VERIFIED`。

```mermaid
sequenceDiagram
    participant Test as "e2e 测试"
    participant Client as "客户端"
    participant Route as "source-ack 路由"
    participant Core as "apply_source_ack"
    participant DB as "containment_acks"

    Test->>Client: 构建命令回执
    Client->>Route: POST /api/v1/containment-actions/{id}/source-ack
    Route->>Core: 命令 ID、源系统、状态、实际状态、证据
    Core-->>Route: PENDING→ACKNOWLEDGED 或 VERIFIED 或 FAILED
    Route->>DB: INSERT containment_acks
    Route-->>Client: 200 与新状态
    Note over Route,DB: 幂等键保护重复回执
```

**图示来源**  
- [containment-receipts.spec.ts:64-164](file://apps/web/e2e/containment-receipts.spec.ts#L64-L164)
- [quality.rs:565-747](file://crates/qms-api/src/routes/quality.rs#L565-L747)
- [containment.rs:181-237](file://crates/qms-kernel/src/containment.rs#L181-L237)

### 手动回退

POST `/api/v1/containment-actions/{id}/manual-fallback`

该接口用于无法联系上游系统时的人工判断：

1. 当前状态不能是 `VERIFIED`。
2. `reason` 不能为空。
3. `evidence` 必须非空。
4. `actual_state = HELD` 得到 `VERIFIED`。
5. `actual_state = NOT_HELD` 得到 `FAILED`。
6. `actual_state = UNKNOWN` 得到 `ACKNOWLEDGED`。

它与正常回执的关键区别是不伪造上游行为，只记录现场人员基于证据作出的判断。

**小节来源**  
- [containment.rs:239-275](file://crates/qms-kernel/src/containment.rs#L239-L275)
- [quality.rs:747-872](file://crates/qms-api/src/routes/quality.rs#L747-L872)

### 关闭质量事件时的围栏检查

事件状态机在从 `CONTAINMENT_IN_PROGRESS` 转入 `INVESTIGATION` 时，要求没有仍待处理的围堵动作。此外，`FAIL` 类围堵会成为结案阻塞器，即 `CONTAINMENT_FAILED`。

```mermaid
stateDiagram-v2
    [*] --> PENDING
    PENDING --> ACKNOWLEDGED : "实际状态为 UNKNOWN"
    PENDING --> VERIFIED : "HELD + 证据"
    PENDING --> FAILED : "REJECTED / FAILED"
    ACKNOWLEDGED --> VERIFIED : "HELD + 证据"
    ACKNOWLEDGED --> FAILED : "NOT_HELD"
    VERIFIED --> VERIFIED : "相同 verifying 回执幂等"
    VERIFIED --> FAILED : "REJECTED / NOT_HELD 不允许降级"
    FAILED --> FAILED : "闭环阻塞"
```

**图示来源**  
- [containment.rs:10-12](file://crates/qms-kernel/src/containment.rs#L10-L12)
- [containment.rs:200-237](file://crates/qms-kernel/src/containment.rs#L200-L237)
- [events.rs:442-458](file://crates/qms-api/src/routes/events.rs#L442-L458)

## 依赖关系分析

```mermaid
graph LR
    type["types.ts"]
    wire["wire.ts"]
    qmsData["qmsData.ts"]
    form["ContainmentForm.tsx"]
    panel["ContainmentPanel.tsx"]
    route["routes/quality.rs"]
    eventsRoute["routes/events.rs"]
    kernel["containment.rs"]
    fsm["fsm.rs"]

    type --> wire
    type --> form
    type --> panel
    wire --> qmsData
    qmsData --> form
    qmsData --> panel
    form --> route
    panel --> route
    route --> kernel
    eventsRoute --> kernel
    route --> eventsRoute
    eventsRoute --> fsm
```

**图示来源**  
- [types.ts:118-149](file://apps/web/src/shared/types.ts#L118-L149)
- [wire.ts:58-81](file://apps/web/src/shared/api/wire.ts#L58-L81)
- [qmsData.ts:1-200](file://apps/web/src/shared/api/qmsData.ts#L1-L200)
- [ContainmentForm.tsx:1-200](file://apps/web/src/features/containment/ContainmentForm.tsx#L1-L200)
- [ContainmentPanel.tsx:1-50](file://apps/web/src/features/containment/ContainmentPanel.tsx#L1-L50)
- [quality.rs:305-872](file://crates/qms-api/src/routes/quality.rs#L305-L872)
- [events.rs:308-458](file://crates/qms-api/src/routes/events.rs#L308-L458)

API 层是 UI 与内核的唯一桥梁。UI 不应自行推导 `is_verifying` 或升级级别，因为这些规则可能演进，应当以服务端渲染结果为准。

## 性能与幂等性考虑

- 回执采用 `FOR UPDATE` 单行锁，避免并发重复回执导致状态漂移。
- 幂等键使网络重试不会重复推进状态；已验证态还会额外接受相同的 verifying 回执。
- 超时升级仅基于 `deadline_at` 与当前时间计算，复杂度为常数级。
- 清单查询按租户过滤，API 响应只做必要的映射，前端再次聚合 `evidence` 显示字符串。
- 命令创建先写动作、再分配命令 ID、然后写入 Outbox 消息，并把最终消息 ID 回填。失败不会让“下发”与“命令分配”形成半一致状态。

## 常见问题排查

### 回执返回 `CONTAINMENT_COMMAND_MISMATCH`

可能原因：

1. 使用了旧命令 ID。
2. 针对另一个围堵动作重放了回执。
3. 自动化脚本没有保存首次 `create_containment` 返回的 `command_id`。

排查建议：

- 从 `GET /api/v1/containment-actions` 中读取最新动作的 `command_id`。
- 不要在重试时使用缓存的旧命令。
- 确保回执只发给对应的 `target_source_system`。

### 回执返回 `CONTAINMENT_SOURCE_SYSTEM_MISMATCH`

说明回执中的 `source_system` 与创建请求的 `target_source_system` 不一致。检查消息代理转发、多租户网关或源系统元数据是否被覆盖。

### 回执返回 `CONTAINMENT_VERIFIED_REQUIRES_HELD_STATE`

上游虽然报告 `VERIFIED`，但没有同步声明实际物理状态为 `HELD`。应改为由源头设备返回 `HELD` 的实际检测结果，而不是仅在软件层声明已验证。

### 回执返回 `CONTAINMENT_VERIFIED_REQUIRES_EVIDENCE`

常见于批量自动化只提交了状态而未关联记录版本。需要补上 `ref_type`、`ref_id` 和 `version`。E2E 用例中证据以记录版本引用方式构造，可作为比对基准。

### 回执返回 `CONTAINMENT_ALREADY_VERIFIED`

这是受保护响应，不是故障。如果第二次请求希望继续确认同一事实，请使用相同幂等键；如果要表达“现场未隔离”，应由人工评估并通过 `MANUAL_FALLBACK` 明确记录现场结论，而不是用普通回执反向降级。

### 已发布命令却未冻结

内核明确规定“发送 Outbox 命令不等于冻结”。必须等待 `source-ack` 或 `manual-fallback` 完成验收，并将动作转为 `VERIFIED` 后才能认为物理冻结成立。

### 无法结案

事件从 `CONTAINMENT_IN_PROGRESS` 向调查阶段流转时，必须有零个待处理围堵。失败围堵还会加入结案阻塞器，需要人工完成根本原因分析和纠正措施才能关闭。

**小节来源**  
- [containment-receipts.spec.ts:64-164](file://apps/web/e2e/containment-receipts.spec.ts#L64-L164)
- [containment.rs:119-275](file://crates/qms-kernel/src/containment.rs#L119-L275)
- [quality.rs:565-872](file://crates/qms-api/src/routes/quality.rs#L565-L872)
- [events.rs:442-458](file://crates/qms-api/src/routes/events.rs#L442-L458)

## 总结

围堵机制把“命令下发”与“物理冻结”清晰分离，避免把 Outbox 投递误认为最终效果。其核心规则可归纳为：

1. 状态从 `PENDING` 起步，经 `ACKNOWLEDGED`，最终以“接受的报告 + 被隔离 + 至少一条证据”进入 `VERIFIED`。
2. 回执必须绑定正确命令与正确源系统；已核实冻结不允许被后续回执降级。
3. `is_verifying` 是幂等接受与状态推进的共同前提。
4. 所有错误都有稳定的 `code()`，便于端到端测试区分失败路径。
5. 前端表单只做基础非空与正数校验，复杂规则留在后端和服务层。
6. 可视化面板集中展示命令、源系统、实际状态、核实时间、升级级别和证据链。
7. 升级由截止时间计算，手动回退提供无法联系上游时受控的人工替代路径。