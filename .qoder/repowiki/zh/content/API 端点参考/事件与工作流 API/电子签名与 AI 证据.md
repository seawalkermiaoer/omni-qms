# 电子签名与 AI 证据

<cite>
**本文档引用的文件**
- [events.rs](file://crates/qms-api/src/routes/events.rs)
- [signature.rs](file://crates/qms-kernel/src/signature.rs)
- [ai_evidence.rs](file://crates/qms-kernel/src/ai_evidence.rs)
- [auth.rs](file://crates/qms-api/src/auth.rs)
- [closure.rs](file://crates/qms-kernel/src/closure.rs)
- [error.rs](file://crates/qms-api/src/error.rs)
- [20261206000024_ai_generation_evidence.sql](file://migrations/20261206000024_ai_generation_evidence.sql)
- [gates_and_signatures.rs](file://crates/qms-api/tests/gates_and_signatures.rs)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细端点分析](#详细端点分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能注意事项](#性能注意事项)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录](#附录)

## 简介

本文档描述两个质量事件（Quality Event）API 端点：**POST `/api/v1/events/{id}/esign`** 与 **GET `/api/v1/events/{id}/ai-generation`**。二者分别面向两个不同的安全级别与安全模型：

- **电子签名端点（G3，仅人类可调用）**：由经过 G3 门禁鉴权的人类操作者调用，要求提供账户密码；用于对质量事件进行人类签名、可选地同步推进状态，并原子写入签名表、证据快照、审计记录与 Outbox 消息。
- **AI 生成证据查询端点（纯读取）**：用于审计回放，返回已持久化的模型版本、提示词版本、输入与 RAG 切片，不调用任何外部模型。

两个端点共享同一套租户隔离的数据库访问路径与错误信封格式。

[无需来源，本节为总体介绍]

## 项目结构

这两个端点的实现位于 `crates/qms-api/src/routes/events.rs` 中，其核心业务语义封装在 `crates/qms-kernel` 下的签名与 AI 证据模块中，数据库结构由迁移文件定义。

```mermaid
graph TB
    subgraph "API 层"
        ROUTERS["routes/events.rs<br/>事件路由与 HTTP 处理"]
        ERROR["error.rs<br/>统一错误信封"]
        AUTH["auth.rs<br/>Actor / 密码校验"]
    end

    subgraph "内核领域层"
        SIGN["signature.rs<br/>SigningMeaning / Signature"]
        AIEV["ai_evidence.rs<br/>AiGeneration / RagSlice / 校验"]
        CLOS["closure.rs<br/>ClosureBlocker / 关闭判定"]
    end

    subgraph "数据层"
        MIG["20261206000024_ai_generation_evidence.sql<br/>ai_generations 表"]
    end

    subgraph "测试用例"
        TESTS["gates_and_signatures.rs<br/>G3 拒绝 / 签名事务 / 幂等"]
    end

    ROUTERS --> AUTH
    ROUTERS --> SIGN
    ROUTERS --> AIEV
    ROUTERS --> CLOS
    ROUTERS --> ERROR
    ROUTERS -.-> MIG
    TESTS --> ROUTERS
```

**图源**
- [events.rs:1498-1794](file://crates/qms-api/src/routes/events.rs#L1498-L1794)
- [signature.rs:1-68](file://crates/qms-kernel/src/signature.rs#L1-L68)
- [ai_evidence.rs:1-79](file://crates/qms-kernel/src/ai_evidence.rs#L1-L79)
- [20261206000024_ai_generation_evidence.sql:1-25](file://migrations/20261206000024_ai_generation_evidence.sql#L1-L25)

**本节来源**
- [events.rs:1-50](file://crates/qms-api/src/routes/events.rs#L1-L50)
- [ai_evidence.rs:1-79](file://crates/qms-kernel/src/ai_evidence.rs#L1-L79)

## 核心组件

### SigningMeaning 枚举（签名含义）

`SigningMeaning` 定义人类签名的语义，必须来自该枚举，不允许任意字符串：

| 枚举值 | JSON 值 | 含义 |
| --- | --- | --- |
| `Review` | `REVIEW` | 审阅 |
| `Approval` | `APPROVAL` | 审批 |
| `Close` | `CLOSE` | 关闭 |
| `Release` | `RELEASE` | 放行 |
| `Effectiveness` | `EFFECTIVENESS` | 有效性确认 |

任何不在上述列表中的 `signing_meaning` 会返回验证错误。

**本节来源**
- [signature.rs:1-68](file://crates/qms-kernel/src/signature.rs#L1-L68)

### Signature 结构体（人类签名）

`Signature` 是只可由人类产生的签名对象，其 `signer_kind` 被硬编码为 `"HUMAN"`，从而杜绝任何调用方构造非人类签名者。

**本节来源**
- [signature.rs:40-68](file://crates/qms-kernel/src/signature.rs#L40-L68)

### AiGeneration 与 RagSlice（AI 生成证据）

`AiGeneration` 保存审计所需的“生产资料”：**model**、**prompt_version**、**input** 以及 **rag_slices**（每个切片含 source 与 text）。这些字段用于审计回放，而非实际调用模型。

`validate_ai_generation` 强制校验 model、prompt_version、input 非空，且每个 RAG 切片的 source 与 text 均不可为空。

**本节来源**
- [ai_evidence.rs:1-79](file://crates/qms-kernel/src/ai_evidence.rs#L1-L79)

### ClosureBlocker（关闭阻断项）

当签名请求附带 `to_state = CLOSED` 时，系统使用 `ClosureAssessment` 计算关闭评估；若存在任何 `ClosureBlocker`，将返回冲突错误及其详情。常见阻断原因包括缺失/异常/未审/过期测试、陈旧证据、待处理/已确认未验证/失败的 containment、CAPA 缺失或无效、源系统不同步等。

**本节来源**
- [closure.rs:1-200](file://crates/qms-kernel/src/closure.rs#L1-L200)

## 架构总览

下图展示一次带状态的电子签名请求的完整调用链路：鉴权 → 密码校验 → 闭合并检查 → 状态机校验 → 落库 → 审计 → Outbox。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Router as "事件路由(esign_event)"
    participant Gate as "Gate 鉴权(Action::Sign)"
    participant Auth as "verify_actor_password"
    participant Kernel as "Kernel(closure / signing_meaning)"
    participant DB as "数据库(signatures/evidence_snapshots)"
    participant Audit as "append_audit"
    participant Outbox as "insert_outbox"

    Client->>Router: POST /api/v1/events/{id}/esign
    Router->>Gate: ctx.authorize(Action::Sign, QUALITY_EVENT, event_id)
    Gate-->>Router: Ok 或 FORBIDDEN(AGENT_G3_REJECTED/INSUFFICIENT_GATE)
    Router->>Auth: verify_actor_password(tenant, actor, password)
    Auth-->>Router: Ok 或 UNAUTHORIZED(SIGNATURE_PASSWORD_INVALID)
    Router->>Kernel: SigningMeaning::parse(signing_meaning)
    Kernel-->>Router: Ok 或 422
    Router->>Kernel: closure_assessment + linked_evidence
    Kernel-->>Router: ClosureAssessment
    Router->>DB: load_event + 读取 source_refs
    Router->>Client: dry_run=true 时提前返回计划信息
    Router->>Audit: append_audit(SIGNATURE_RECORDED)
    Router->>DB: INSERT signatures
    Router->>DB: INSERT evidence_snapshots(事件 + 所有 linked evidence)
    alt to_state=CLOSED
        Router->>DB: UPDATE quality_events status=closed
        Router->>Audit: append_audit(QUALITY_EVENT_TRANSITIONED)
    end
    Router->>Outbox: insert_outbox(qms.quality_event.signed)
    Outbox-->>Router: outbox_message_id
    Router-->>Client: 200 {event, signature, outbox_message_id}
```

**图源**
- [events.rs:1498-1794](file://crates/qms-api/src/routes/events.rs#L1498-L1794)
- [auth.rs:1-200](file://crates/qms-api/src/auth.rs#L1-L200)
- [signature.rs:1-68](file://crates/qms-kernel/src/signature.rs#L1-L68)

## 详细端点分析

### POST /api/v1/events/{id}/esign

#### 目的与安全等级

这是 G3（高安全级）接口，**仅人类操作者可调用**。Agent 与 System 身份会被网关拒绝并触发安全审计记录。

#### 鉴权流程

顺序如下：先 `ctx.authorize(Action::Sign, "QUALITY_EVENT", event_id)`，再 `verify_actor_password` 校验密码。若 Agent 被拒，会在失败的同时追加一条 `SECURITY_AGENT_G3_REJECTED` 审计记录。

#### 请求体 JSON Schema

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `password` | string | 是 | 调用者的账户密码，用于二次校验 |
| `signing_meaning` | string | 是 | 取自 `SigningMeaning` 枚举值：`REVIEW`、`APPROVAL`、`CLOSE`、`RELEASE`、`EFFECTIVENESS` |
| `to_state` | string | 否 | 可选目标状态。若传入 `CLOSED`，要求 `closure.is_clear()` 且 `signature_present`；否则返回 `CLOSURE_BLOCKED` 及 blockers 详情 |
| `dry_run` | boolean | 否 | 为 true 时只返回计划中的签名与 outbox_message_id，不写入任何数据 |

#### 成功响应（200）

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `event` | object | 事件本体，与 `GET /events/{id}` 形状一致，另含 `closure_assessment.is_clear`、`blockers`、`closed_at` |
| `signature.id` | uuid | 本次签名记录的 ID |
| `signature.object_type` | string | 固定为 `QUALITY_EVENT` |
| `signature.object_id` | uuid | 被签名的质量事件 ID |
| `signature.object_version` | integer | 签名生效时的版本号 |
| `signature.signer_actor_id` | uuid | 签名者 Actor ID |
| `signature.signer_kind` | string | 固定为 `HUMAN` |
| `signature.signing_meaning` | string | 如 `REVIEW`、`APPROVAL` |
| `signature.record_digest` | string | SM3 摘要，基于事件快照计算，签名后不可变 |
| `signature.audit_record_id` | uuid | 关联的审计记录 ID（仅在非 dry_run 响应中出现） |
| `signature.signed_at` | datetime | 签名时间戳 |
| `outbox_message_id` | uuid | 发出的 `qms.quality_event.signed` 消息 ID |
| `dry_run` | boolean | false |

#### dry_run 响应

`dry_run = true` 时返回相同结构的 `signature` 与 `outbox_message_id`，但所有字段均为**计划值**，不落库。

#### 状态码

| 状态码 | 错误码 | 触发条件 |
| --- | --- | --- |
| 200 | — | 成功或 dry_run 成功 |
| 401 | `UNAUTHENTICATED` | 令牌无效或缺失 |
| 401 | `SIGNATURE_PASSWORD_INVALID` | `verify_actor_password` 失败（密码错误） |
| 403 | `AGENT_G3_REJECTED` | Agent 尝试调用 G3 接口，同时写入安全审计 |
| 403 | `INSUFFICIENT_GATE` | 人类操作者权限低于 G3 |
| 404 | `QUALITY_EVENT_NOT_FOUND` | 事件不存在 |
| 404 | — | 密码解析失败等内部参数错误 |
| 422 | — | `signing_meaning` 不是已知值 |
| 422 | — | `to_state` 不是已知状态 |
| 422 | `PRECONDITION_REQUIRED` | 前置校验失败（例如 trait/tax 配对校验） |
| 409 | `CLOSURE_BLOCKED` | `to_state = CLOSED` 但关闭被阻断，响应含 `blockers` 详情 |
| 409 | `TRANSITION_GUARD_FAILED` | 过渡守卫失败 |
| 409 | `ILLEGAL_TRANSITION` | 非法状态迁移 |

#### curl 示例

成功执行：

```bash
curl -X POST "/api/v1/events/${EVENT_ID}/esign" \
  -H "Authorization: Bearer ${TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{
    "password": "${QA_PASSWORD}",
    "signing_meaning": "REVIEW",
    "dry_run": false
  }'
```

Dry run：

```bash
curl -X POST "/api/v1/events/${EVENT_ID}/esign" \
  -H "Authorization: Bearer ${TOKEN}" \
  -H "Content-Type: application/json" \
  -d '{
    "password": "${QA_PASSWORD}",
    "signing_meaning": "CLOSE",
    "to_state": "CLOSED",
    "dry_run": true
  }'
```

#### 审计与出包链路

成功分支会依次执行：`append_audit` 记录 `SIGNATURE_RECORDED` → 插入 `signatures` 行 → 插入证据快照（事件本身 + 所有 linked evidence）→ 若包含 `to_state` 则更新状态并记录 `QUALITY_EVENT_TRANSITIONED` → `insert_outbox` 发出 `qms.quality_event.signed`。全部操作在一个事务内提交。

#### 证据快照如何被审计链引用

签名快照的 `record_digest` 源自事件的 `event_snapshot` 经 `digest_value`（优先 SM3）计算的摘要；随后把该摘要与整个快照一起写入 `evidence_snapshots`，并把 `signature_id` 作为外键引用。因此审计链可以通过 `audit_records.audit_record_id → signatures.audit_record_id → evidence_snapshots.signature_id` 串联起审计记录、签名与对应时间点的证据快照。

```mermaid
flowchart TD
    Start(["esign 入口"]) --> ParseId["解析 event_id"]
    ParseId --> Authorize["ctx.authorize(Action::Sign)"]
    Authorize -->|失败(非人类)| RejectG3["403 AGENT_G3_REJECTED<br/>+ 安全审计"]
    Authorize -->|通过| VerifyPwd["verify_actor_password"]
    VerifyPwd -->|失败| RejectPwd["401 SIGNATURE_PASSWORD_INVALID"]
    VerifyPwd --> ParseMeaning["SigningMeaning::parse(signing_meaning)"]
    ParseMeaning -->|未知| RejectMeaning["422 未知含义"]
    ParseMeaning --> LoadEvent["load_event + source_refs"]
    LoadEvent --> Closure["closure_assessment + linked_evidence"]
    Closure --> ToState{"是否传 to_state?"}
    ToState -->|是| CheckClosed{"to_state == CLOSED?"}
    CheckClosed -->|是 & 不满足| Block["409 CLOSURE_BLOCKED<br/>含 blockers"]
    CheckClosed -->|合法| Fsm["check_transition(...)"]
    Fsm -->|失败| FsmErr["409 TRANSITION_GUARD_FAILED / ILLEGAL_TRANSITION"]
    CheckClosed -->|否 & 其他| Snapshot["event_snapshot + record_digest"]
    Snapshot --> DryRun{"dry_run?"}
    DryRun -->|是| Plan["返回 plan 签名 + outbox_message_id"]
    DryRun -->|否| AppendAudit["append_audit(SIGNATURE_RECORDED)"]
    AppendAudit --> InsertSig["INSERT signatures"]
    InsertSig --> Snapshots["INSERT evidence_snapshots(事件 + linked evidence)"]
    Snapshots --> MaybeTransition{"有 to_state?"}
    MaybeTransition -->|是| UpdateState["UPDATE status + audit(QUALITY_EVENT_TRANSITIONED)"]
    MaybeTransition -->|否| Outbox
    UpdateState --> Outbox["insert_outbox(qms.quality_event.signed)"]
    Outbox --> Commit["事务提交并返回 event + signature + outbox_message_id"]
```

**图源**
- [events.rs:1498-1794](file://crates/qms-api/src/routes/events.rs#L1498-L1794)
- [signature.rs:1-68](file://crates/qms-kernel/src/signature.rs#L1-L68)
- [closure.rs:1-200](file://crates/qms-kernel/src/closure.rs#L1-L200)

**本节来源**
- [events.rs:1498-1794](file://crates/qms-api/src/routes/events.rs#L1498-L1794)
- [signature.rs:1-68](file://crates/qms-kernel/src/signature.rs#L1-L68)
- [gates_and_signatures.rs:200-520](file://crates/qms-api/tests/gates_and_signatures.rs#L200-L520)

---

### GET /api/v1/events/{id}/ai-generation

#### 目的与特性

这是一个**纯读取**接口，用于审计回放。它从 `ai_generations` 表读取某质量事件对应的 AI 生成证据，**不调用任何外部模型**，也不对生成的草稿内容进行推理或重写。

#### 请求体

无请求体（仅 URL 路径参数）。

#### 路径参数

| 参数 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `id` | uuid | 是 | 质量事件 ID |

#### 成功响应（200）

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | uuid | `ai_generations` 记录 ID |
| `event_id` | uuid | 所属的质量事件 ID |
| `actor_id` | uuid | 产生该生成的 Actor ID |
| `actor_kind` | string | `HUMAN`、`AGENT` 或 `SYSTEM` |
| `model` | string | 使用的模型标识 |
| `prompt_version` | string | 使用的提示词版本 |
| `input` | string | 提供给模型的输入文本 |
| `rag_slices` | array\<object\> | 检索到的片段数组，每项含 `source` 与 `text` |
| `created_at` | datetime | 创建时间 |

#### 错误响应

| 状态码 | 错误码 | 触发条件 |
| --- | --- | --- |
| 200 | — | 成功 |
| 404 | `AI_GENERATION_NOT_FOUND` | 该事件没有已记录的代理生成 |
| 422 | — | `id` 不是有效 UUID |

#### curl 示例

```bash
curl -X GET "/api/v1/events/${EVENT_ID}/ai-generation" \
  -H "Authorization: Bearer ${TOKEN}"
```

#### 数据存储结构

`ai_generations` 表具有 `(tenant_id, event_id)` 唯一约束，并通过行级安全策略限制为当前租户可见。`rag_slices` 默认为空 JSON 数组。`model`、`prompt_version`、`input` 均受 `CHECK (length(btrim(...)) > 0)` 约束。

```mermaid
erDiagram
  AI_GENERATIONS {
    uuid id PK
    uuid tenant_id FK
    uuid event_id FK
    uuid actor_id
    text actor_kind
    text model
    text prompt_version
    text input
    jsonb rag_slices
    timestamptz created_at
  }

  QUALITY_EVENTS {
    uuid id PK
  }

  AUDIT_RECORDS {
    uuid id PK
  }

  AI_GENERATIONS ||--o{ QUALITY_EVENTS : belongs_to
```

**图源**
- [20261206000024_ai_generation_evidence.sql:1-25](file://migrations/20261206000024_ai_generation_evidence.sql#L1-L25)

**本节来源**
- [events.rs:1009-1053](file://crates/qms-api/src/routes/events.rs#L1009-L1053)
- [20261206000024_ai_generation_evidence.sql:1-25](file://migrations/20261206000024_ai_generation_evidence.sql#L1-L25)

## 依赖关系分析

```mermaid
graph LR
    ESIGN["esign_event(events.rs)"] --> AUTH["verify_actor_password(auth.rs)"]
    ESIGN --> SIG["Signature / SigningMeaning(signature.rs)"]
    ESIGN --> CLO["closure_assessment / ClosureBlocker(closure.rs)"]
    ESIGN --> ERR["ApiError(error.rs)"]
    AIGEN["event_ai_generation(events.rs)"] --> MIG["ai_generations 表(20261206000024_*.sql)"]
    AIGEN --> ERR
    ESIGN --> AIGEN
```

**图源**
- [events.rs:1009-1053](file://crates/qms-api/src/routes/events.rs#L1009-L1053)
- [events.rs:1498-1794](file://crates/qms-api/src/routes/events.rs#L1498-L1794)

**本节来源**
- [events.rs:1-50](file://crates/qms-api/src/routes/events.rs#L1-L50)

## 性能注意事项

- **单事务原子性**：电子签名在单个数据库事务中完成签名记录、证据快照、可选状态更新、两次审计写入与 Outbox 入队，避免部分成功导致的数据不一致。
- **幂等设计**：通过 `dry_run` 允许预检，减少重复调用的副作用风险。
- **只读接口开销低**：`GET /events/{id}/ai-generation` 只走一次 SELECT，无模型调用，适合高频审计回放。
- **证据快照增量**：每次签名只写一个事件快照及与其链接的 evidence 版本快照，避免全量拷贝历史事件。

[本节为通用指导，无需具体文件引用]

## 故障排查指南

| 现象 | 可能原因 | 处理建议 |
| --- | --- | --- |
| 403 `AGENT_G3_REJECTED` | 调用方是 Agent 身份 | 改用人类令牌（G3 门禁），系统会自动记录安全审计 |
| 403 `INSUFFICIENT_GATE` | 人类操作者权限不足 | 提升调用者账户的 Gate 至 G3 |
| 401 `SIGNATURE_PASSWORD_INVALID` | 密码错误或不存在 | 重新登录获取令牌并使用正确的账户密码 |
| 409 `CLOSURE_BLOCKED` | `to_state = CLOSED` 但有关闭阻断 | 查看响应 `blockers` 数组，逐一解除（测试、containment、CAPA、源同步等） |
| 422 `signing_meaning 非法` | `signing_meaning` 不在枚举中 | 使用 `REVIEW`、`APPROVAL`、`CLOSE`、`RELEASE`、`EFFECTIVENESS` |
| 404 `AI_GENERATION_NOT_FOUND` | 事件尚未记录 AI 生成 | 先生成草稿后再查询 |

```mermaid
stateDiagram-v2
    [*] --> 待签名
    待签名 --> 鉴权中 : 收到 esign 请求
    鉴权中 --> 失败_G3 : Agent 调用
    鉴权中 --> 失败_权限 : 人类 Gate < G3
    鉴权中 --> 密码校验 : 人类 >= G3
    密码校验 --> 失败_密码 : 密码错误
    密码校验 --> 计划中 : 校验通过
    计划中 --> 失败_含义 : signing_meaning 非法
    计划中 --> 失败_闭合 : to_state=CLOSED 但被关闭阻断
    失败_G3 --> [*]
    失败_权限 --> [*]
    失败_密码 --> [*]
    失败_含义 --> [*]
    失败_闭合 --> [*]
    计划中 --> 已签名 : dry_run=false
    已签名 --> [*]
```

**图源**
- [events.rs:1498-1794](file://crates/qms-api/src/routes/events.rs#L1498-L1794)
- [error.rs:22-77](file://crates/qms-api/src/error.rs#L22-L77)

**本节来源**
- [error.rs:1-77](file://crates/qms-api/src/error.rs#L1-L77)
- [gates_and_signatures.rs:200-520](file://crates/qms-api/tests/gates_and_signatures.rs#L200-L520)

## 结论

- **POST `/api/v1/events/{id}/esign`** 是 G3 人类专属的安全端点，采用“鉴权 → 密码校验 → 闭合并校验 → 状态机校验 → 原子落库 → 审计 → Outbox”的流水线，支持 `dry_run` 预检，成功返回事件、签名信息与 Outbox 消息 ID。
- **GET `/api/v1/events/{id}/ai-generation`** 是纯读取接口，返回模型/提示词/输入/RAG 切片，服务于审计回放，不涉及任何模型调用。
- 签名后的证据快照通过 `record_digest` 与 `signature_id` 与审计链形成闭环，确保“谁在何时签了什么证据”可被完整追溯。

[本节为总结，无需具体文件引用]

## 附录

### 状态码速查表

| 状态码 | 适用端点 | 典型错误码 |
| --- | --- | --- |
| 200 | 两者 | 成功 / dry_run 成功 |
| 401 | esign | `UNAUTHENTICATED`、`SIGNATURE_PASSWORD_INVALID` |
| 403 | esign | `AGENT_G3_REJECTED`、`INSUFFICIENT_GATE` |
| 404 | 两者 | `QUALITY_EVENT_NOT_FOUND`、`AI_GENERATION_NOT_FOUND` |
| 422 | 两者 | 校验类错误（含义非法、ID 格式非法） |
| 409 | esign | `CLOSURE_BLOCKED`、`TRANSITION_GUARD_FAILED`、`ILLEGAL_TRANSITION` |

**本节来源**
- [error.rs:22-77](file://crates/qms-api/src/error.rs#L22-L77)
- [gates_and_signatures.rs:200-520](file://crates/qms-api/tests/gates_and_signatures.rs#L200-L520)