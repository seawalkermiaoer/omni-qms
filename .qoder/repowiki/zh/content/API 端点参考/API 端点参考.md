# API 端点参考

<cite>
**本文档引用的文件**
- [lib.rs](file://crates/qms-api/src/lib.rs)
- [auth.rs](file://crates/qms-api/src/auth.rs)
- [error.rs](file://crates/qms-api/src/error.rs)
- [middleware.rs](file://crates/qms-api/src/middleware.rs)
- [routes/mod.rs](file://crates/qms-api/src/routes/mod.rs)
- [platform.rs](file://crates/qms-api/src/routes/platform.rs)
- [events.rs](file://crates/qms-api/src/routes/events.rs)
- [objects.rs](file://crates/qms-api/src/routes/objects.rs)
- [delegations.rs](file://crates/qms-api/src/routes/delegations.rs)
- [responsibility.rs](file://crates/qms-api/src/routes/responsibility.rs)
- [contract.rs](file://crates/qms-api/src/routes/contract.rs)
- [interception.rs](file://crates/qms-api/src/routes/interception.rs)
- [sync.rs](file://crates/qms-api/src/routes/sync.rs)
- [audit.rs](file://crates/qms-api/src/routes/audit.rs)
- [attachments.rs](file://crates/qms-api/src/routes/attachments.rs)
- [exports.rs](file://crates/qms-api/src/routes/exports.rs)
- [outbox.rs](file://crates/qms-api/src/routes/outbox.rs)
- [retention.rs](file://crates/qms-api/src/routes/retention.rs)
- [acceptance.rs](file://crates/qms-api/src/routes/acceptance.rs)
- [delivery.rs](file://crates/qms-api/src/routes/delivery.rs)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细端点参考](#详细端点参考)
6. [鉴权与请求头传递方式](#鉴权与请求头传递方式)
7. [错误码与限流提示](#错误码与限流提示)
8. [依赖关系分析](#依赖关系分析)
9. [性能考量](#性能考量)
10. [故障排查指南](#故障排查指南)
11. [结论](#结论)

## 简介

OMNI-QMS 是一个面向制药/医疗器械质量体系的系统，通过一组 RESTful HTTP 端点对外暴露租户隔离的审核、合规、事件、工作流、对象模型、同步与交付能力。所有端点均基于 Axum + PostgreSQL 实现，统一使用 `application/json` 媒体类型，并以 `{"code","message","details","request_id"}` 标准错误信封响应。

本项目的设计要点：

- **身份由服务端上下文决定**，绝不从调用方控制头中读取 `X-Tenant-ID` / `X-Actor-ID`，后者会被主动拒绝并安全审计。
- **认证方式支持三种**：人类会话令牌（登录获取）、Agent Token、Source Token（含 A/B）。
- **事务与租户隔离**：每个租户级请求打开一个事务并固定 `app.tenant_id`，PostgreSQL RLS 负责行级隔离。
- **幂等性**：可通过请求体中的 `dry_run` 字段进行预览，配合 outbox 实现精确一次投递。
- **网关（Gate）授权**：每个动作都经过 `authorize_action` 校验，高风险 Agent 拒绝与委派拒绝会被写入安全审计记录。

## 项目结构

后端代码位于 `crates/qms-api/src/`，核心入口为 `lib.rs` 中的 `build_router`，它把全部路由装配为一个 `Router` 树；`main.rs` 只负责初始化配置与应用状态。

```mermaid
graph TB
    Main["main.rs<br/>应用启动"] --> Lib["lib.rs<br/>build_router"]
    Lib --> RoutesMod["routes/mod.rs<br/>路由汇总"]
    RoutesMod --> Platform["platform.rs<br/>健康/登录/me/文档/对象契约"]
    RoutesMod --> Events["events.rs<br/>事件/过渡/电子签名/AI生成"]
    RoutesMod --> Objects["objects.rs<br/>通用对象记录"]
    RoutesMod --> Quality["quality/*<br/>CAPA/召回/留样/保留"]
    RoutesMod --> Delegations["delegations.rs"]
    RoutesMod --> Contract["contract.rs"]
    RoutesMod --> Responsibility["responsibility.rs"]
    RoutesMod --> Interception["interception.rs"]
    RoutesMod --> Sync["sync.rs"]
    RoutesMod --> Audit["audit.rs"]
    RoutesMod --> Attachments["attachments.rs"]
    RoutesMod --> Exports["exports.rs"]
    RoutesMod --> Outbox["outbox.rs"]
    RoutesMod --> Acceptance["acceptance.rs"]
    RoutesMod --> Delivery["delivery.rs"]
    Lib --> Auth["auth.rs<br/>令牌解析/登录/密码校验"]
    Lib --> Middleware["middleware.rs<br/>请求ID/鉴权/委派检查"]
    Lib --> Error["error.rs<br/>统一错误信封"]
```

**图表来源**
- [lib.rs:24-160](file://crates/qms-api/src/lib.rs#L24-L160)
- [routes/mod.rs:1-30](file://crates/qms-api/src/routes/mod.rs#L1-L30)

**章节来源**
- [lib.rs:1-40](file://crates/qms-api/src/lib.rs#L1-L40)
- [routes/mod.rs:1-30](file://crates/qms-api/src/routes/mod.rs#L1-L30)

## 核心组件

### 请求上下文 ReqCtx

`ReqCtx` 是每个处理器共用的已认证上下文，包含 `AuthContext`、可选的 `RequestId` 和可选的 `ActAsDelegation`。它实现了 `FromRequestParts`，因此可以被直接注入为 handler 参数。

```mermaid
classDiagram
    class ReqCtx {
        +AuthContext auth
        +Uuid request_id
        +ActAsDelegation act_as
        +actor() Actor
        +actor_id() Uuid
        +actor_kind() String
        +tenant_id() Uuid
    }
    class AuthContext {
        +Actor actor
        +Uuid tenant_id
        +Uuid session_id
        +String via
        +Vec site_scope
    }
    class ActAsDelegation {
        +Delegation delegate
    }
    class ApiError {
        +StatusCode status
        +String code
        +String message
        +Value details
    }
    ReqCtx --> AuthContext : "持有"
    ReqCtx --> ActAsDelegation : "可选"
    ApiError --> Status : "HTTP 状态映射"
```

**图表来源**
- [routes/mod.rs:44-95](file://crates/qms-api/src/routes/mod.rs#L44-L95)
- [auth.rs:24-40](file://crates/qms-api/src/auth.rs#L24-L40)
- [error.rs:12-40](file://crates/qms-api/src/error.rs#L12-L40)

### 中间件链

中间件按外层到内层顺序依次执行：请求 ID → 认证 → 幂等/委派 → 业务路由。其中 `is_public_path` 放行 `/health` 与 `/api/v1/auth/login`，其余路径必须携带 `Authorization: Bearer <token>`。

```mermaid
flowchart TD
    Start(["HTTP 请求进入"]) --> GenRID["生成 request_id 并插入扩展"]
    GenRID --> PublicPath{"路径是否公开<br/>/health 或 /auth/login"}
    PublicPath -->|是| SkipAuth["跳过鉴权直连路由"]
    PublicPath -->|否| ReadToken["读取 Authorization header"]
    ReadTok en{Bearer 存在?} -->|否| Err401["返回 UNAUTHENTICATED"]
    ReadToken -->|是| Resolve["resolve_token 解析身份"]
    Resolve --> IdentityGuard["检查 X-Actor-ID / X-Tenant-ID 被拒绝"]
    IdentityGuard --> Delegation{"是否存在 X-Act-As 委派引用"}
    Delegation -->|是| LoadDelegation["加载委派并注入 ActAsDelegation"]
    Delegation -->|否| PassToRoute["交给路由处理器"]
    LoadDelegation --> PassToRoute
```

**图表来源**
- [middleware.rs:42-160](file://crates/qms-api/src/middleware.rs#L42-L160)
- [auth.rs:170-300](file://crates/qms-api/src/auth.rs#L170-L300)

**章节来源**
- [middleware.rs:1-160](file://crates/qms-api/src/middleware.rs#L1-L160)
- [routes/mod.rs:44-95](file://crates/qms-api/src/routes/mod.rs#L44-L95)

## 架构总览

以下图展示端到端的调用链：调用方经过中间件鉴权、授权、委派，最终落到具体的 handler；错误在 `ApiError::into_response` 中被标准化。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant MWS as "中间件链"
    participant ROUTE as "路由处理器"
    participant AUTH as "auth.resolve_token"
    participant DB as "PostgreSQL"

    Client->>MWS: "POST /api/v1/auth/login"
    MWS->>ROUTE: "转发给 platform::login_handler"
    ROUTE->>AUTH: "login(state, email, password)"
    AUTH->>DB: "qms_login_lookup(email)"
    DB-->>AUTH: "账号行(含密码哈希)"
    AUTH->>AUTH: "verify_password()"
    AUTH->>DB: "INSERT sessions"
    DB-->>AUTH: "OK"
    AUTH-->>ROUTE: "LoginOutcome"
    ROUTE-->>Client: "200 OK + token/texpires_at/actor"

    Note over Client,MWS: "后续受保护接口需传 Authorization: Bearer"
    Client->>MWS: "GET /api/v1/auth/me"
    MWS->>AUTH: "resolve_token(bearer)"
    AUTH->>DB: "SELECT * FROM qms_session_resolve($1)"
    DB-->>AUTH: "actor + tenant + site_scope"
    AUTH-->>ROUTE: "AuthContext"
    ROUTE-->>Client: "200 OK + actor/tenant/session_id"
```

**图表来源**
- [platform.rs:47-90](file://crates/qms-api/src/routes/platform.rs#L47-L90)
- [auth.rs:170-300](file://crates/qms-api/src/auth.rs#L170-L300)
- [middleware.rs:100-160](file://crates/qms-api/src/middleware.rs#L100-L160)

## 详细端点参考

### 认证 API

#### POST /api/v1/auth/login

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| URL | `/api/v1/auth/login` |
| 鉴权 | 无需鉴权（公开路径） |
| 请求体 | `email: string`、`password: string` |
| 成功响应 | `token: string`、`token_type: "opaque"`、`expires_at: RFC3339`、`actor: {...}`、`tenant_id: uuid` |
| 失败 | `INVALID_CREDENTIALS`（用户名/密码错误）、`ACTOR_INACTIVE`（账号未激活）、`DEMO_CREDENTIAL_REJECTED`（生产环境使用 seeded demo） |

最小可用示例（JSON 请求体）：

```json
{
  "email": "user@tenant.com",
  "password": "your-password"
}
```

常见报错：

- `UNAUTHENTICATED` — 若以错误的 bearer token 调用了该接口之外的端点。
- `INVALID_JSON` — 请求体不是合法 JSON。

**章节来源**
- [platform.rs:47-76](file://crates/qms-api/src/routes/platform.rs#L47-L76)
- [auth.rs:230-330](file://crates/qms-api/src/auth.rs#L230-L330)

#### GET /api/v1/auth/me

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| URL | `/api/v1/auth/me` |
| 鉴权 | 需要任何已认证的 bearer token |
| 响应 | `actor: {...}`、`tenant_id: uuid`、`authenticated_via: "AGENT_TOKEN\|SOURCE_TOKEN\|SESSION"`、`session_id: uuid` |

说明：`via` 字段表明本次请求是通过 Agent Token、Source Token 还是人类会话登录取证的。

**章节来源**
- [platform.rs:68-76](file://crates/qms-api/src/routes/platform.rs#L68-L76)

#### GET /health

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| URL | `/health` |
| 鉴权 | 无需鉴权 |
| 成功响应 | `{status: "ok"\|"degraded", database: "ok"\|"unavailable", service: "omni-qms-api", env}` |
| 数据库不可用时 | `503 Service Unavailable` |

**章节来源**
- [platform.rs:22-46](file://crates/qms-api/src/routes/platform.rs#L22-L46)

### 事件与工作流 API

事件 API 覆盖 G1 Agent 草稿、G1 确定性源事实、修订、状态过渡、电子签名与 AI 生成元数据查询。

#### POST /api/v1/events/drafts

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| URL | `/api/v1/events/drafts` |
| 鉴权 | 需要具有 `CreateAiDraft` 动作授权的 Actor |
| 请求体 | `title`、`description`、`severity`、`site_id`、可选 `trait_ref`+`trait_payload`、`citations`、`source_refs`、必填 `ai_generation: {model, prompt_version, input, rag_slices}` |
| 成功 | `201 Created` + 事件完整视图 |
| 失败 | `AI_GENERATION_EVIDENCE_REQUIRED`、`VALIDATION_FAILED`、`OBJECT_UNKNOWN` |

最小可用示例（请求体片段）：

```json
{
  "title": "COA 检测异常",
  "severity": "HIGH",
  "site_id": "SITE-001",
  "ai_generation": {
    "model": "gpt-4",
    "prompt_version": "v1",
    "input": "待审证据摘要",
    "rag_slices": []
  }
}
```

#### POST /api/v1/events/from-source

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| URL | `/api/v1/events/from-source` |
| 鉴权 | 需要 `RecordSourceFact` 动作 |
| 请求体 | `source_record_id`、`rule_id`、`severity`、`title`、可选 `description` |
| 成功 | `201 Created` + 事件视图 |
| 失败 | `RULE_NOT_FOUND`、`SOURCE_RECORD_NOT_FOUND`、`RULE_SOURCE_SYSTEM_MISMATCH`、`SOURCE_RECORD_VERSION_NOT_FOUND`、`RULE_NOT_MATCHED` |

#### GET /api/v1/events/{id}

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| URL | `/api/v1/events/{id}` |
| 鉴权 | 任意已认证 |
| 成功 | 事件视图 + `closure_assessment.is_clear` 与 `blockers` |
| 失败 | `QUALITY_EVENT_NOT_FOUND` |

#### PATCH /api/v1/events/{id}

| 项目 | 内容 |
|---|---|
| 方法 | `PATCH` |
| URL | `/api/v1/events/{id}` |
| 鉴权 | `WriteRecord` + 对象级授权 |
| 必要 Header | `If-Match: "<version>"`（当前版本号） |
| 请求体 | `{changes: {...}, reason_for_change: string}`，`changes` 可写键限 `title/description/severity/site_id/trait_ref/trait_payload/citations/source_refs/rule_id` |
| 成功 | `200 OK` + 事件视图 + `diff` + `reason_for_change` |
| 失败 | `PRECONDITION_REQUIRED`、`VERSION_CONFLICT`、`REASON_FOR_CHANGE_REQUIRED`、`QUALIFICATION_RULE_IMMUTABLE` |

#### POST /api/v1/events/{id}/transition

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| URL | `/api/v1/events/{id}/transition` |
| 鉴权 | 对应过渡所需的 Gate（如 `Close` / `Cancel`） |
| 请求体 | `to_state`、`reason`，可选 `dry_run` |
| 成功 | `200 OK` + 事件视图（dry_run 时附带 `planned_state`） |
| 失败 | `TRANSITION_GUARD_FAILED`、`ILLEGAL_TRANSITION`、`QUALIFICATION_SELF_RESOLUTION_FORBIDDEN`、`CLOSURE_BLOCKED` |

#### POST /api/v1/events/{id}/esign

| 项目 | 内容 |
|---|---|
| 方法 | `POST` |
| URL | `/api/v1/events/{id}/esign` |
| 鉴权 | `Sign` 动作，仅限人类 Actor（Agent 将被拒绝并安全审计） |
| 请求体 | `password`、`signing_meaning`、可选 `to_state`、可选 `dry_run` |
| 成功 | `200 OK` + `event`、`signature{id/object_type/object_id/object_version/signer_actor_id/signer_kind/signing_meaning/record_digest/audit_record_id/signed_at}`、`outbox_message_id`、`dry_run` |
| 失败 | `SIGNATURE_PASSWORD_INVALID`、`TRANSITION_GUARD_FAILED`、`CLOSURE_BLOCKED` |

#### GET /api/v1/events/{id}/ai-generation

| 项目 | 内容 |
|---|---|
| 方法 | `GET` |
| URL | `/api/v1/events/{id}/ai-generation` |
| 鉴权 | 任意已认证 |
| 成功 | `{id, event_id, actor_id, actor_kind, model, prompt_version, input, rag_slices, created_at}` |
| 失败 | `AI_GENERATION_NOT_FOUND` |

#### GET /api/v1/events?limit=N

分页列表，默认 50、上限 500。每一项与 `GET /events/{id}` 形状一致。

```mermaid
flowchart TD
    Start(["收到 transition/esign 请求"]) --> Parse["解析 to_state / signing_meaning"]
    Parse --> Authorize["Gate 授权校验"]
    Authorize --> GateOk{"授权通过?"}
    GateOk -->|否| SecurityAudit["记录 SECURITY_AGENT_G3_REJECTED 审计"]
    SecurityAudit --> ReturnErr["返回 DENIAL 错误"]
    GateOk -->|是| Closure["执行 closure_assessment"]
    Closure --> SelfRes{"关闭/取消且涉及资格发现自我解决?"}
    SelfRes -->|是| Forbidden["返回 QUALIFICATION_SELF_RESOLUTION_FORBIDDEN"]
    SelfRes -->|否| DryRun{"dry_run 预览?"}
    DryRun -->|是| Preview["返回 planned_state / signature 预览"]
    DryRun -->|否| Commit["UPDATE state / 写审计 / 插 evidence_snapshots / 入 outbox"]
    Commit --> Render["渲染事件视图 + 闭包评估"]
    Render --> End(["返回 200 响应"])
    Preview --> End
```

**图表来源**
- [events.rs:1359-1497](file://crates/qms-api/src/routes/events.rs#L1359-L1497)
- [events.rs:1502-1794](file://crates/qms-api/src/routes/events.rs#L1502-L1794)

**章节来源**
- [events.rs:562-764](file://crates/qms-api/src/routes/events.rs#L562-L764)
- [events.rs:1009-1050](file://crates/qms-api/src/routes/events.rs#L1009-L1050)
- [events.rs:1359-1497](file://crates/qms-api/src/routes/events.rs#L1359-L1497)
- [events.rs:1502-1794](file://crates/qms-api/src/routes/events.rs#L1502-L1794)

### 对象模型 API（Registry-Driven Records）

#### GET /api/v1/objects/{object_type}/records

列出指定对象类型的记录，仅读。

#### POST /api/v1/objects/{object_type}/records

创建一条记录：

| 项目 | 内容 |
|---|---|
| 鉴权 | 对应的 `create_action` 动作 |
| 必填字段 | 由对象契约的 `required_fields` 决定 |
| 请求体 | `{payload: {...}}`，`payload_patch`（JSON Patch）、`linked_refs`、`dry_run`、`reason` |
| 成功 | `201 Created` + 记录视图 |
| 失败 | `OBJECT_UNKNOWN`、`REQUIRED_FIELDS_MISSING`、`GUARD_FAILED`、`SOURCE_BINDING_REQUIRED` |

#### GET /api/v1/objects/{object_type}/records/{id}

获取单条记录详情（含 `payload`、`linked_refs`、`source_system`、`version` 等）。

#### PATCH /api/v1/objects/{object_type}/records/{id}

对记录做修订，要求 `If-Match` 提供当前版本。可修改字段由对象的契约约束，变更会写入 `event_revisions` 表。

#### POST /api/v1/objects/{object_type}/records/{id}/transition

触发对象记录的过渡，与事件的过渡逻辑共用 `check_transition` + `ClosureAssessment`。

#### POST /api/v1/objects/{object_type}/records/{id}/esign

对对象记录做电子签名，与事件电子签名共用 `Signature::human`、`evidence_snapshots` 记录逻辑。

### CAPA / 召回 / 保留 API

#### POST /api/v1/capas

创建纠正预防措施（CAPA），返回 CAPA 实体与事件关联。

#### POST /api/v1/capas/{id}/effectiveness

标记 CAPA 的有效性评审结果（有效/无效/重新打开），影响事件关闭的闭包评估。

#### POST /api/v1/recalls / GET /api/v1/recalls

创建或列出召回记录。

#### POST /api/v1/recalls/{id}/quantities

录入召回数量，用于统计范围核对。

#### POST /api/v1/recalls/{id}/statutory

登记法定报告义务（statutory obligation）。

#### 保留（Retention）API

| 方法 | URL | 说明 |
|---|---|---|
| `POST` | `/api/v1/retention/rules` | 创建保留规则 |
| `GET` | `/api/v1/retention/rules` | 列出保留规则 |
| `GET` | `/api/v1/retention/objects/{object_type}/{object_id}` | 评估某对象是否符合销毁条件 |
| `POST` | `/api/v1/retention/holds` | 放置保留（hold） |
| `POST` | `/api/v1/retention/holds/{id}/release` | 解除保留 |
| `POST` | `/api/v1/retention/disposals` | 批准销毁 |

### 委托 / 合同 / 责任 / 拦截 API

#### 委托（Delegations）

| 方法 | URL | 说明 |
|---|---|---|
| `POST` | `/api/v1/delegations` | 创建委派（human-only，限制动作/对象类型/时间范围） |
| `GET` | `/api/v1/delegations` | 列出委派 |
| `POST` | `/api/v1/delegations/{id}/revoke` | 撤销委派 |

委派的 UUID 引用通过请求头 `X-Act-As` 传入，中间件在入口处加载并缓存为 `ActAsDelegation`，后续每次授权都会用其再次检查。

#### 合同（Data Contracts）

| 方法 | URL | 说明 |
|---|---|---|
| `GET` | `/api/v1/source-contracts` | 列出所有 Source Contract |
| `PUT` | `/api/v1/source-contracts/{source_system}` | 设置 Source Contract（映射字段/必填字段） |
| `GET` | `/api/v1/source-contracts/{source_system}/readiness` | 评估源系统就绪程度（`gaps`） |

#### 责任（Responsibilities）

| 方法 | URL | 说明 |
|---|---|---|
| `GET` | `/api/v1/source-responsibilities` | 列出各源系统的责任映射 |
| `PUT` | `/api/v1/source-responsibilities/{source_system}` | 设置某源系统的责任归属 |

#### 拦截（Interception）

| 方法 | URL | 说明 |
|---|---|---|
| `GET` | `/api/v1/source-interception/{source_system}` | 查询某源系统的拦截策略 |
| `PUT` | `/api/v1/source-interception/{source_system}` | 设置拦截策略（阻断/允许/观察） |

### 同步与 Reconcile API

#### POST /api/v1/sync-runs / GET /api/v1/sync-runs

声明一个新的同步轮次（`declare_sync_run`），或列出历史轮次（`list_sync_runs`，带 `?limit` 分页）。

#### GET /api/v1/sync-runs/{id}

查看单个同步轮次的细节，包括导入计数、失败数、解释等。

#### POST /api/v1/sync-runs/{id}/explanations

为某个不一致项填写人工解释，使其从阻塞项中移除。

#### GET /api/v1/source-freshness / PUT /api/v1/source-freshness/{source_system}

查询/更新各源系统的新鲜度策略，即证据最大可接受年龄（秒）以及是否视为已同步。

```mermaid
sequenceDiagram
    participant System as "上游系统"
    participant Sync as "/api/v1/sync-runs"
    participant Fresh as "/api/v1/source-freshness"
    participant Contract as "/api/v1/source-contracts/{system}/readiness"

    System->>Sync: "POST declare_sync_run (records, timestamps, hashes)"
    Sync->>Fresh: "读取 source_freshness 策略"
    Fresh-->>Sync: "{max_age_seconds, source_contract...}"
    Sync->>Contract: "readiness 评估 gaps"
    Contract-->>Sync: "gaps[]"
    Sync-->>System: "{run_id, imported, failed, explanations_needed}"
```

**图表来源**
- [sync.rs:542-777](file://crates/qms-api/src/routes/sync.rs#L542-L777)
- [sync.rs:910-971](file://crates/qms-api/src/routes/sync.rs#L910-L971)
- [contract.rs:455-470](file://crates/qms-api/src/routes/contract.rs#L455-L470)

**章节来源**
- [sync.rs:542-971](file://crates/qms-api/src/routes/sync.rs#L542-L971)
- [contract.rs:155-185](file://crates/qms-api/src/routes/contract.rs#L155-L185)
- [contract.rs:455-470](file://crates/qms-api/src/routes/contract.rs#L455-L470)
- [delegations.rs:212-375](file://crates/qms-api/src/routes/delegations.rs#L212-L375)
- [responsibility.rs](file://crates/qms-api/src/routes/responsibility.rs)
- [interception.rs:128-150](file://crates/qms-api/src/routes/interception.rs#L128-L150)

### 审计与 Auto-OQ API

#### GET /api/v1/audit?limit=N

列出审计记录，每条包含 `tenant_id`、`actor_kind`、`actor_id`、`action`、`category`、`entity_type`、`entity_id`、`created_at`、`payload`、`request_id`。

#### GET /api/v1/audit/verify

执行审计完整性验证，逐项检查 `golden_step`、`citation_self_test`、`idempotency_self_test`、`g3_self_test`、`signature_self_test` 是否通过。

#### GET /api/v1/auto-oq/run

执行自动化确认（Auto-OQ）流程：创建临时测试 Actor 并发出受限动作，回滚事务但不落库，仅用于判断“当前租户配置能否完成端到端确认”。

```mermaid
flowchart TD
    Start(["auto-oq/run 请求"]) --> CreateTemp["创建临时测试 Actor"]
    CreateTemp --> RunStep["依次运行 golden_step"]
    RunStep --> Citation["citation_self_test"]
    Citation --> Idem["idempotency_self_test"]
    Idem --> G3["g3_self_test"]
    G3 --> Sig["signature_self_test"]
    Sig --> Result{"全部通过?"}
    Result -->|是| Success["返回通过结果"]
    Result -->|否| Failure["返回失败项与诊断信息"]
```

**图表来源**
- [audit.rs:113-432](file://crates/qms-api/src/routes/audit.rs#L113-L432)

**章节来源**
- [audit.rs:50-112](file://crates/qms-api/src/routes/audit.rs#L50-L112)
- [audit.rs:113-432](file://crates/qms-api/src/routes/audit.rs#L113-L432)

### 附件与导出 API

#### POST /api/v1/attachments

捕获附件（Base64 证据或二进制内容）。外层中间件已将 body 上限设为 8 MiB，此路由额外移除了默认的 2 MiB 限制以便容纳 Base64 证据。

#### GET /api/v1/attachments

按 `?object_type=..&object_id=..` 过滤列出附件。

#### GET /api/v1/attachments/{id}

查询附件元信息。

#### GET /api/v1/attachments/{id}/content

下载附件原始内容。

#### GET /api/v1/exports?object_type=..&limit=N

按对象类型导出数据集，并通过 `carry_evidence` 补齐证据引用，便于离线审查。

**章节来源**
- [attachments.rs:98-309](file://crates/qms-api/src/routes/attachments.rs#L98-L309)
- [exports.rs:151-190](file://crates/qms-api/src/routes/exports.rs#L151-L190)

### Outbox 与控制命令 API

#### GET /api/v1/outbox?limit=N

列出不确定投递的消息（pending / delivering / delivered / dead_letter）。

#### POST /api/v1/outbox/{id}/replay

重放某条出队消息。

#### POST /api/v1/outbox/{id}/delivery-attempt

上报一次投递尝试结果（成功/失败/重试间隔）。

这些端点共同构成事件发布—投递—重试的控制面，保证下游消费者最终可送达。

**章节来源**
- [outbox.rs:81-230](file://crates/qms-api/src/routes/outbox.rs#L81-L230)

### 验收门禁与交付包 API

#### POST /api/v1/acceptance/rounds

记录一轮验收轮次（acceptance round）。

#### GET /api/v1/acceptance/gates

列出当前存在的验收门（acceptance gates）及其通过情况。

#### GET /api/v1/delivery/package

拉取“交付包”——聚合已知源、测试证据、开放缺陷、reconciliation 与 SOP 运行结果，供出口决策。

**章节来源**
- [acceptance.rs](file://crates/qms-api/src/routes/acceptance.rs)
- [delivery.rs:271-272](file://crates/qms-api/src/routes/delivery.rs#L271-L272)

### 站点范围与平台 API

#### POST /api/v1/actors/{id}/site-scope

为指定 Actor 设置站点范围（`site_scope`），空值表示覆盖整个租户。

#### GET /api/v1/contracts/objects/{name}

查询已注册的对象契约（名称、版本、工作流状态、初始状态、状态迁移、必填字段、traits、schema）。

#### GET /api/v1/documents / GET /api/v1/documents/{id}

列出/查看受控文档（controlled documents）。

#### GET /api/v1/openapi.json

直接返回 OpenAPI JSON 文档，由 `openapi_document` 处理。

**章节来源**
- [platform.rs:79-166](file://crates/qms-api/src/routes/platform.rs#L79-L166)
- [routes/mod.rs:1-30](file://crates/qms-api/src/routes/mod.rs#L1-L30)

### 其他资源端点速查

| 方法 | URL | 说明 |
|---|---|---|
| `POST` | `/api/v1/source-records` | 写入源记录 |
| `GET` | `/api/v1/source-records` | 列出源记录 |
| `GET` | `/api/v1/source-records/{id}` | 源记录详情 |
| `POST` | `/api/v1/source-records/{id}/corrections` | 提交更正 |
| `POST` | `/api/v1/source-records/{id}/deletions` | 提交删除 |
| `GET` | `/api/v1/source-ingest-failures` | 列出摄入失败 |
| `POST` | `/api/v1/source-ingest-failures/{id}/replay` | 重放失败 |
| `POST` | `/api/v1/containment-actions` | 创建围堵行动 |
| `GET` | `/api/v1/containment-actions` | 列出围堵行动 |
| `POST` | `/api/v1/containment-actions/{id}/source-ack` | 源系统确认 |
| `POST` | `/api/v1/containment-actions/{id}/manual-fallback` | 手工降级 |
| `GET` | `/api/v1/qualification/blocks` | 本用户的资格阻挡 |
| `GET` | `/api/v1/genealogy/lots` | 登记批次 |
| `POST` | `/api/v1/genealogy/edges` | 登记边 |
| `GET` | `/api/v1/genealogy/trace-back` | 向上追溯 |
| `GET` | `/api/v1/genealogy/trace-forward` | 向下追溯 |
| `GET` | `/api/v1/act-as-delegation` | 列出可用的委派引用 |

**章节来源**
- [lib.rs:44-160](file://crates/qms-api/src/lib.rs#L44-L160)

## 鉴权与请求头传递方式

### 三种令牌

| 令牌来源 | 配置字段 | Actor kind | via |
|---|---|---|---|
| Agent Token | `agent_token` + `agent_actor_id` + `agent_tenant_id` | `AGENT` | `"AGENT_TOKEN"` |
| Source Token | `source_token` + `source_actor_id` + `source_tenant_id` | `SYSTEM` | `"SOURCE_TOKEN"` |
| Source Token B | `source_b_token` + `source_b_actor_id` + `source_b_tenant_id` | `SYSTEM` | `"SOURCE_B_TOKEN"` |
| 人类会话 | 登录后的 `token` | 由 `sessions.actor_id` 解析 | `"SESSION"` |

生产模式下 `allow_seeded_demo = false` 时，上述前四种固定令牌都会返回 `DEMO_CREDENTIAL_REJECTED`。

### 关于 X-Actor-ID 与 X-Tenant-ID

**这两个头绝不能由调用方传入。** 鉴权中间件会在认证通过后逐一检查请求头：

- 如果请求中包含 `x-tenant-id` 或 `x-actor-id`，会立即写入安全审计 `SECURITY_CALLER_CONTROLLED_IDENTITY_REJECTED`，并返回 `CALLER_CONTROLLED_IDENTITY_REJECTED`（400 Bad Request）。
- 原因说明：租户与 Actor 身份必须由服务器侧上下文唯一决定，以防上游代理伪造多租户隔离边界。

### Act-As 委派传递

| 头 | 含义 |
|---|---|
| `X-Act-As` | 委派记录 UUID（服务端已存储的委派引用，不是身份断言） |

中间件会解析该 UUID 并通过 `load_delegation` 加载委派；解析失败或找不到时会记录 `SECURITY_DELEGATION_REJECTED` 并返回 `INVALID_DELEGATION_REFERENCE`。委派在每次 `authorize_action` 处都会被 Kernel 二次检查。

```mermaid
flowchart LR
    Call(["调用方请求"]) --> Header["携带 X-Act-As"]
    Header --> Mws["中间件解析 UUID"]
    Mws --> Load["load_delegation(tenant_id, id)"]
    Load --> Found{"找到委派?"}
    Found -->|否| Reject["INVALID_DELEGATION_REFERENCE"]
    Found -->|是| Inject["注入 ActAsDelegation"]
    Inject --> Gate["authorize_action 二次校验"]
    Gate --> Allowed{"允许?"}
    Allowed -->|否| Denial["DENIAL 错误"]
    Allowed -->|是| Handler["执行业务处理器"]
```

**图表来源**
- [middleware.rs:160-200](file://crates/qms-api/src/middleware.rs#L160-L200)
- [delegations.rs:202-211](file://crates/qms-api/src/routes/delegations.rs#L202-L211)

**章节来源**
- [auth.rs:170-330](file://crates/qms-api/src/auth.rs#L170-L330)
- [middleware.rs:100-200](file://crates/qms-api/src/middleware.rs#L100-L200)

## 错误码与限流提示

所有错误遵循统一信封：`{"code","message","details","request_id"}`，`request_id` 由最外层 `request_id_middleware` 注入。

| 错误代码 | HTTP 状态 | 含义 |
|---|---|---|
| `INVALID_JSON` | 400 | 请求体不是合法 JSON |
| `NOT_FOUND` | 404 | 记录不存在 |
| `METHOD_NOT_ALLOWED` | 405 | 使用了不支持的方法 |
| `PAYLOAD_TOO_LARGE` | 413 | 请求体超过 8 MiB |
| `UNSUPPORTED_MEDIA_TYPE` | 415 | 媒体类型不受支持 |
| `BAD_REQUEST` | 400 | 通用非法请求 |
| `UNAUTHENTICATED` | 401 | 缺少 bearer token、会话无效/过期、固定 Actor 不存在 |
| `ACTOR_INACTIVE` | 401/403 | Actor 未激活 |
| `DEMO_CREDENTIAL_REJECTED` | 401 | 生产模式使用 seeded demo 凭据 |
| `CALLER_CONTROLLED_IDENTITY_REJECTED` | 400 | 调用了 `X-Actor-ID` / `X-Tenant-ID` |
| `INVALID_DELEGATION_REFERENCE` | 400 | `X-Act-As` 不是合法 UUID 或未找到委派 |
| `FORBIDDEN` | 403 | 授权不足（非 Agent 高风险提示场景） |
| `VALIDATION_FAILED` | 422 | 字段校验失败 |
| `PRECONDITION_REQUIRED` | 412 | 缺少 `If-Match` 或签名前置不满足 |
| `CONFLICT` | 409 | 版本冲突、转移守卫失败、资格阻塞等 |
| `INTERNAL_ERROR` | 500 | 内部错误 |
| `DATABASE_ERROR` | 500 | SQL 错误，`details` 中含 `sqlstate` 与 `constraint` |

### 限流与体积限制

- 全局请求体限制：**8 MiB**（`MAX_BODY`），超出返回 `PAYLOAD_TOO_LARGE`。
- 附件端点特意通过 `.layer(DefaultBodyLimit::disable())` 关闭了默认 2 MiB 限制，以容纳 Base64 证据。
- 列表端点统一使用 `?limit=N`，默认 50、最大 500。
- 认证端点无显式速率限制；在生产部署时应于网关层补充速率限制与重试退避。

**章节来源**
- [error.rs:1-121](file://crates/qms-api/src/error.rs#L1-L121)
- [middleware.rs:14-100](file://crates/qms-api/src/middleware.rs#L14-L100)
- [lib.rs:140-150](file://crates/qms-api/src/lib.rs#L140-L150)

## 依赖关系分析

```mermaid
graph TB
    Routes["routes/*.rs"] --> Kernel["qms-kernel 领域逻辑"]
    Routes --> DB["PostgreSQL"]
    Routes --> Auth["auth.resolve_token"]
    Routes --> MW["middleware"]
    MW --> Kernel
    MW --> DB
    Auth --> DB
    Kernel --> Canonical["canonical digest / sm3_hex"]
    Kernel --> FSM["fsm.transition"]
    Kernel --> Closure["closure assessment"]
    Kernel --> Signature["signature"]
    Kernel --> Workflow["workflow"]
```

- **耦合与内聚**：每个路由模块只关注一个业务域；对象与工作流逻辑下沉至 `qms-kernel`（`fsm`、`workflow`、`gate`、`closure`、`signature`），保持 HTTP 层的薄封装。
- **循环依赖**：通过 `AuthorizeExt` trait 与 `denial_error` 函数将授权副作用（安全审计）收敛在 `routes/mod.rs`，避免 handler 直接依赖审计写入。
- **外部依赖**：SQL 查询集中在路由与 `db` 模块；认证令牌比对发生在内存中（配置常量），仅在会话路径访问数据库。

**章节来源**
- [routes/mod.rs:44-200](file://crates/qms-api/src/routes/mod.rs#L44-L200)
- [lib.rs:1-40](file://crates/qms-api/src/lib.rs#L1-L40)

## 性能考量

- **事务粒度**：每个受保护请求打开一个 `begin_tenant` 事务，确保租户隔离与一致性；错误分支会显式 `rollback` 以避免游标泄漏。
- **闭包评估的代价**：`closure_assessment` 会逐条加载关联源记录最新版本，因此在事件列表中会对每条记录做一次闭包评估。`GET /events` 建议配合 `?limit` 分批拉取。
- **证据快照**：电子签名会一次性写入主事件快照及所有关联源记录版本快照，属于写放大操作，但保证了签名时刻的不变性。
- **Outbox 批处理**：状态变更/签名完成后写入 outbox，由独立 worker 进程消费，避免同步 I/O 阻塞请求链路。
- **OpenAPI 文档**：`/api/v1/openapi.json` 按需计算，建议在网关层启用缓存。
- **建议**：在负载均衡/网关层开启连接池与限流；对高频只读接口加 Redis 层缓存；监控 `request_id` 追踪耗时最长的 SQL。

## 故障排查指南

| 现象 | 排查步骤 |
|---|---|
| 所有受保护接口返回 `UNAUTHENTICATED` | 确认 `Authorization: Bearer <token>` 格式正确；确认 token 未过期；检查 `expire_at` 是否晚于当前时间 |
| 返回 `DEMO_CREDENTIAL_REJECTED` | 生产环境 `allow_seeded_demo` 必须为 `false`；改用真实 Agent/Source Token 或会话 |
| 返回 `CALLER_CONTROLLED_IDENTITY_REJECTED` | 请求中误传了 `X-Actor-ID` 或 `X-Tenant-ID`，应移除 |
| 返回 `INVALID_DELEGATION_REFERENCE` | 检查 `X-Act-As` 是否为合法的 UUID，且该委派仍有效 |
| 返回列表为空 | 先调用 `GET /objects/{type}` 确认对象契约已注册；再确认 `source_systems` 绑定是否正确 |
| 闭环无法关闭 | 调用 `GET /events/{id}` 查看 `closure_assessment.blockers`；针对缺失测试、CAPA 无效、来源不同步等逐项处理 |
| 电子签名失败 `SIGNATURE_PASSWORD_INVALID` | 调用方未提供 `password` 或密码不正确；注意 `verify_actor_password` 走的是 `auth_credentials.password_hash` |
| 版本冲突 `VERSION_CONFLICT` | `PATCH` 时必须携带正确的 `If-Match`，可从上一次响应中读取 `version` |
| 幂等性未生效 | 确认上游系统重复发送的请求具备相同的 `(method, path, body)` 指纹，参考 `fingerprint` 实现 |

**章节来源**
- [auth.rs:230-330](file://crates/qms-api/src/auth.rs#L230-L330)
- [events.rs:1103-1200](file://crates/qms-api/src/routes/events.rs#L1103-L1200)
- [middleware.rs:100-200](file://crates/qms-api/src/middleware.rs#L100-L200)

## 结论

OMNI-QMS 的 REST 端点体系围绕“租户隔离 + 网关授权 + 可审计”的设计原则构建。所有关键行为（事件过渡、电子签名、委派使用、Agent 拒绝）都会写入审计记录，并提供 dry_run 预检与 OpenAPI 全量描述。集成方应优先使用 `/api/v1/auth/login` 获取会话令牌（人类用户）或从环境变量注入 Agent/Source Token，并通过 `X-Act-As` 传递委派引用，切勿传递 `X-Actor-ID` / `X-Tenant-ID`。在网关层补充限流后，这套 API 即可作为稳定、可观测的质量体系对接面。