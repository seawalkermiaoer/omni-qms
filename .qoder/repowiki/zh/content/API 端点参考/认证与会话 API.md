# 认证与会话 API

<cite>
**本文档引用的文件**
- [auth.rs](file://crates/qms-api/src/auth.rs)
- [platform.rs](file://crates/qms-api/src/routes/platform.rs)
- [lib.rs](file://crates/qms-api/src/lib.rs)
- [middleware.rs](file://crates/qms-api/src/middleware.rs)
- [config.rs](file://crates/qms-api/src/config.rs)
- [routes/mod.rs](file://crates/qms-api/src/routes/mod.rs)
- [qms.ts](file://apps/web/src/shared/api/qms.ts)
- [schemas.ts](file://apps/web/src/shared/api/schemas.ts)
- [client.ts](file://apps/web/src/shared/api/client.ts)
- [session.tsx](file://apps/web/src/shared/auth/session.tsx)
- [LoginForm.tsx](file://apps/web/src/features/auth/LoginForm.tsx)
- [api.ts](file://apps/web/e2e/support/api.ts)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖分析](#依赖分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介

OMNI-QMS 提供一组用于身份认证的 REST API，覆盖“人类用户登录”和“代理/源系统 token 直连”两种身份模型。本接口文档聚焦以下两条路径：

| HTTP 方法 | 路径 | 用途 |
| --- | --- | --- |
| `POST` | `/api/v1/auth/login` | 用邮箱 + 密码换取会话令牌（token），并返回当前 actor 与 tenant |
| `GET` | `/api/v1/auth/me` | 读取当前已认证会话的身份上下文 |

后端使用 Rust + Axum 实现，鉴权逻辑集中在 `auth.rs` 中的 `resolve_token` / `login` 函数；前端 React 应用通过 TanStack Query + `SessionProvider` 获取 `/auth/me` 并维护会话状态。值得注意的是：**Actor ID 与 Tenant ID 不来自调用方传入的头部，而是由服务端在鉴权阶段解析获得**，这是整个认证设计的核心安全假设。

## 项目结构

认证相关代码按“API 层 — 鉴权层 — 中间件层 — 配置层”分层组织：

```mermaid
graph TB
    subgraph "前端"
        LOGIN_FORM["LoginForm<br/>表单校验"]
        QMS_API["QmsApi<br/>qms.ts"]
        CLIENT["ApiClient<br/>client.ts"]
        SESSION["SessionProvider<br/>session.tsx"]
    end

    subgraph "HTTP 路由层"
        ROUTER["build_router<br/>lib.rs"]
        PLATFORM["平台端点<br/>routes/platform.rs"]
    end

    subgraph "鉴权与中间件"
        AUTH_MW["auth_middleware<br/>middleware.rs"]
        AUTH_RS["auth::resolve_token / login<br/>auth.rs"]
    end

    subgraph "配置"
        CONFIG["AppConfig<br/>config.rs"]
    end

    LOGIN_FORM --> QMS_API
    QMS_API --> CLIENT
    SESSION --> QMS_API
    ROUTER --> PLATFORM
    PLATFORM --> AUTH_RS
    ROUTER --> AUTH_MW
    AUTH_MW --> AUTH_RS
    AUTH_RS --> CONFIG
```

**图表来源**
- [lib.rs:33-43](file://crates/qms-api/src/lib.rs#L33-L43)
- [platform.rs:47-70](file://crates/qms-api/src/routes/platform.rs#L47-L70)
- [auth.rs:155-330](file://crates/qms-api/src/auth.rs#L155-L330)
- [middleware.rs:72-140](file://crates/qms-api/src/middleware.rs#L72-L140)
- [config.rs:120-165](file://crates/qms-api/src/config.rs#L120-L165)

**章节来源**
- [lib.rs:33-43](file://crates/qms-api/src/lib.rs#L33-L43)
- [platform.rs:47-70](file://crates/qms-api/src/routes/platform.rs#L47-L70)

## 核心组件

### AuthContext：请求级身份上下文

服务端把一次请求对应的身份封装为 `AuthContext`，其中包含 actor、tenant_id、可选的 session_id、via 标识（`SESSION` / `AGENT_TOKEN` / `SOURCE_TOKEN` / `SOURCE_B_TOKEN`）以及 site_scope。所有业务路由均通过 `ReqCtx` 间接访问该上下文。

```mermaid
classDiagram
    class AuthContext {
        +Actor actor
        +Uuid tenant_id
        +Option~Uuid~ session_id
        +&static str via
        +Vec~String~ site_scope
        +actor() Actor
    }

    class LoginOutcome {
        +String token
        +DateTime expires_at
        +Actor actor
        +Uuid session_id
    }

    class ReqCtx {
        +AuthContext auth
        +Option~Uuid~ request_id
        +Option~ActAsDelegation~ act_as
        +actor() Actor
        +actor_id() Uuid
        +actor_kind() str
        +tenant_id() Uuid
    }

    class ClientRequest {
        +String idempotencyKey
        +String ifMatch
        +schema ZodType
    }

    AuthContext --> ReqCtx : "被包装进"
    ReqCtx --> AuthContext : "持有引用"
    LoginOutcome --> Actor : "携带"
    ClientRequest ..> AuthContext : "通过 Bearer token 触发"
```

**图表来源**
- [auth.rs:20-50](file://crates/qms-api/src/auth.rs#L20-L50)
- [auth.rs:250-330](file://crates/qms-api/src/auth.rs#L250-L330)
- [routes/mod.rs:36-90](file://crates/qms-api/src/routes/mod.rs#L36-L90)
- [client.ts:28-60](file://apps/web/src/shared/api/client.ts#L28-L60)

### Agent Token 与 Source Token 的差异

`resolve_token` 依次尝试三种匹配顺序：**Agent Token → Source Token → Source B Token → 人类会话 token**。Agent Token 对应 `IdentityKind::Agent`，Source Token 对应 `IdentityKind::System`。两者都必须在环境变量中同时提供 `*_TOKEN`、`*_ACTOR_ID`、`*_TENANT_ID` 三个值才能生效，否则会跳过该分支继续尝试下一个分支。

| 对比项 | Agent Token | Source Token |
| --- | --- | --- |
| 环境变量 | `QMS_AGENT_TOKEN`、`QMS_AGENT_ACTOR_ID`、`QMS_AGENT_TENANT_ID` | `QMS_SOURCE_TOKEN`、`QMS_SOURCE_ACTOR_ID`、`QMS_SOURCE_TENANT_ID` |
| 身份类型（kind） | `AGENT` | `SYSTEM` |
| via 字段取值 | `AGENT_TOKEN` | `SOURCE_TOKEN` |
| 典型用途 | 人工操作流中的“代理身份”，可参与委托授权链 | 外部源系统连接器，只允许白名单内的 source_system |
| 生产模式默认 | 未配置时为 None，等价禁用 | 未配置时为 None，等价禁用 |

此外还提供第二套 `source_b_*` 配置，用于让一个连接器绑定到另一套固定 actor/tenant，实现多租户隔离。

**章节来源**
- [auth.rs:155-215](file://crates/qms-api/src/auth.rs#L155-L215)
- [config.rs:70-85](file://crates/qms-api/src/config.rs#L70-L85)
- [config.rs:150-165](file://crates/qms-api/src/config.rs#L150-L165)

### POST /api/v1/auth/login

请求体 schema：

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `email` | string | 是 | 邮箱，由后端调用 `qms_login_lookup(email)` 查找行 |
| `password` | string | 是 | 明文密码，后端用 Argon2id 比对存储哈希 |

前端在调用前先用 Zod 做本地校验（`loginSchema`：`email` 需为合法邮箱，`password` 最少 8 字符），失败则直接报错而不发起网络请求。

成功响应（HTTP 200）：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `token` | string | 不透明会话令牌，原始值永不落库，落库的是其 SM3 摘要 |
| `token_type` | string | 固定为 `"opaque"` |
| `expires_at` | string | ISO-8601 / RFC3339 时间戳 |
| `actor.id` | string | actor 全局唯一 UUID |
| `actor.tenant_id` | string | 所属租户 UUID |
| `actor.kind` | string | `HUMAN` / `AGENT` / `SYSTEM` |
| `actor.display_name` | string | 显示名 |
| `actor.roles` | array<string> | 角色列表，默认空数组 |
| `actor.max_gate` | string | 最高门限值 |
| `actor.allowed_source_systems` | array<string> | 允许的源系统白名单 |
| `tenant_id` | string | 同 `actor.tenant_id`，作为顶层快速访问 |

失败时统一返回错误信封（见下文“鉴权失败状态码”）。

**章节来源**
- [platform.rs:47-67](file://crates/qms-api/src/routes/platform.rs#L47-L67)
- [auth.rs:250-330](file://crates/qms-api/src/auth.rs#L250-L330)
- [LoginForm.tsx:6-14](file://apps/web/src/features/auth/LoginForm.tsx#L6-L14)

### GET /api/v1/auth/me

该接口无请求体，也无需幂等头。服务端直接从 `AuthContext` 读取已解析好的身份上下文，并返回如下 JSON：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `actor.id` | string | actor UUID |
| `actor.tenant_id` | string | 租户 UUID |
| `actor.kind` | string | `HUMAN` / `AGENT` / `SYSTEM` |
| `actor.display_name` | string | 显示名 |
| `actor.roles` | array<string> | 角色列表 |
| `actor.max_gate` | string | 最高门限 |
| `actor.allowed_source_systems` | array<string> | 允许源系统白名单 |
| `tenant_id` | string | 当前租户 UUID |
| `authenticated_via` | string | `SESSION` / `AGENT_TOKEN` / `SOURCE_TOKEN` / `SOURCE_B_TOKEN` |
| `session_id` | string \| null | 仅人类会话时非空，Agent/Source token 始终为 null |

由于该接口属于只读查询且已通过中间层完成鉴权，因此不需要 `Idempotency-Key` 与 `If-Match` 头。

**章节来源**
- [platform.rs:68-77](file://crates/qms-api/src/routes/platform.rs#L68-L77)

## 架构总览

下面是一次完整的“人类用户登录 → 拉取 me → 刷新会话”的调用时序。

```mermaid
sequenceDiagram
    participant User as "浏览器用户"
    participant FORM as "LoginForm"
    participant API as "QmsApi.login"
    participant CLIENT as "ApiClient"
    participant MIDDLEWARE as "auth_middleware"
    participant HANDLER as "login_handler"
    participant AUTH as "auth.login"
    participant DB as "PostgreSQL"

    User->>FORM: 提交 email/password
    FORM->>FORM: 校验 z.string().email + min(8)
    FORM->>API: login(credentials)
    API->>CLIENT: request('/api/v1/auth/login', POST)
    CLIENT->>MIDDLEWARE: Bearer token 为空 -> 直接放行
    MIDDLEWARE->>HANDLER: 调用 platform::login_handler
    HANDLER->>AUTH: login(state, email, password)
    AUTH->>DB: SELECT * FROM qms_login_lookup(email)
    DB-->>AUTH: 行数据 (含 password_hash, active, is_demo)
    AUTH->>AUTH: verify_password(Argon2id)
    AUTH->>AUTH: generate_session_token + hash_token(SM3)
    AUTH->>DB: INSERT INTO sessions (...)
    AUTH->>DB: append_audit(SESSION_CREATED)
    DB-->>AUTH: 写入完成
    AUTH-->>HANDLER: LoginOutcome(token, expires_at, actor, session_id)
    HANDLER-->>CLIENT: 200 + {token, token_type, expires_at, actor, tenant_id}
    CLIENT-->>API: 经 zod 校验后返回
    API-->>FORM: resolve
    FORM->>API: 下次请求自动带上 Authorization: Bearer <token>
```

**图表来源**
- [platform.rs:47-67](file://crates/qms-api/src/routes/platform.rs#L47-L67)
- [auth.rs:250-330](file://crates/qms-api/src/auth.rs#L250-L330)
- [client.ts:39-82](file://apps/web/src/shared/api/client.ts#L39-L82)

### X-Actor-ID / X-Tenant-ID 的生成与传递方式

这是一个需要特别强调的安全点：**这两个头部不是由调用方生成的，也不应由调用方传入。**

`auth_middleware` 会显式检查请求中是否包含 `x-tenant-id` 或 `x-actor-id` 任一头部。如果存在，请求会被立即拒绝，返回错误码 `CALLER_CONTROLLED_IDENTITY_REJECTED`（HTTP 400），并把该次访问记录为安全审计条目 `SECURITY_CALLER_CONTROLLED_IDENTITY_REJECTED`。正确的做法是：

1. 对 `POST /api/v1/auth/login` 不调用方自带任何 token 即可直接走公开路径（`is_public_path` 判定包含该路径），服务端依据 body 生成 token；
2. 对其他受保护接口，客户端通过 `Authorization: Bearer <token>` 传递 **仅自己持有** 的 bearer token；
3. 服务端解析出 token 后构造 `AuthContext.actor` 与 `AuthContext.tenant_id`，交由后续处理函数使用。

因此，“X-Actor-ID / X-Tenant-ID”在服务端侧表现为 `AuthContext` 上的两个字段，而非 HTTP 头——它们从不暴露给上游调用者。

**章节来源**
- [middleware.rs:140-175](file://crates/qms-api/src/middleware.rs#L140-L175)

### Session TTL 与刷新语义

会话生命周期由 `QMS_SESSION_TTL_SECONDS` 环境变量控制，默认值 3600 秒（1 小时），且必须大于 0，否则回退到默认值。每次登录成功后都会写入新的 `sessions` 记录，其中 `issued_at = now()`、`expires_at = now() + session_ttl_seconds`，并且 `token_hash` 为 SM3 摘要。

会话过期判定在 `resolve_token` 中进行：先调用 `qms_session_resolve($1)` 得到行，若 `expires_at <= now()` 则返回 `UNAUTHENTICATED`（消息为 “the session has expired”）；若 `active == false` 则返回 `ACTOR_INACTIVE`；若 `is_demo` 为真且 `allow_seeded_demo` 为假，则返回 `DEMO_CREDENTIAL_REJECTED`。

**刷新语义**：当旧会话已过期时，服务端的 `qms_session_resolve` 不再返回该行，因此再次请求会走到 `UNAUTHENTICATED` 分支。前端 `SessionProvider` 捕获该异常后，会把 localStorage 中的 token 删除并回退到 `anonymous` 状态，从而进入“重新登录”流程——这正是“刷新/失效后回退”的实现方式。

对于 Agent/Source token，不存在数据库会话记录，`session_id` 始终为 `None`，`via` 为 `AGENT_TOKEN` / `SOURCE_TOKEN` / `SOURCE_B_TOKEN`。这类 token 的有效期取决于环境变量是否在进程内保留。

```mermaid
flowchart TD
    START(["调用 GET /api/v1/auth/me"]) --> MW["auth_middleware 解析 Authorization"]
    MW --> TOKENOK{"Bearer token 存在?"}
    TOKENOK -->|否| REJ1["401 UNAUTHENTICATED<br/>a bearer token is required"]
    TOKENOK -->|是| RESOLVE["resolve_token 尝试三类 token"]
    RESOLVE --> AGENT{"匹配 agent_token?"}
    AGENT -->|是| LOAD1["load_fixed_actor(IdentityKind::Agent)"]
    AGENT -->|否| SOURCE{"匹配 source_token/source_b_token?"}
    SOURCE -->|是| LOAD2["load_fixed_actor(IdentityKind::System)"]
    SOURCE -->|否| HASH["hash_token = SM3(token)"]
    HASH --> QUERY["SELECT * FROM qms_session_resolve(hash)"]
    QUERY --> FOUND{"找到行?"}
    FOUND -->|否| REJ2["401 UNAUTHENTICATED<br/>the session token is not valid"]
    FOUND -->|是| EXPIRED{"expires_at <= now()?"}
    EXPIRED -->|是| REJ2B["401 UNAUTHENTICATED<br/>the session has expired"]
    EXPIRED -->|否| ACTIVE{"active == true?"}
    ACTIVE -->|否| REJ3["401 ACTOR_INACTIVE<br/>the actor is not active"]
    ACTIVE -->|是| DEMO{"is_demo && !allow_seeded_demo?"}
    DEMO -->|是| REJ4["401 DEMO_CREDENTIAL_REJECTED"]
    DEMO -->|否| BUILD["build_actor + 构建 AuthContext(via=SESSION)"]
    LOAD1 --> VIAA{"allow_seeded_demo?"}
    VIAA -->|否| REJ5["401 DEMO_CREDENTIAL_REJECTED"]
    VIAA -->|是| RETURN["返回 200 + /me 响应"]
    LOAD2 --> RETURN
    BUILD --> RETURN
```

**图表来源**
- [auth.rs:155-250](file://crates/qms-api/src/auth.rs#L155-L250)
- [middleware.rs:72-140](file://crates/qms-api/src/middleware.rs#L72-L140)

## 详细组件分析

### 鉴权失败返回的 HTTP 状态码

| 错误码 | HTTP 状态码 | 触发场景 | 说明 |
| --- | --- | --- | --- |
| `UNAUTHENTICATED` | 401 | 缺少 bearer token / token 无效 / token 过期 / 身份类型不符 | 最常见，由 `ApiError::unauthorized` 产生 |
| `ACTOR_INACTIVE` | 401 | actor 的 `active` 为 false | 既可能发生在 session token，也可能发生在固定 actor |
| `DEMO_CREDENTIAL_REJECTED` | 401 | `allow_seeded_demo == false` 时使用了 seeded demo token | 生产环境默认 `false` |
| `INVALID_CREDENTIALS` | 401 | 邮箱或密码不匹配 | 人类登录失败 |
| `SIGNATURE_PASSWORD_INVALID` | 401 | 电子签名环节密码校验失败 | 仅签名接口 |
| `CALLER_CONTROLLED_IDENTITY_REJECTED` | 400 | 请求带上了 `x-tenant-id` 或 `x-actor-id` | 服务端强制拦截，视为安全事件 |
| `OBJECT_CONTRACT_NOT_FOUND` / `DOCUMENT_NOT_FOUND` | 404 | 资源不存在 | 路由业务错误 |

全部错误响应都会被外层 `request_id_middleware` 规范化为统一的信封格式：`{code, message, details?, request_id}`，并在失败响应上注入 `x-request-id` 头。

**章节来源**
- [middleware.rs:39-110](file://crates/qms-api/src/middleware.rs#L39-L110)
- [routes/mod.rs:93-110](file://crates/qms-api/src/routes/mod.rs#L93-L110)

### 最小可用的 curl 示例

以下为最小可用的调用形式（请替换为实际服务器地址与 token）。注意 `/auth/login` 不传 `Authorization` 头即可直接访问。

```bash
# 1) 人类登录
curl -i -X POST http://localhost:8080/api/v1/auth/login \
  -H 'Content-Type: application/json' \
  -d '{"email":"demo@example.com","password":"password123"}'
```

```bash
# 2) 读取当前会话
curl -i http://localhost:8080/api/v1/auth/me \
  -H 'Authorization: Bearer <你的token>'
```

```bash
# 3) 其他受保护接口（同样只传 Bearer token）
curl -i http://localhost:8080/api/v1/objects \
  -H 'Authorization: Bearer <你的token>'
```

### 前端通过 TanStack Query + SessionProvider 获取 /auth/me 的用法

前端的数据流可以拆分为四段：

1. **`LoginForm`**：用 Zod 校验 `email` / `password`，把数据交给 `onSubmit`。
2. **`createQmsApi`**：把 `client.request('/api/v1/auth/login', ...)` 与 `client.request('/api/v1/auth/me', ...)` 分别包装成 `QmsApi.login` 与 `QmsApi.me`，并把 zod schema（`loginResponseSchema` / `meResponseSchema`）绑定为契约。
3. **`ApiClient.request`**：从 `getToken()` 取出 token 并设置 `Authorization: Bearer`；如果提供了 `idempotencyKey` / `ifMatch` 会设置对应头；失败时抛出 `ApiError`，携带 `status`、`code`、`requestId`、`details`。
4. **`SessionProvider`**：组件挂载时若 storage 中存在 token，则状态置为 `restoring` 并调用 `api.me()`；成功则保存 `actor` 并将状态置为 `authenticated`；失败则清空 storage 并重置为 `anonymous`。`login()` 会把返回的 token 写入 storage 并同步 state。

```mermaid
stateDiagram-v2
    [*] --> anonymous : "storage 无 token"
    anonymous --> restoring : "发现 token 并存入 storage"
    restoring --> authenticated : "api.me() 成功"
    restoring --> anonymous : "api.me() 抛错"
    authenticated --> anonymous : "logout()"
    authenticated --> restored : "token 变化/组件重渲染"
    restored --> authenticated : "me 校验通过"
    restored --> anonymous : "me 校验失败"
```

[该图为会话状态的概念流程图，不映射到单一源码文件]

**章节来源**
- [qms.ts:1-31](file://apps/web/src/shared/api/qms.ts#L1-L31)
- [schemas.ts:1-24](file://apps/web/src/shared/api/schemas.ts#L1-L24)
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)
- [session.tsx:1-98](file://apps/web/src/shared/auth/session.tsx#L1-L98)

### 为什么该接口无需 ID 幂等头

`/api/v1/auth/me` 是纯只读查询，重复执行不会产生任何副作用；而幂等头的意义在于“保证同一意图被准确重试一次”，它只对**写操作**有意义。因此：

- `client.ts` 中的 `ApiError` 并未消费 `Idempotency-Key` / `If-Match` 之外的任何行为；
- 只有非 GET 请求时，测试辅助函数才会自动生成 `Idempotency-Key`；
- 鉴权中间件也不对 `/auth/me` 做任何额外的幂等检查。

所以 `/auth/me` 天然幂等，调用方不应为其附加幂等头。

**章节来源**
- [client.ts:28-60](file://apps/web/src/shared/api/client.ts#L28-L60)
- [api.ts:69-100](file://apps/web/e2e/support/api.ts#L69-L100)

## 依赖分析

```mermaid
graph LR
    LIB["lib.rs<br/>build_router"] --> PLATFORM["routes/platform.rs"]
    LIB --> MID["middleware.rs"]
    PLATFORM --> AUTHRS["auth.rs"]
    MID --> AUTHRS
    AUTHRS --> CONFIG["config.rs"]
    FRONT["frontend/qms.ts"] --> SCHEMAS["schemas.ts"]
    FRONT --> CLIENT["client.ts"]
    FRONT --> SESSION["session.tsx"]
    CLIENT --> FORM["features/auth/LoginForm.tsx"]
```

**图表来源**
- [lib.rs:33-43](file://crates/qms-api/src/lib.rs#L33-L43)
- [platform.rs:47-70](file://crates/qms-api/src/routes/platform.rs#L47-L70)
- [auth.rs:155-330](file://crates/qms-api/src/auth.rs#L155-L330)
- [qms.ts:1-31](file://apps/web/src/shared/api/qms.ts#L1-L31)

### 组件耦合度

- `platform.rs` 仅依赖 `routes/*` 共享工具（`parse_body`、`req_str`、`ReqCtx`）与 `auth` 模块，耦合面极窄。
- `auth.rs` 依赖 `db`（`append_audit`、`begin_tenant`）、`error`、`state`、`qms_kernel::canonical` 与 `qms_kernel::gate`。
- `middleware.rs` 是“最外层”，承担 request_id、鉴权、身份头部拦截、Act-As 委托校验四件事，是唯一知道 `AuthContext` 如何被注入扩展对象的模块。
- 前端 `client.ts` 与 `schemas.ts` 之间通过 Zod 形成强契约；`session.tsx` 仅依赖 `QmsApi` 抽象，不感知底层 URL。

**章节来源**
- [routes/mod.rs:36-90](file://crates/qms-api/src/routes/mod.rs#L36-L90)
- [middleware.rs:1-30](file://crates/qms-api/src/middleware.rs#L1-L30)
- [client.ts:1-30](file://apps/web/src/shared/api/client.ts#L1-L30)

## 性能考量

- `resolve_token` 在命中 Agent/Source token 分支时只做内存比较与一次数据库查询（`load_fixed_actor` 内部使用 `begin_tenant` 事务）；
- 人类会话分支会在 `qms_session_resolve` 数据库函数中完成 token 哈希查找、过期与活跃性检查，一次性返回 actor 信息，避免了二次查表；
- 登录后写 `sessions` 表与追加审计日志在同一次事务内完成，失败不会留下半写状态；
- 会话 TTL 可通过 `QMS_SESSION_TTL_SECONDS` 调整，生产环境默认 3600 秒，可根据部署规模调大以降低重复登录频率；
- 错误响应统一包裹信封并注入 `x-request-id`，便于在网关与后端联调时定位问题；中间件限制了最大 body 为 8 MiB，避免超大请求占用内存。

## 故障排查指南

| 现象 | 可能原因 | 排查方法 |
| --- | --- | --- |
| 收到 401 `UNAUTHENTICATED`：“a bearer token is required for this endpoint” | 请求未附 `Authorization: Bearer` | 确认 `ApiClient.getToken()` 返回有效 token；检查 `SessionProvider` 是否为 `anonymous` |
| 收到 401 `UNAUTHENTICATED`：“the session token is not valid” | token 未注册或已被清除 | 重新登录；检查 `sessions` 表中是否有对应 `token_hash` |
| 收到 401 `UNAUTHENTICATED`：“the session has expired” | 超过 `QMS_SESSION_TTL_SECONDS` | 刷新页面触发 `restoring` 流程重新登录；调大 TTL |
| 收到 401 `ACTOR_INACTIVE` | actor 的 `active` 列被置为 false | 在数据库中检查 `actors.active` 字段；恢复后重新登录 |
| 收到 401 `DEMO_CREDENTIAL_REJECTED` | 使用了 seeded demo 配置，但运行在非测试环境 | 生产环境必须移除 `QMS_AGENT_TOKEN` / `QMS_SOURCE_TOKEN` 或由运维另行下发真实 token |
| 收到 400 `CALLER_CONTROLLED_IDENTITY_REJECTED` | 请求带上了 `x-tenant-id` 或 `x-actor-id` | 去掉这两个自定义头；正确做法是让服务端从 `AuthContext` 推导身份 |
| 登录一直失败 | `email` 或 `password` 不匹配 | 检查数据库 `auth_credentials` 与 `qms_login_lookup` 函数结果；确认 `allow_seeded_demo` 开关 |
| `/auth/me` 返回 `session_id: null` | 通过 Agent/Source token 接入 | 属正常行为；仅人类会话才返回会话 ID |

常见错误信封结构：

```json
{
  "code": "UNAUTHENTICATED",
  "message": "the session has expired",
  "request_id": "xxxx-xxxx-xxxx",
  "details": null
}
```

`request_id` 由外层中间件注入，可在网关与后端日志间串联一次失败的完整链路。

**章节来源**
- [middleware.rs:39-110](file://crates/qms-api/src/middleware.rs#L39-L110)
- [auth.rs:155-330](file://crates/qms-api/src/auth.rs#L155-L330)
- [session.tsx:36-72](file://apps/web/src/shared/auth/session.tsx#L36-L72)

## 结论

OMNI-QMS 的认证与会话 API 以“服务端身份解析优先”的设计原则为核心：Actor 与 Tenant 永不从调用方头部取得，所有身份一律经由 `Authorization: Bearer <token>` 解析，再由 `resolve_token` 在 Agent Token、Source Token、Source B Token 与人类会话 token 之间按序匹配。`/api/v1/auth/login` 产出不可逆的不透明 token（仅哈希入库），`/api/v1/auth/me` 以只读方式暴露 `actor`、`tenant_id`、`authenticated_via` 与可选 `session_id`，天然幂等故无需幂等头。前端通过 `ApiClient` 的 zod schema 契约与 `SessionProvider` 的状态机，实现了“登录 → 恢复 → 认证 → 自动降级”的完整体验。理解 `QMS_SESSION_TTL_SECONDS`、`allow_seeded_demo` 与 `CALLER_CONTROLLED_IDENTITY_REJECTED` 这三处关键行为，即可排查绝大多数对接问题。