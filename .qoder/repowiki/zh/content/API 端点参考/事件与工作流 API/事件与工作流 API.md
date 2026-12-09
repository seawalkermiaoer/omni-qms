# 事件与工作流 API

<cite>
**本文档引用的文件**
- [events.rs](file://crates/qms-api/src/routes/events.rs)
- [fsm.rs](file://crates/qms-kernel/src/fsm.rs)
- [middleware.rs](file://crates/qms-api/src/middleware.rs)
- [ai_evidence.rs](file://crates/qms-kernel/src/ai_evidence.rs)
- [signature.rs](file://crates/qms-kernel/src/signature.rs)
- [closure.rs](file://crates/qms-kernel/src/closure.rs)
- [mod.rs](file://crates/qms-api/src/routes/mod.rs)
- [event_list.rs](file://crates/qms-api/tests/event_list.rs)
- [ai_evidence.rs](file://crates/qms-api/tests/ai_evidence.rs)
- [rules.rs](file://crates/qms-kernel/src/rules.rs)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [接口详解](#接口详解)
6. [依赖关系分析](#依赖关系分析)
7. [性能注意事项](#性能注意事项)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介

本文件系统性地说明质量事件与工作流的 REST API，涵盖事件的起草、从源系统事实创建、列表与分页、详情与修订、生命周期状态转移、电子签名以及 AI 证据生成记录读取。所有端点都位于路径前缀 `/api/v1` 下，并在请求进入路由处理函数之前经过两个中间件：

- **request-id 中间件**：为每个请求生成 UUID 作为 `x-request-id`，并把它注入错误响应体中；同时把非成功响应统一包装为 `{ code, message, details }` 信封。
- **auth 中间件**：校验 `Authorization: Bearer <token>`，解析令牌得到 `tenant_id`、`actor_id`、`actor_kind`、`gate_context`，并把它们写入请求扩展。任何尝试通过 `X-Tenant-Id`、`X-Actor-Id` 等请求头冒充身份都会被拒绝并审计。

此外，`request-id`、`tenant_id`、`actor_id`、`actor_kind`、`gate_context` 都通过 `ReqCtx` 传入每个 handler，handler 据此决定数据归属、审计对象与权限评估。

**本节不直接分析具体源码文件。**

## 项目结构

事件相关逻辑分布在两个 crate 中：

| 层级 | 职责 | 关键文件 |
| --- | --- | --- |
| HTTP 路由层 | 请求体解析、鉴权、参数校验、SQL 写入、JSON 渲染 | [events.rs](file://crates/qms-api/src/routes/events.rs)、[mod.rs](file://crates/qms-api/src/routes/mod.rs) |
| 内核层 | 状态机、门控、关闭评估、AI 证据结构、电子签名模型 | [fsm.rs](file://crates/qms-kernel/src/fsm.rs)、[closure.rs](file://crates/qms-kernel/src/closure.rs)、[ai_evidence.rs](file://crates/qms-kernel/src/ai_evidence.rs)、[signature.rs](file://crates/qms-kernel/src/signature.rs) |
| 中间件层 | request-id 与 auth 注入 | [middleware.rs](file://crates/qms-api/src/middleware.rs) |
| 测试层 | 端到端验证列表形状、租户隔离、AI 证据回放 | [event_list.rs](file://crates/qms-api/tests/event_list.rs)、[ai_evidence.rs](file://crates/qms-api/tests/ai_evidence.rs) |

```mermaid
graph TB
    subgraph "HTTP 客户端"
        CURL["curl / 业务方"]
    end

    subgraph "Axum 应用"
        RIDM["request-id 中间件<br/>生成 x-request-id"]
        AUTH["auth 中间件<br/>解析 Bearer token"]
        ROUTER["API 路由器"]
        EVENTS["routes/events.rs"]
    end

    subgraph "qms-kernel 内核"
        FSM["fsm.rs 状态机"]
        CLOSURE["closure.rs 关闭评估"]
        SIG["signature.rs 电子签名"]
        AIEV["ai_evidence.rs AI 证据校验"]
        RULES["rules.rs 确定性规则表"]
    end

    subgraph "PostgreSQL"
        QE["quality_events"]
        EV["evidence_snapshots"]
        AI["ai_generations"]
        ER["event_revisions"]
        SIGN["signatures"]
        SR["source_record_versions"]
    end

    CURL --> RIDM --> AUTH --> ROUTER --> EVENTS
    EVENTS --> FSM
    EVENTS --> CLOSURE
    EVENTS --> SIG
    EVENTS --> AIEV
    EVENTS --> RULES
    EVENTS --> QE
    EVENTS --> EV
    EVENTS --> AI
    EVENTS --> ER
    EVENTS --> SIGN
    EVENTS --> SR
```

**图示来源**
- [events.rs:1-40](file://crates/qms-api/src/routes/events.rs#L1-L40)
- [middleware.rs:1-60](file://crates/qms-api/src/middleware.rs#L1-L60)
- [fsm.rs:1-40](file://crates/qms-kernel/src/fsm.rs#L1-L40)

**章节来源**
- [events.rs:1-40](file://crates/qms-api/src/routes/events.rs#L1-L40)
- [middleware.rs:1-60](file://crates/qms-api/src/middleware.rs#L1-L60)

## 核心组件

### 事件状态机（FSM）

事件的生命周期由 `EventState` 枚举描述，共有 8 个状态，使用大写下划线命名序列化：

| 状态常量 | 字符串值 | 含义 |
| --- | --- | --- |
| `AiDrafted` | `AI_DRAFTED` | AI 智能体草稿待人工审核 |
| `Open` | `OPEN` | 已打开，等待处置 |
| `ContainmentInProgress` | `CONTAINMENT_IN_PROGRESS` | 围堵措施进行中 |
| `Investigation` | `INVESTIGATION` | 调查中 |
| `CapaInProgress` | `CAPA_IN_PROGRESS` | CAPA 进行中 |
| `EffectivenessReview` | `EFFECTIVENESS_REVIEW` | 有效性评审 |
| `Closed` | `CLOSED` | 已关闭 |
| `Cancelled` | `CANCELLED` | 已取消 |

允许的状态转移定义在 `RULES` 表中，每条规则包含起始状态、目标状态、守卫（guard）与作用动作（action）。

```mermaid
stateDiagram-v2
    [*] --> AI_DRAFTED : "POST /drafts"
    AI_DRAFTED --> OPEN : "接受审核 (Gate: DraftAcceptance)"
    AI_DRAFTED --> CANCELLED : "取消"
    OPEN --> CONTAINMENT_IN_PROGRESS : "开始围堵"
    OPEN --> INVESTIGATION : "转入调查"
    OPEN --> CANCELLED : "取消"
    CONTAINMENT_IN_PROGRESS --> INVESTIGATION : "无待决围堵"
    CONTAINMENT_IN_PROGRESS --> CANCELLED : "取消"
    INVESTIGATION --> CAPA_IN_PROGRESS : "启动 CAPA"
    INVESTIGATION --> CANCELLED : "取消"
    CAPA_IN_PROGRESS --> EFFECTIVENESS_REVIEW : "已记录 CAPA 效果"
    CAPA_IN_PROGRESS --> INVESTIGATION : "回退调查"
    EFFECTIVENESS_REVIEW --> CLOSED : "可关闭 (人类签名 + 有效 CAPA)"
    EFFECTIVENESS_REVIEW --> INVESTIGATION : "仅当 CAPA 被判定无效"
    EFFECTIVENESS_REVIEW --> CANCELLED : "取消"
```

**图示来源**
- [fsm.rs:40-130](file://crates/qms-kernel/src/fsm.rs#L40-L130)
- [fsm.rs:200-279](file://crates/qms-kernel/src/fsm.rs#L200-L279)

### 守卫与转换上下文

`TransitionContext` 承载状态机评估所需的全部事实：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `pending_containment` | `i64` | 待处理的围堵行动数量 |
| `acknowledged_containment` | `i64` | 已确认但未核验的围堵数量 |
| `verified_containment` | `i64` | 已核验的围堵数量 |
| `failed_containment` | `i64` | 失败的围堵数量 |
| `has_capa` | `bool` | 是否已关联 CAPA |
| `capa_effective` | `Option<bool>` | `Some(true)` 表示有效，`Some(false)` 表示无效，`None` 表示尚未记录 |
| `effectiveness_reviewed` | `bool` | 是否已完成有效性评审 |
| `closure_blockers` | `Vec<ClosureBlocker>` | 阻断关闭的原因列表 |
| `signature_present` | `bool` | 是否已存在人类签名（由 esign 设置） |

守卫种类如下：

| 守卫 | 作用 |
| --- | --- |
| `None` | 无条件允许 |
| `NoPendingContainment` | 要求不存在待处理围堵行动 |
| `CapaEffectivenessRecorded` | 要求已关联 CAPA 且已记录效果（无论有效或无效） |
| `ClosureReady` | 要求关闭就绪（无阻塞、有签名、CAPA 有效、有效性评审已记录） |
| `DraftAcceptance` | 草稿接受审核的门控 |

此外还有一条硬规则：从 `EFFECTIVENESS_REVIEW` 回退到 `INVESTIGATION` 仅在 CAPA 被判定为无效时才允许，否则返回 `IllegalTransition`。

### 关闭评估（Closure Assessment）

关闭评估由 `closure_assessment` 驱动，输入包括：链接的测试证据、围堵摘要、CAPA 摘要、已同步的源系统清单、以及当前时间。输出包含 `is_clear` 布尔与 `blockers` 数组。`blockers` 的稳定机器可读代码包括：

| 代码 | 含义 |
| --- | --- |
| `MISSING_TEST` | 必需测试缺失 |
| `ABNORMAL_TEST` | 必需测试结果为异常 |
| `UNREVIEWED_TEST` | 必需测试未复核 |
| `EXPIRED_TEST` | 必需测试过期 |
| `STALE_EVIDENCE` | 证据超出时效 |
| `CONTAINMENT_PENDING` | 仍有待处理围堵 |
| `CONTAINMENT_ACKNOWLEDGED_UNVERIFIED` | 已有确认但未核验的围堵 |
| `CONTAINMENT_FAILED` | 存在失败围堵 |
| `CAPA_MISSING` | 缺少 CAPA |
| `CAPA_NOT_EFFECTIVE` | CAPA 未判为有效 |
| `EFFECTIVENESS_REVIEW_MISSING` | 缺失有效性评审 |
| `SOURCE_SYNC_UNRECONCILED` | 源系统同步未对账 |
| `SOURCE_NEVER_SYNCED` | 源系统从未同步 |
| `SOURCE_EVIDENCE_STALE` | 源证据超时 |
| `SOURCE_CONTRACT_NOT_READY` | 源数据契约不满足 |

证据超过一年（`MAX_EVIDENCE_AGE_SECONDS = 365 * 24 * 60 * 60` 秒）被视为过时。

### AI 证据结构

AI 证据由 `AiGeneration` 描述，必须提供以下字段：

| 字段 | 是否必填 | 说明 |
| --- | --- | --- |
| `model` | 是 | 运行模型的标识，非空白 |
| `prompt_version` | 是 | prompt 模板版本，非空白 |
| `input` | 是 | 发送给模型的输入文本，非空白 |
| `rag_slices` | 否 | 检索增强切片数组，每项需提供 `source` 与 `text`，均不可为空 |

校验失败时返回对应的 `AI_*_REQUIRED` 或 `AI_RAG_SLICE_*_REQUIRED` 错误码。

### 电子签名语义

`SigningMeaning` 定义了人类签名的含义：

| 常量 | 字符串值 |
| --- | --- |
| `Review` | `REVIEW` |
| `Approval` | `APPROVAL` |
| `Close` | `CLOSE` |
| `Release` | `RELEASE` |
| Effectiveness | `EFFECTIVENESS` |

`Signature::human` 强制将 `signer_kind` 设为 `HUMAN`，因此智能体永远无法伪造人类签名。

**章节来源**
- [fsm.rs:1-130](file://crates/qms-kernel/src/fsm.rs#L1-L130)
- [fsm.rs:200-279](file://crates/qms-kernel/src/fsm.rs#L200-L279)
- [closure.rs:1-200](file://crates/qms-kernel/src/closure.rs#L1-L200)
- [ai_evidence.rs:1-79](file://crates/qms-kernel/src/ai_evidence.rs#L1-L79)
- [signature.rs:1-68](file://crates/qms-kernel/src/signature.rs#L1-L68)

## 架构总览

请求从浏览器或外部系统发起，先经 request-id 中间件绑定唯一 ID，再经 auth 中间件校验 Bearer 令牌并注入租户身份，最后路由到对应 handler。handler 内部以事务为单位读取、校验、写入，并通过 `append_audit` 记录审计日志，最后投递 Outbox 云事件供下游消费。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant RID as "request-id 中间件"
    participant Auth as "auth 中间件"
    participant Handler as "events handler"
    participant Kernel as "qms-kernel FSM / Closure"
    participant DB as "PostgreSQL"

    Client->>RID: POST /api/v1/events/drafts
    RID->>RID: 生成 request_id，注入 x-request-id
    RID->>Auth: next.run(request)
    Auth->>Auth: 解析 Authorization Bearer
    Auth->>DB: resolve_token(tenant, token)
    DB-->>Auth: tenant_id, actor_id, gate_context
    Auth->>Auth: 拒绝 X-Tenant-Id / X-Actor-Id
    Auth->>Handler: 注入 ReqCtx
    Handler->>Kernel: validate_citations / parse_ai_generation
    Handler->>Kernel: closure_assessment(...)
    Handler->>DB: INSERT quality_events + ai_generations
    Handler->>DB: append_audit + insert_outbox
    Handler->>DB: SELECT quality_events
    DB-->>Handler: row + closure
    Handler-->>Client: 201 Created + event_json
```

**图示来源**
- [events.rs:560-760](file://crates/qms-api/src/routes/events.rs#L560-L760)
- [middleware.rs:55-210](file://crates/qms-api/src/middleware.rs#L55-L210)

**章节来源**
- [events.rs:560-760](file://crates/qms-api/src/routes/events.rs#L560-L760)
- [middleware.rs:55-210](file://crates/qms-api/src/middleware.rs#L55-L210)

## 接口详解

### 通用约定

| 事项 | 约定 |
| --- | --- |
| 路径前缀 | `/api/v1` |
| 认证 | `Authorization: Bearer <token>` |
| 租户与主体 | 由 auth 中间件从 token 解析，不接受 `X-Tenant-Id`、`X-Actor-Id` 请求头 |
| 请求 ID | 响应头 `x-request-id` 始终存在；错误响应体内含 `request_id` |
| 失败信封 | `{ code, message, details, request_id }` |
| dry run | 多数写端点支持 `dry_run` 字段，返回预览而不落库 |
| 幂等性 | 客户端可通过 Idempotency-Key 配合框架完成重试安全 |

#### 请求体 JSON Schema（公共字段）

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `title` | string | 事件标题 |
| `description` | string | 事件描述 |
| `severity` | string | 严重级别 |
| `site_id` | string | 站点标识 |
| `trait_ref` | string | 业务特性引用（如 `food.temperature_excursion`） |
| `trait_payload` | object | 随特性而定的载荷；若提供则必须成对出现 |
| `citations` | array | 引用受控文档数组，每项含 `ref_type`、`ref_id`、`version`、`quote` |
| `source_refs` | array | 链接的源记录版本数组 |
| `reason` | string | 状态转移原因 |
| `reason_for_change` | string | 修订原因 |
| `to_state` | string | 目标状态，须为已知状态名 |
| `password` | string | 电子签名密码，用于调用方校验该账号口令 |
| `signing_meaning` | string | 签名含义，须为已知值 |
| `dry_run` | boolean | 是否为预演 |

---

### GET /events — 事件列表与分页

列出当前租户下的质量事件，按创建时间倒序排列，每一项的形状与 `GET /events/{id}` 完全一致。

| 项 | 值 |
| --- | --- |
| 方法 | GET |
| 路径 | `/api/v1/events` |
| 查询参数 | `limit=N`，范围 `[50, 500]`，默认 50，非正数回退默认值 |
| 成功 | 200 OK |
| 未认证 | 401 UNAUTHENTICATED |
| 租户越权 | 404 NOT_FOUND（RLS 屏蔽其他租户行） |

请求示例：

```bash
curl --request GET \
  --header "Authorization: Bearer $TOKEN" \
  --header "x-request-id: $(uuidgen)" \
  "https://host/api/v1/events?limit=50"
```

响应体：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `items` | array | 事件条目数组 |
| `total` | number | 总数（与 limit 同口径） |

每个条目的字段与 `GET /events/{id}` 相同。

**章节来源**
- [events.rs:1000-1072](file://crates/qms-api/src/routes/events.rs#L1000-L1072)
- [event_list.rs:1-242](file://crates/qms-api/tests/event_list.rs#L1-L242)

---

### POST /events/drafts — 起草事件

由 G1 Agent 提交一个待人工审核的事件草稿。需要 `CreateAiDraft` 动作授权，资源类型为 `QUALITY_EVENT`。

| 项 | 值 |
| --- | --- |
| 方法 | POST |
| 路径 | `/api/v1/events/drafts` |
| 成功 | 201 CREATED |
| 参数校验失败 | 422 UNPROCESSABLE_ENTITY |
| 无权限 | 403 FORBIDDEN |

请求体字段：

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `title` | 是 | 标题 |
| `description` | 否 | 描述，默认为空 |
| `severity` | 是 | 严重级别 |
| `site_id` | 是 | 站点 |
| `trait_ref` | 否 | 特性引用 |
| `trait_payload` | 否 | 特性载荷，与 `trait_ref` 必须成对 |
| `citations` | 否 | 受控文档引用 |
| `source_refs` | 否 | 源记录引用，缺省为 `[]` |
| `ai_generation` | 是 | AI 生成证据 |
| `dry_run` | 否 | 预演标志 |

`ai_generation` 结构：

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `model` | 是 | 模型版本 |
| `prompt_version` | 是 | prompt 版本 |
| `input` | 是 | 发送给模型的输入 |
| `rag_slices` | 否 | 检索切片数组，每项需 `source` 与 `text` |

请求示例：

```bash
curl --request POST \
  --header "Authorization: Bearer $AGENT_TOKEN" \
  --header "Content-Type: application/json" \
  --data '{
    "title": "冷链温度异常",
    "severity": "MAJOR",
    "site_id": "SITE-A",
    "trait_ref": "food.temperature_excursion",
    "trait_payload": {
      "product_ref": "PROD-001",
      "measured_value": 92,
      "limit_min": 80,
      "limit_max": 90,
      "unit": "celsius",
      "duration_seconds": 180
    },
    "citations": [{
      "ref_type": "CONTROLLED_DOCUMENT",
      "ref_id": "doc-id",
      "version": "1.0",
      "quote": "clause 4.2 cold chain limit"
    }],
    "source_refs": [],
    "ai_generation": {
      "model": "qms-drafter-2026-11",
      "prompt_version": "draft-v3",
      "input": "冷链温度曲线 2026-11-01 至 2026-11-03",
      "rag_slices": [{
        "source": "controlled_document:id@1.0",
        "text": "clause 4.2 cold chain limit"
      }]
    },
    "dry_run": false
  }' \
  "https://host/api/v1/events/drafts"
```

响应体字段（`event_json` 导出）：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | uuid | 事件 id |
| `biz_code` | string | 业务编号 |
| `title` | string | 标题 |
| `description` | string | 描述 |
| `severity` | string | 严重级别 |
| `status` | string | 初始为 `AI_DRAFTED` |
| `version` | integer | 初始为 1 |
| `origin` | string | 固定为 `AI_DRAFTED` |
| `created_by_kind` | string | 创建者角色 |
| `trait_ref` | string | 特性引用 |
| `trait_payload` | object | 特性载荷 |
| `citations` | array | 引用数组 |
| `source_refs` | array | 源引用数组 |
| `subject_ref` | string | 发现针对的人（来源源记录） |
| `subject_actor_id` | uuid | 发现针对的人 id |
| `closure_assessment.is_clear` | boolean | 关闭是否就绪 |
| `closure_assessment.blockers` | array | 阻塞项 |
| `closed_at` | datetime | 关闭时间，草稿期为 null |
| `dry_run` | boolean | 是否存在于预演预览 |
| `citation_check.count` | integer | 引用计数 |
| `citation_check.resolved` | integer | 已解析数量 |
| `citation_check.note` | string | 引用检查备注 |

如果携带 `dry_run`，会返回预览并回滚事务。正常路径会插入 `quality_events`、`ai_generations`，写入审计记录，投递 `qms.quality_event.ai_drafted` Outbox 事件。

校验失败的错误码：

| 错误码 | 触发条件 |
| --- | --- |
| `AI_GENERATION_EVIDENCE_REQUIRED` | 缺少 `ai_generation` |
| `AI_MODEL_REQUIRED` | `model` 为空 |
| `AI_PROMPT_VERSION_REQUIRED` | `prompt_version` 为空 |
| `AI_INPUT_REQUIRED` | `input` 为空 |
| `AI_RAG_SLICE_SOURCE_REQUIRED` | 切片缺少 `source` |
| `AI_RAG_SLICE_TEXT_REQUIRED` | 切片缺少 `text` |
| 校验相关错误 | `trait_ref`/`trait_payload` 不成对、引用无效 |

**章节来源**
- [events.rs:560-760](file://crates/qms-api/src/routes/events.rs#L560-L760)
- [ai_evidence.rs:1-79](file://crates/qms-kernel/src/ai_evidence.rs#L1-L79)
- [ai_evidence.rs:1-159](file://crates/qms-api/tests/ai_evidence.rs#L1-L159)

---

### POST /events/from-source — 由源系统事实创建事件

由确定性规则从源记录事实创建质量事件。需要 `RecordSourceFact` 动作授权。

| 项 | 值 |
| --- | --- |
| 方法 | POST |
| 路径 | `/api/v1/events/from-source` |
| 成功 | 201 CREATED |
| 参数校验失败 | 422 UNPROCESSABLE_ENTITY |
| 无权限 | 403 FORBIDDEN |

请求体字段：

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `source_record_id` | 是 | 源记录 id |
| `rule_id` | 是 | 确定性规则 id |
| `severity` | 是 | 严重级别 |
| `title` | 是 | 标题 |
| `description` | 否 | 描述，默认为空 |
| `dry_run` | 否 | 预演标志 |

处理流程：

```mermaid
flowchart TD
    Start([函数入口]) --> Parse["解析 source_record_id、rule_id、severity、title"]
    Parse --> RuleLookup["通过 rule(id) 查找规则"]
    RuleLookup --> RuleFound{"规则已注册?"}
    RuleFound -->|否| E422["返回 422 RULE_NOT_FOUND"]
    RuleFound -->|是| QueryRecord["查询 tenant 下 source_records"]
    QueryRecord --> RecordFound{"源记录存在?"}
    RecordFound -->|否| E404["返回 404 SOURCE_RECORD_NOT_FOUND"]
    RecordFound -->|是| CheckSys["校验 source_system 是否在规则白名单"]
    CheckSys --> SysOk{"系统匹配?"}
    SysOk -->|否| E422b["返回 422 RULE_SOURCE_SYSTEM_MISMATCH"]
    SysOk -->|是| QueryVersion["取最新版本 payload"]
    QueryVersion --> Matched{"evaluate(payload) 命中?"}
    Matched -->|否且非 dry_run| E422c["返回 422 RULE_NOT_MATCHED"]
    Matched -->|是| ResolveSubject["resolve_subject 解析 subject_ref / subject_actor_id"]
    ResolveSubject --> Insert["INSERT quality_events + source_links"]
    Insert --> Audit["append_audit + insert_outbox"]
    Audit --> Done([201 Created])
```

**图示来源**
- [events.rs:760-990](file://crates/qms-api/src/routes/events.rs#L760-L990)

响应体除 `event_json` 的标准字段外，还会追加 `rule_id`、`rule_matched` 以及 `subject_ref`、`subject_actor_id`。dry run 模式返回预览并插入 `quality_event_source_links` 不会执行，审计与 Outbox 也不会投递。

错误码：

| 错误码 | 触发条件 |
| --- | --- |
| `RULE_NOT_FOUND` | 规则未注册 |
| `SOURCE_RECORD_NOT_FOUND` | 源记录不存在 |
| `SOURCE_RECORD_VERSION_NOT_FOUND` | 源记录没有版本 |
| `RULE_SOURCE_SYSTEM_MISMATCH` | 规则的 source_systems 不包含该记录的来源系统 |
| `RULE_NOT_MATCHED` | 确定性规则 evaluate 未命中 |

**章节来源**
- [events.rs:760-990](file://crates/qms-api/src/routes/events.rs#L760-L990)
- [rules.rs:12-20](file://crates/qms-kernel/src/rules.rs#L12-L20)

---

### GET /events/{id} — 事件详情

| 项 | 值 |
| --- | --- |
| 方法 | GET |
| 路径 | `/api/v1/events/{id}` |
| 成功 | 200 OK |
| 找不到 | 404 QUALITY_EVENT_NOT_FOUND |

`{id}` 会被解析为 UUID。handler 加载行后重新计算一次 `closure_assessment`，保证返回的 `is_clear` 和 `blockers` 总是最新的。

响应体与列表项字段完全一致，这是测试断言的核心契约：列表中的每一个 item 都必须与详情接口的返回值逐字节相等。

**章节来源**
- [events.rs:990-1000](file://crates/qms-api/src/routes/events.rs#L990-L1000)
- [event_list.rs:80-140](file://crates/qms-api/tests/event_list.rs#L80-L140)

---

### PATCH /events/{id} — 事件修订

| 项 | 值 |
| --- | --- |
| 方法 | PATCH |
| 路径 | `/api/v1/events/{id}` |
| 前置条件 | 必须携带 `If-Match: "<version>"` 请求头 |
| 成功 | 200 OK |
| 缺少 If-Match | 412 PRECONDITION_REQUIRED |
| 版本冲突 | 409 CONFLICT（VERSION_CONFLICT） |
| 字段不在可修订白名单 | 422 UNPROCESSABLE_ENTITY |
| 修改阻塞规则 | 409 CONFLICT（QUALIFICATION_RULE_IMMUTABLE） |

可修订字段集合为：`title`、`description`、`severity`、`site_id`、`rule_id`、`trait_ref`、`trait_payload`、`citations`、`source_refs`。其余字段都会返回校验错误。

`changes` 是一个对象，其键名即为要变更的字段名，值为期望的新值。`reason_for_change` 必填且不能只包含空白。如果 `rule_id` 指向的是 blocking rule，修订会被拒绝，因为不允许静默地移除质量发现上的阻断规则。

响应体：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | uuid | 事件 id |
| `version` | integer | 新版本号 |
| `diff` | object | 每个字段的 `from`/`to` 差异映射 |
| `reason_for_change` | string | 变更原因 |
| `dry_run` | boolean | 是否存在于预演预览 |

dry run 只计算 diff 并不更新数据库；正常路径更新 `quality_events`，向 `event_revisions` 插入版本快照，审计记录，并返回刷新后的事件对象。

**章节来源**
- [events.rs:1100-1420](file://crates/qms-api/src/routes/events.rs#L1100-L1420)

---

### POST /events/{id}/transition — 生命周期状态转移

| 项 | 值 |
| --- | --- |
| 方法 | POST |
| 路径 | `/api/v1/events/{id}/transition` |
| 成功 | 200 OK |
| 状态非法 | 409 ILLEGAL_TRANSITION |
| 守卫失败 | 409 TRANSITION_GUARD_FAILED |
| 门控拒绝 | 403 FORBIDDEN |
| 状态值未知 | 422 UNPROCESSABLE_ENTITY |

请求体字段：

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `to_state` | 是 | 目标状态，必须为 `EventState` 之一 |
| `reason` | 是 | 转移原因 |
| `dry_run` | 否 | 预演标志 |

处理流程：

```mermaid
flowchart TD
    Start([函数入口]) --> Parse["解析 to_state、reason、dry_run"]
    Parse --> LoadRow["load_event 获取当前 status → from"]
    LoadRow --> TargetCheck{"目标为 Closed 或 Cancelled?"}
    TargetCheck -->|是| SelfRes["断言不是自己解决自己的质量发现"]
    TargetCheck -->|否| BuildCtx["构建 TransitionContext"]
    SelfRes --> BuildCtx
    BuildCtx --> GateCheck["check_transition(actor, from, to, context)"]
    GateCheck --> Allowed{"门控 + 守卫通过?"}
    Allowed -->|否| Err["返回 fsm_error: 409 / 403"]
    Allowed --> DryRun{"dry_run?"}
    DryRun -->|是| Preview["返回 planned_state 预览"]
    DryRun -->|否| UpdateStatus["UPDATE quality_events.status"]
    UpdateStatus --> Audit["append_audit + insert_outbox"]
    Audit --> Reload["重新加载事件 + closure_assessment"]
    Reload --> Done([200 OK])
```

**图示来源**
- [events.rs:1420-1600](file://crates/qms-api/src/routes/events.rs#L1420-L1600)

关于请求体中是否需要 `evidence` 引用字段：`transition` 端点本身不直接接收 `evidence` 字段。它通过 `TransitionContext.closure_blockers`、`signature_present`、`has_capa`、`capa_effective`、`effectiveness_reviewed` 间接获得证据侧的事实。真正决定关闭是否就绪的证据链（测试证据、围堵、CAPA、源同步）由 `closure_assessment` 与 `linked_evidence` 从 `quality_event_source_links`、`source_record_versions`、`containment_actions`、`capas` 聚合而来。因此证据引用是通过 `source_refs` 链接的源记录版本，而不是 transition 请求体的单独参数。

`esign` 端点的可选 `to_state` 会把 `signature_present` 置为 true 参与 `ClosureReady` 守卫评估，但 `transition` 调用时该标志为 false。

错误码与场景对照：

| 错误码 | 状态码 | 触发条件 |
| --- | --- | --- |
| `ILLEGAL_TRANSITION` | 409 | 不存在允许的 from → to 规则；或从 `EFFECTIVENESS_REVIEW` 回退调查但 CAPA 未判无效 |
| `TRANSITION_GUARD_FAILED` | 409 | `NoPendingContainment` 有遗留待决围堵；`CapaEffectivenessRecorded` 未关联 CAPA 或未记录效果；`ClosureReady` 存在阻塞项或缺签名/无效 CAPA / 有效性评审未记录 |
| `FORBIDDEN` | 403 | 门控拒绝，例如 agent 试图达到高风险转移；或 self resolution 禁止 |

**章节来源**
- [events.rs:1420-1600](file://crates/qms-api/src/routes/events.rs#L1420-L1600)
- [fsm.rs:200-279](file://crates/qms-kernel/src/fsm.rs#L200-L279)

---

### POST /events/{id}/esign — 电子签名

| 项 | 值 |
| --- | --- |
| 方法 | POST |
| 路径 | `/api/v1/events/{id}/esign` |
| 成功 | 200 OK |
| 密码错误 | 401/403（`verify_actor_password` 返回错误） |
| 签名语义非法 | 422 UNPROCESSABLE_ENTITY |
| 关闭被阻断 | 409 CLOSURE_BLOCKED |
| 状态转移失败 | 409 ILLEGAL_TRANSITION / TRANSITION_GUARD_FAILED |
| 无权限 | 403 FORBIDDEN |

请求体字段：

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `password` | 是 | 调用者的账户口令 |
| `signing_meaning` | 是 | 签名含义，取值来自 `SigningMeaning` |
| `to_state` | 否 | 可选，一并变更事件状态 |
| `dry_run` | 否 | 预演标志 |

关于 sign-off 对当前 actor 角色的要求：签名必须先通过 `Action::Sign` 的动作授权，然后调用 `verify_actor_password` 校验口令。最终 `Signature::human` 把 `signer_kind` 硬编码为 `HUMAN`。这意味着即使某个 `actor_kind == "AGENT"` 的角色侥幸绕过了上层授权，生成的签名也会被内核标记为人类；而在签名语义与高价值转移的门控里，内核会进一步判断该 actor 是否有资格执行 `WriteRecord`、`CloseRecord`、`Sign` 等操作，从而防止 agent 完成高风险步骤。

`esign` 会先把事件快照的 SM3 摘要写入 `signatures` 表，再为事件本体及每个链接证据拍摄不可变快照存入 `evidence_snapshots`。随后如果携带了 `to_state`，才执行与 `transition` 相同的 FSM 评估与状态更新。审计记录、Outbox 消息与状态更新全部在同一事务中提交。

dry run 模式下返回 `signature` 与 `outbox_message_id` 预览而不持久化。

响应体：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `event` | object | 刷新后的事件对象（含新的 closure_assessment） |
| `signature.id` | uuid | 签名记录 id |
| `signature.object_type` | string | 固定为 `QUALITY_EVENT` |
| `signature.object_id` | uuid | 事件 id |
| `signature.object_version` | integer | 被签名版本 |
| `signature.signer_actor_id` | uuid | 签名者 actor |
| `signature.signer_kind` | string | 固定为 `HUMAN` |
| `signature.signing_meaning` | string | 签名含义字符串 |
| `signature.record_digest` | string | 事件快照 SM3 摘要 |
| `signature.audit_record_id` | uuid | 审计记录 id |
| `signature.signed_at` | datetime | 签名时间 |
| `outbox_message_id` | uuid | 投递的消息 id |
| `dry_run` | boolean | 是否为预演 |

**章节来源**
- [events.rs:1600-1794](file://crates/qms-api/src/routes/events.rs#L1600-L1794)
- [signature.rs:1-68](file://crates/qms-kernel/src/signature.rs#L1-L68)

---

### GET /events/{id}/ai-generation — AI 证据生成记录

| 项 | 值 |
| --- | --- |
| 方法 | GET |
| 路径 | `/api/v1/events/{id}/ai-generation` |
| 成功 | 200 OK |
| 未找到 | 404 AI_GENERATION_NOT_FOUND |

此端点只做纯读取，不会重新调用模型。它按照存储原样返回 AI 生成时的证据，以便审计可以回放当时实际使用的内容。

响应体：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | uuid | 生成记录 id |
| `event_id` | uuid | 所属事件 id |
| `actor_id` | uuid | 生成触发者 actor |
| `actor_kind` | string | 创建者角色（可能是 `AGENT`） |
| `model` | string | 模型标识 |
| `prompt_version` | string | prompt 版本 |
| `input` | string | 输入文本 |
| `rag_slices` | array | 检索切片 |
| `created_at` | datetime | 创建时间 |

租户隔离与访问控制由 SQL 的 `tenant_id` 条件保障；另一租户拿同一 id 会得到 404。

**章节来源**
- [events.rs:1010-1072](file://crates/qms-api/src/routes/events.rs#L1010-L1072)
- [ai_evidence.rs:1-159](file://crates/qms-api/tests/ai_evidence.rs#L1-L159)

---

### 各端点的错误码汇总

| 错误码 | 状态码 | 触发端点 | 说明 |
| --- | --- | --- | --- |
| `NOT_FOUND` | 404 | 任意 get | 通用资源不存在 |
| `QUALITY_EVENT_NOT_FOUND` | 404 | GET/PATCH/POST transition/esign | 事件不存在 |
| `AI_GENERATION_NOT_FOUND` | 404 | GET ai-generation | 该事件无 AI 生成记录 |
| `SOURCE_RECORD_NOT_FOUND` | 404 | POST from-source | 源记录不存在 |
| `SOURCE_RECORD_VERSION_NOT_FOUND` | 404 | POST from-source | 源记录没有版本 |
| `FORBIDDEN` | 403 | 任意写端点 | 动作授权失败或门控拒绝 |
| `CALLER_CONTROLLED_IDENTITY_REJECTED` | 400 | 任意 | 请求头试图覆盖 `X-Tenant-Id` / `X-Actor-Id` |
| `UNAUTHENTICATED` | 401 | 任意 | 缺少 Bearer 令牌 |
| `UNSUPPORTED_MEDIA_TYPE` | 415 | 任意 | 媒体类型不符 |
| `PAYLOAD_TOO_LARGE` | 413 | 任意 | 请求体超 8 MB |
| `BAD_REQUEST` | 400 | 任意 | 解析失败或 ID 非法 |
| `PRECONDITION_REQUIRED` | 412 | PATCH | 缺少 `If-Match` |
| `ILLEGAL_TRANSITION` | 409 | POST transition | 不存在允许的 from → to |
| `TRANSITION_GUARD_FAILED` | 409 | POST transition | 守卫校验失败 |
| `VERSION_CONFLICT` | 409 | PATCH | `If-Match` 版本不一致 |
| `QUALIFICATION_RULE_IMMUTABLE` | 409 | PATCH | 试图改写质量发现的阻断规则 |
| `CLOSURE_BLOCKED` | 409 | POST esign(to_state=Closed) | 关闭仍有阻塞项 |
| `REASON_FOR_CHANGE_REQUIRED` | 422 | PATCH | `reason_for_change` 缺失或全空白 |
| `AI_GENERATION_EVIDENCE_REQUIRED` | 422 | POST drafts | 缺少 `ai_generation` |
| `AI_MODEL_REQUIRED` | 422 | POST drafts | `model` 为空 |
| `AI_PROMPT_VERSION_REQUIRED` | 422 | POST drafts | `prompt_version` 为空 |
| `AI_INPUT_REQUIRED` | 422 | POST drafts | `input` 为空 |
| `AI_RAG_SLICE_SOURCE_REQUIRED` | 422 | POST drafts | 切片缺少 source |
| `AI_RAG_SLICE_TEXT_REQUIRED` | 422 | POST drafts | 切片缺少 text |

**章节来源**
- [events.rs:960-1000](file://crates/qms-api/src/routes/events.rs#L960-L1000)
- [events.rs:1120-1420](file://crates/qms-api/src/routes/events.rs#L1120-L1420)
- [events.rs:1420-1600](file://crates/qms-api/src/routes/events.rs#L1420-L1600)
- [events.rs:1600-1794](file://crates/qms-api/src/routes/events.rs#L1600-L1794)

---

### 中间件追踪与 tenant_id 注入

request-id 中间件的职责：

1. 用 `Uuid::new_v4()` 生成请求 ID。
2. 写入 `x-request-id` 响应头。
3. 对于客户端错误或服务器错误响应，统一包装为 `{ code, message, details }` 信封。
4. 如果信封里缺少 `request_id`，自动补齐。
5. 移除 `content-length` 以避免旧长度与重写后的 body 不一致。

auth 中间件的职责：

1. 白名单跳过 `/health` 与 `/api/v1/auth/login`。
2. 从 `Authorization: Bearer <token>` 提取 token。
3. 用 `resolve_token` 解析出 `tenant_id`、`actor_id`、`actor_kind`、`gate_context`。
4. 严格拒绝 `X-Tenant-Id`、`X-Actor-Id` 请求头，避免调用方篡改身份。
5. 可选地读取 `Delegation-Id` 请求头并加载 Act-As 委托，但每次真实授权时仍由内核重新校验。
6. 把 `AuthContext` 与 `ActAsDelegation` 写入请求扩展，后续 handler 通过 `ReqCtx` 获取。

请求与租户的关联路径：

```mermaid
flowchart LR
    Hdr["Authorization: Bearer <token>"] --> Resolve["resolve_token(...)"]
    Resolve --> Ctx["AuthContext:<br/>tenant_id, actor_id, actor_kind, gate_context"]
    Ctx --> ReqCtx["ReqCtx"]
    ReqCtx --> Tx["begin_tenant(state.pool(), tenant_id)"]
    Tx --> SQL["SQL 查询带有 tenant_id 条件"]
    Ctx --> Audit["append_audit(...).request(ctx.request_id)"]
    Ctx --> Gate["authorize(action, resource, resource_id)"]
```

**图示来源**
- [middleware.rs:55-210](file://crates/qms-api/src/middleware.rs#L55-L210)

**章节来源**
- [middleware.rs:55-210](file://crates/qms-api/src/middleware.rs#L55-L210)
- [event_list.rs:200-242](file://crates/qms-api/tests/event_list.rs#L200-L242)

## 依赖关系分析

```mermaid
graph TB
    Events["routes/events.rs"] --> Middleware["middleware.rs<br/>request_id + auth"]
    Events --> FSM["kernel/fsm.rs"]
    Events --> Closure["kernel/closure.rs"]
    Events --> AiEvidence["kernel/ai_evidence.rs"]
    Events --> Signature["kernel/signature.rs"]
    Events --> ModRt["routes/mod.rs<br/>parse_citations / blocker_json"]
    Events --> Rules["kernel/rules.rs"]
    FSM --> Gate["gate<br/>Action / Actor"]
    Closure --> Containment["containment<br/>ContainmentState"]
    Closure --> Capa["capa<br/>CapaState"]
    Events --> DB["quality_events / evidence_snapshots / ai_generations / signatures / event_revisions / source_record_versions"]
```

**图示来源**
- [events.rs:1-40](file://crates/qms-api/src/routes/events.rs#L1-L40)
- [fsm.rs:1-40](file://crates/qms-kernel/src/fsm.rs#L1-L40)

**章节来源**
- [events.rs:1-40](file://crates/qms-api/src/routes/events.rs#L1-L40)

## 性能注意事项

- **列表查询**：`GET /events` 带 `LIMIT`，最大 500。默认 50，建议按业务页面大小设置。
- **证据聚合**：`closure_assessment` 会对每个事件多次查询 `source_record_versions` 的最新版本，事件量大时可考虑批量查询以减小往返次数。
- **最大请求体**：request-id 中间件对响应体做内存缓冲限制为 8 MB，异常路径会跳过缓冲并发送空体。
- **证据老化**：超过一年的证据一律被视为过时，会直接产生 `STALE_EVIDENCE` 阻断。
- **单事务设计**：`esign` 与 `transition` 均在一个事务内完成写入、审计、Outbox 投递，减少部分失败时的不一致窗口。

[本节为通用性能建议，不直接分析具体源码文件]

## 故障排查指南

| 现象 | 可能原因 | 排查方向 |
| --- | --- | --- |
| 返回列表为空 | 租户隔离生效 | 核对 `Authorization` 令牌属于预期租户 |
| `CALLER_CONTROLLED_IDENTITY_REJECTED` | 请求携带 `X-Tenant-Id` 或 `X-Actor-Id` | 移除这些请求头，身份必须由后端解析 token |
| `NOT_AUTHENTICATED` / `UNAUTHENTICATED` | 缺少 `Authorization` 头或 token 无效 | 携带正确的 Bearer token |
| `PRECONDITION_REQUIRED` | PATCH 未带 `If-Match` | 传入 `If-Match: "<当前 version>"` |
| `VERSION_CONFLICT` | 并发修订导致版本漂移 | 用最新事件对象的 version 重试 |
| `ILLEGAL_TRANSITION` | 不在允许规则表中 | 对照 `EventState` 与 `RULES` 表 |
| `TRANSITION_GUARD_FAILED` | 残留待决围堵、无 CAPA 效果、关闭未就绪 | 查看响应体中的阻断原因提示 |
| `FORBIDDEN` | 门控拒绝或 self resolution | 检查 actor 是否具备 `Sign` / `WriteRecord` 等动作 |
| `CLOSURE_BLOCKED` | 仍有 `blockers` | 逐个清除 `blockers` 后重试 |
| `AI_GENERATION_EVIDENCE_REQUIRED` | 缺少 `ai_generation` | 补全模型版本、prompt 版本与输入 |
| `AI_RAG_SLICE_SOURCE_REQUIRED` | 切片缺少 source | 为每个 rag_slice 填写 source |
| `AI_RANG_SLICE_TEXT_REQUIRED` | 切片缺少 text | 为每个 rag_slice 填写 text |

调试建议：

- 优先通过 `x-request-id` 在日志中串起一次完整的请求链路。
- 对于 `transition`，关注 `blockers` 数组中的 `code`，它可以直接用于前端展示用户下一步要做的事。
- 对 `esign`，若只想验证签名行为而不改变状态，可以不传 `to_state`。

**章节来源**
- [events.rs:960-1000](file://crates/qms-api/src/routes/events.rs#L960-L1000)
- [events.rs:1120-1600](file://crates/qms-api/src/routes/events.rs#L1120-L1600)
- [events.rs:1600-1794](file://crates/qms-api/src/routes/events.rs#L1600-L1794)

## 结论

事件与工作流 API 围绕三件事展开：**确定性地从源证据建事件**、**用强约束的 FSM 推进生命周期**、**用不可篡改的人类签名锁定结论**。API 层的职责是解析、授权、写入与渲染；内核层的 `fsm.rs`、`closure.rs`、`ai_evidence.rs`、`signature.rs` 负责策略与不变量，这样业务方不需要自行实现状态校验即可满足质量体系的可追溯与防篡改要求。中间件层确保每笔请求都有可追踪的请求 ID、明确归属的租户上下文，并且调用方永远不能通过请求头伪装身份。

[本节为总结性内容，不直接分析具体源码文件]