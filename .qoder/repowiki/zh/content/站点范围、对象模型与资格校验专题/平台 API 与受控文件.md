# 平台 API 与受控文件

<cite>
**本文档引用的文件**
- [platform.rs](file://crates/qms-api/src/routes/platform.rs)
- [auth.rs](file://crates/qms-api/src/auth.rs)
- [middleware.rs](file://crates/qms-api/src/middleware.rs)
- [error.rs](file://crates/qms-api/src/error.rs)
- [state.rs](file://crates/qms-api/src/state.rs)
- [config.rs](file://crates/qms-api/src/config.rs)
- [lib.rs](file://crates/qms-api/src/lib.rs)
- [openapi.rs](file://crates/qms-api/src/openapi.rs)
- [routes/mod.rs](file://crates/qms-api/src/routes/mod.rs)
- [20261205000001_platform_core.sql](file://migrations/20261205000001_platform_core.sql)
</cite>

## 目录

1. [介绍](#介绍)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细端点分析](#详细端点分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：OpenAPI 暴露机制](#附录openapi-暴露机制)

## 介绍

本专题文档聚焦 OMNI-QMS 平台的两个能力面：

- **平台接口（Platform Endpoints）**：`GET /health`、`POST /api/v1/auth/login`、`GET /api/v1/auth/me`，以及对象契约注册表 `GET /api/v1/contracts/objects/{name}`。
- **受控文件接口（Controlled Documents）**：`GET /api/v1/documents` 与 `GET /api/v1/documents/{id}`，用于列出或读取某租户下的受控文档版本。

这些端点集中在单一模块中实现（`routes/platform.rs`），通过统一的请求 ID、身份认证、防重放等中间件链路进入处理函数；错误响应统一使用 `ApiError` 信封格式，由最外层中间件自动补上 `request_id`。

## 项目结构

平台接口的路由注册位于 `lib.rs` 的 `build_router` 中：所有业务路径被挂载到 `/api/v1`，并在更外层挂载独立的 `/health`。中间件的加载顺序为**从外到内**：请求 ID → 认证 → 幂等性 → 路由。这意味着每个失败响应都会被最外层的 `request_id_middleware` 统一包裹成 `{code, message, details, request_id}` 信封。

```mermaid
graph TB
    subgraph "外部调用方"
        Client["客户端 / 集成系统"]
    end

    subgraph "Axum 路由层"
        Health["/health"]
        Api["/api/v1/* 路由集合"]
        OpenApi["/openapi.json"]
    end

    subgraph "中间件链（从外到内）"
        RequestId["request_id_middleware<br/>生成 x-request-id"]
        Auth["auth_middleware<br/>Bearer Token 解析"]
        Idempotency["idempotency_middleware"]
    end

    subgraph "处理器模块"
        Platform["platform.rs<br/>health / login / me / documents"]
        AuthModule["auth.rs<br/>login / resolve_token"]
        RoutesMod["routes/mod.rs<br/>ReqCtx / authorize_action"]
    end

    subgraph "数据层"
        Pool["PgPool"]
        Kernel["qms_kernel::objects"]
    end

    Client --> Health
    Client --> Api
    Client --> OpenApi
    Health --> RequestId
    Api --> RequestId
    Api --> Auth
    Auth --> Platform
    Auth --> RoutesMod
    Platform --> Pool
    Platform --> Kernel
```

**图表来源**
- [lib.rs:230-275](file://crates/qms-api/src/lib.rs#L230-L275)
- [platform.rs:1-30](file://crates/qms-api/src/routes/platform.rs#L1-L30)
- [middleware.rs:1-60](file://crates/qms-api/src/middleware.rs#L1-L60)

**章节来源**
- [lib.rs:230-275](file://crates/qms-api/src/lib.rs#L230-L275)
- [platform.rs:1-30](file://crates/qms-api/src/routes/platform.rs#L1-L30)

## 核心组件

### 健康检查（`GET /health`）

健康检查是最简单的平台探针：它执行一条 `SELECT 1` 查询来探测数据库是否可达。若查询成功则返回 HTTP `200 OK`，状态为 `"ok"`；否则返回 HTTP `503 Service Unavailable`，状态为 `"degraded"`。无论成功与否，响应体都包含四个字段：`status`、`database`、`service`、`env`。其中 `service` 是固定值 `"omni-qms-api"`，`env` 来自配置对象的运行环境枚举（`development` / `test` / `production`）。

### 登录与会话（`POST /api/v1/auth/login`）

登录处理器接收 JSON 请求体，要求必填 `email` 与 `password`（二者会被作为字符串解析并通过 `req_str` 做非空校验）。校验通过后调用 `auth::login`，返回一个不透明的会话令牌。注意请求体中的字段键名全部为小写下划线风格，这是本端点的契约约束。

### 当前主体信息（`GET /api/v1/auth/me`）

该端点不接受请求体，完全基于 `ReqCtx` 注入的已认证上下文构建响应，返回 `actor`、`tenant_id`、`authenticated_via`、`session_id` 四个字段。

### 受控文档（`GET /api/v1/documents` 与 `GET /api/v1/documents/{id}`）

列表端点在一个按 `tenant_id` 隔离的事务中扫描 `controlled_documents` 表，并按 `doc_no`、`version` 排序后返回分页友好的 `{ items, total }` 结构。详情端点额外以 `id` 作主键过滤，找不到时返回 `DOCUMENT_NOT_FOUND`。

**章节来源**
- [platform.rs:31-90](file://crates/qms-api/src/routes/platform.rs#L31-L90)
- [platform.rs:91-166](file://crates/qms-api/src/routes/platform.rs#L91-L166)
- [20261205000001_platform_core.sql:144-166](file://migrations/20261205000001_platform_core.sql#L144-L166)

## 架构总览

下图展示从一次平台请求进入服务到返回响应的完整链路，覆盖健康检查、登录、主体信息查询与受控文档读取。

```mermaid
sequenceDiagram
    participant C as "客户端"
    participant M as "request_id_middleware"
    participant A as "auth_middleware"
    participant H as "platform 处理器"
    participant D as "数据库 PgPool"
    participant K as "kernel::objects"

    Note over C,M: 未鉴权路径 /health 直接放行
    C->>M: GET /health
    M->>D: SELECT 1
    D-->>M: ok / error
    M->>M: 注入 x-request-id
    M-->>C: {status, database, service, env}

    C->>A: POST /api/v1/auth/login + Bearer
    A->>A: 解析 Authorization: bearer <token>
    A->>H: login_handler(body)
    H->>H: parse_body / req_str(email,password)
    H->>K: login(state, email, password)
    K-->>H: outcome(token, expires_at, actor, tenant_id)
    H-->>A: Ok(Response)
    A-->>C: {token, token_type, expires_at, actor, tenant_id}

    C->>A: GET /api/v1/auth/me + Bearer
    A->>H: me(ReqCtx)
    H-->>A: Ok(Json({...}))
    A-->>C: {actor, tenant_id, authenticated_via, session_id}

    C->>A: GET /api/v1/documents + Bearer
    A->>H: list_documents(State, ReqCtx)
    H->>D: SELECT * FROM controlled_documents WHERE tenant_id = ? ORDER BY doc_no, version
    D-->>H: rows
    H-->>C: {items, total}

    C->>A: GET /api/v1/documents/{id}
    A->>H: document_detail(State, ReqCtx, Path(id))
    H->>H: parse_uuid(id, "id")
    H->>D: SELECT * WHERE tenant_id = ? AND id = ?
    D-->>H: row / none
    H-->>C: document_json(row) 或 DOCUMENT_NOT_FOUND
```

**图表来源**
- [platform.rs:31-166](file://crates/qms-api/src/routes/platform.rs#L31-L166)
- [middleware.rs:60-120](file://crates/qms-api/src/middleware.rs#L60-L120)
- [lib.rs:230-275](file://crates/qms-api/src/lib.rs#L230-L275)

## 详细端点分析

### `GET /health`

**目的**：供负载均衡器或编排系统判断服务是否可接受流量。

| 项目 | 说明 |
| --- | --- |
| 方法 | GET |
| 路径 | `/health` |
| 鉴权 | 不需要（`is_public_path` 白名单） |
| 请求体 | 无 |

**响应体 schema（成功 200）**

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `status` | string | `"ok"` 表示数据库可用；`"degraded"` 表示数据库不可达 |
| `database` | string | `"ok"` 或 `"unavailable"` |
| `service` | string | 固定值 `"omni-qms-api"` |
| `env` | string | 运行环境：`development` / `test` / `production` |

**错误语义**：该端点本身不抛出 `ApiError`。当 `SELECT 1` 失败时返回 HTTP `503 Service Unavailable`，同时 `status` 变为 `"degraded"`，`database` 变为 `"unavailable"`。因此 `status == degraded` 与服务端口不可用（TCP 连接失败）在运维层面需要区分：**503 + `degraded` 意味着服务进程活着但数据库不可用**。

**章节来源**
- [platform.rs:31-54](file://crates/qms-api/src/routes/platform.rs#L31-L54)
- [config.rs:20-50](file://crates/qms-api/src/config.rs#L20-L50)

### `POST /api/v1/auth/login`

**目的**：人类用户登录，换取不透明的会话令牌，并反查服务端侧 Actor 主体信息。

| 项目 | 说明 |
| --- | --- |
| 方法 | POST |
| 路径 | `/api/v1/auth/login` |
| 鉴权 | 不需要（`is_public_path` 白名单） |
| 请求头 | `Content-Type: application/json` |
| 请求体 | 对象，必填 `email`、`password` |

**请求体 schema**

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `email` | string | 是 | 账号邮箱，会被去除前后空白 |
| `password` | string | 是 | Argon2id 密码明文，不做长度截断 |

**响应体 schema（200）**

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `token` | string | 不透明会话令牌，客户端凭此后续调用携带 `Authorization: Bearer <token>` |
| `token_type` | string | 固定为 `"opaque"` |
| `expires_at` | string | RFC3339 格式的过期时间 |
| `actor` | object | 服务端侧主体，含 `id`、`tenant_id`、`kind`、`display_name`、`roles`、`max_gate`、`allowed_source_systems` |
| `tenant_id` | string | 主体所属租户 UUID |

**错误处理**

| 场景 | 响应 | 原因 |
| --- | --- | --- |
| 请求体不是 JSON 或缺失必填字段 | `400 BAD_REQUEST`，`VALIDATION_FAILED` | `parse_body` 或 `req_str` 返回校验错误 |
| 邮箱不存在或密码错误 | `401 UNAUTHORIZED` | 登录流程失败 |
| 内部错误 | `500 INTERNAL_SERVER_ERROR` | 如哈希计算异常 |

**章节来源**
- [platform.rs:56-72](file://crates/qms-api/src/routes/platform.rs#L56-L72)
- [auth.rs:1-100](file://crates/qms-api/src/auth.rs#L1-L100)
- [middleware.rs:60-75](file://crates/qms-api/src/middleware.rs#L60-L75)

### `GET /api/v1/auth/me`

**目的**：在未提供具体资源的场景下确认当前持票人是谁，适合登录后进行“我是谁”的检查或权限初始化。

| 项目 | 说明 |
| --- | --- |
| 方法 | GET |
| 路径 | `/api/v1/auth/me` |
| 鉴权 | 需要有效 Bearer 令牌 |
| 请求体 | 无 |
| 请求头 | `Authorization: Bearer <token>` |

**响应体 schema（200）**

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `actor` | object | 当前 Actor，含 `id`、`tenant_id`、`kind`、`display_name`、`roles`、`max_gate`、`allowed_source_systems` |
| `tenant_id` | string | 当前租户 UUID |
| `authenticated_via` | string | 认证来源标志，取值为 `bearer`、`AGENT_TOKEN`、`SOURCE_TOKEN` 等 |
| `session_id` | string \| null | 会话 UUID；Agent / Source 令牌路径下为 `null` |

**错误处理**

| 场景 | 响应 | 原因 |
| --- | --- | --- |
| 缺少 `Authorization` 头或 scheme 非 Bearer | `401 UNAUTHORIZED`，`UNAUTHENTICATED` | `auth_middleware` 拒绝 |
| 令牌无效 | `401 UNAUTHORIZED` | `resolve_token` 返回未认证错误 |

**章节来源**
- [platform.rs:74-82](file://crates/qms-api/src/routes/platform.rs#L74-L82)
- [routes/mod.rs:50-80](file://crates/qms-api/src/routes/mod.rs#L50-L80)
- [auth.rs:180-220](file://crates/qms-api/src/auth.rs#L180-L220)

### `GET /api/v1/contracts/objects/{name}`

**目的**：获取某个基础对象的完整契约定义，包括状态机、可选 trait、必填字段与 JSON Schema。它是对象记录（`object_records`）创建与转换的权威依据。

| 项目 | 说明 |
| --- | --- |
| 方法 | GET |
| 路径 | `/api/v1/contracts/objects/{name}` |
| 鉴权 | 需要有效 Bearer 令牌 |
| 路径参数 | `name`：对象名称（如 `InspectionSpec`、`ProductReference` 等） |

**响应体 schema**

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `name` | string | 对象名 |
| `version` | string | 契约版本号 |
| `description` | string | 描述文本 |
| `workflow_status` | string | 工作流状态，取值见 `ObjectContract.workflow_status` |
| `source_systems` | array[string] | 允许的系统来源列表 |
| `states` | array[string] | 状态枚举值 |
| `initial_state` | string | 初始状态 |
| `transitions` | array[object] | 每条转义为 `{from, to}` |
| `required_fields` | array[string] | 创建时必须提供的字段名 |
| `traits` | array[object] | 附加特性 |
| `schema` | object | 对象载荷的 JSON Schema |

**错误处理**

| 场景 | 响应 | 原因 |
| --- | --- | --- |
| `name` 不在已注册的十四种对象之列 | `404 NOT_FOUND`，`OBJECT_CONTRACT_NOT_FOUND` | `objects::contract(&name)` 返回 `None` |
| 未认证 | `401 UNAUTHORIZED` | 中间件拦截 |

**章节来源**
- [platform.rs:84-113](file://crates/qms-api/src/routes/platform.rs#L84-L113)
- [objects.rs:70-100](file://crates/qms-api/src/routes/objects.rs#L70-L100)

### `GET /api/v1/documents`

**目的**：列出当前租户可见的全部受控文档版本，按编号与版本排序。

| 项目 | 说明 |
| --- | --- |
| 方法 | GET |
| 路径 | `/api/v1/documents` |
| 鉴权 | 需要有效 Bearer 令牌 |
| 请求体 | 无 |

**查询语义**

SQL 条件为 `WHERE tenant_id = $1`，由事务级别的 `app.tenant_id` 设定，再配合 PostgreSQL Row Level Security（RLS）做双重隔离。排序依据为 `ORDER BY doc_no, version`——即先按文档编号字典序，再按版本号排序。由于 `version` 列是 `text` 类型，版本号排序是**字典序**而非数值序（例如 `"10"` 会排在 `"2"` 之前），调用方需自行处理。

**响应体 schema（200）**

| 字段 | 类型 | 含义 |
| --- | --- | --- |
| `items` | array[object] | 文档条目数组 |
| `total` | number | 条数（等于 `items.len()`） |

**`items[i]` 字段语义**

| 字段 | 类型 | 语义 |
| --- | --- | --- |
| `id` | string (UUID) | 文档行主键 |
| `tenant_id` | string (UUID) | 所属租户 |
| `doc_no` | string | 文档编号，与 `version` 共同构成业务唯一键 |
| `title` | string | 文档标题 |
| `version` | string | 版本号（`text`，字典序排序） |
| `status` | string | 文档状态（如 `ACTIVE`、`SUPERSEDED`） |
| `category` | string | 分类 |
| `content_hash` | string | 内容哈希，用于完整性校验 |
| `applicable` | boolean | 是否为当前适用版本 |
| `applicable_from` | datetime \| null | 适用范围开始时间（UTC） |
| `applicable_until` | datetime \| null | 适用范围结束时间（UTC） |
| `effective_at` | datetime \| null | 生效时间（UTC） |
| `superseded_by` | string \| null | 若被替代，指向替代行的 UUID |
| `created_at` | datetime | 创建时间 |
| `updated_at` | datetime | 更新时间 |

其中 `applicable`、`applicable_from`、`applicable_until` 组合表达“版本是否在有效期内”，`effective_at` 标记文档正式生效的时间点，`superseded_by` 用于构建同一 `doc_no` 的版本继承链。这三个时间点均为 `timestamptz`，由数据库按 UTC 存储，传输为 ISO 8601。

**错误处理**

| 场景 | 响应 | 原因 |
| --- | --- | --- |
| 未认证 | `401 UNAUTHORIZED` | 中间件拦截 |
| 数据库异常 | `500 INTERNAL_SERVER_ERROR`，`DATABASE_ERROR` | `sqlx::Error::Database` 映射，带 `sqlstate` 与 `constraint` 详情 |

**章节来源**
- [platform.rs:115-140](file://crates/qms-api/src/routes/platform.rs#L115-L140)
- [20261205000001_platform_core.sql:144-166](file://migrations/20261205000001_platform_core.sql#L144-L166)
- [error.rs:100-120](file://crates/qms-api/src/error.rs#L100-L120)

### `GET /api/v1/documents/{id}`

**目的**：按主键精确获取单个受控文档版本，常用于渲染文档详情页。

| 项目 | 说明 |
| --- | --- |
| 方法 | GET |
| 路径 | `/api/v1/documents/{id}` |
| 鉴权 | 需要有效 Bearer 令牌 |
| 路径参数 | `id`：`controlled_documents.id` 的 UUID |

**错误处理**

| 场景 | 响应 | 原因 |
| --- | --- | --- |
| `id` 不是合法 UUID | `422 UNPROCESSABLE_ENTITY`，`VALIDATION_FAILED` | `parse_uuid` 校验失败 |
| 同一租户下不存在该 `id` | `404 NOT_FOUND`，`DOCUMENT_NOT_FOUND` | `fetch_optional` 返回 `None` |
| 未认证 | `401 UNAUTHORIZED` | 中间件拦截 |

**注意**：该行还要求 `tenant_id` 匹配，因此即使传入正确的 `id`，也不一定能跨租户读到。这一设计配合 RLS 实现了多租户隔离。

**章节来源**
- [platform.rs:142-166](file://crates/qms-api/src/routes/platform.rs#L142-L166)
- [routes/mod.rs:82-100](file://crates/qms-api/src/routes/mod.rs#L82-L100)

## 依赖关系分析

平台处理器对三个外部维度的依赖最为关键：配置对象（用于 `env` 输出）、数据库连接池（所有查询），以及 kernel 对象注册表（对象契约）。

```mermaid
flowchart TD
    Handler["platform.rs 处理器"] --> State["AppState<br/>config + pool"]
    Handler --> Db["sqlx::query<br/>controlled_documents"]
    Handler --> Kernel["qms_kernel::objects::contract"]
    Handler --> Error["error.rs<br/>ApiError"]
    Handler --> Middleware["middleware.rs<br/>ReqCtx"]

    State --> Config["config.rs AppConfig<br/>env / session_ttl_seconds"]
    State --> Pool["PgPool"]
    Kernel --> Registry["已注册十四种对象"]

    Error --> Envelope["标准错误信封<br/>code / message / details"]
    Middleware --> Identity["auth.rs<br/>resolve_token / login"]
```

**图表来源**
- [platform.rs:1-10](file://crates/qms-api/src/routes/platform.rs#L1-L10)
- [state.rs:1-31](file://crates/qms-api/src/state.rs#L1-L31)
- [error.rs:1-121](file://crates/qms-api/src/error.rs#L1-L121)
- [auth.rs:1-60](file://crates/qms-api/src/auth.rs#L1-L60)

### 错误类型与状态码对照

| 构造方式 | HTTP 状态码 | 典型 `code` | 触发位置 |
| --- | --- | --- | --- |
| `ApiError::not_found` | 404 | `NOT_FOUND`、`DOCUMENT_NOT_FOUND`、`OBJECT_CONTRACT_NOT_FOUND` | 记录缺失、契约未知 |
| `ApiError::unauthorized` | 401 | `UNAUTHENTICATED`、`ACTOR_INACTIVE`、`DEMO_CREDENTIAL_REJECTED` | 未认证、Actor 禁用、生产模式使用演示凭证 |
| `ApiError::bad_request` | 400 | `BAD_REQUEST`、`CALLER_CONTROLLED_IDENTITY_REJECTED` | 字段校验、请求头注入 |
| `ApiError::unprocessable` | 422 | `VALIDATION_FAILED` | 类型或必填项校验失败 |
| `ApiError::precondition_required` | 412 | `SIGNATURE_REQUIRED` | 签名前置条件未满足 |
| `ApiError::internal` | 500 | `INTERNAL_ERROR` | 内部处理失败 |
| `sqlx::Error::Database` 转化 | 500 | `DATABASE_ERROR` | SQL 层错误 |

**章节来源**
- [error.rs:20-121](file://crates/qms-api/src/error.rs#L20-L121)
- [auth.rs:120-220](file://crates/qms-api/src/auth.rs#L120-L220)

## 性能考量

1. **单次简单查询即可诊断可用性**：`/health` 只执行 `SELECT 1`，延迟极低，适合作为频繁轮询的健康探针。
2. **受控文档列表为全量扫描**：`GET /api/v1/documents` 不带分页与过滤条件，每次都会读入租户的全部受控文档行并序列化。当单租户文档数量增长到万级时，应优先使用按 `doc_no` 或 `status` 分表的策略，或在业务侧缓存。
3. **默认排序列是文本型**：`ORDER BY doc_no, version` 走的是字典序，不涉及数值转换开销，但如果未来需要对 `version` 做范围筛选，需改用数值列或应用层二次排序。
4. **事务粒度合理**：列表与详情都各自开启独立事务并显式提交，避免长事务持有锁；失败时会回滚。
5. **Body 大小上限**：全局 `MAX_BODY` 为 8 MiB，能容纳 Base64 证据；附件路由层额外关闭了默认 2 MiB 限制。

## 故障排查指南

| 现象 | 可能原因 | 排查步骤 |
| --- | --- | --- |
| `/health` 返回 503 且 `status=degraded` | 数据库连接不可用（`QMS_DATABASE_URL` 错误或实例不可达） | 检查数据库连接串、PG 端口、网络 ACL；查看底层 `sqlx` 日志 |
| 登录返回 400 `VALIDATION_FAILED` | `email` 或 `password` 缺失或非字符串 | 打印原始请求体，确认 Content-Type 为 `application/json` |
| 登录返回 401 | 邮箱不存在或密码错误 | 核对 `actors.email` 与 `auth_credentials.password_hash` |
| 登录返回 401 `DEMO_CREDENTIAL_REJECTED` | 生产模式下启用了演示凭据 | 将 `QMS_APP_ENV` 设为非 `production`，或移除演示 token |
| `GET /api/v1/contracts/objects/{name}` 返回 404 `OBJECT_CONTRACT_NOT_FOUND` | 传入的对象名不在十六个注册项之内 | 先用 `GET /api/v1/objects` 取得合法名称集合 |
| 受控文档 404 `DOCUMENT_NOT_FOUND` | `id` 不在当前租户，或确实不存在 | 改用 `documents` 列表先查找；确认 `tenant_id` 隔离 |
| 所有失败响应缺少 `request_id` | 中间件未包裹（手动绕过 Router） | 确保通过 `build_router` 组装的请求经过 `request_id_middleware` |

**章节来源**
- [error.rs:20-121](file://crates/qms-api/src/error.rs#L20-L121)
- [middleware.rs:1-120](file://crates/qms-api/src/middleware.rs#L1-L120)
- [auth.rs:120-220](file://crates/qms-api/src/auth.rs#L120-L220)

## 结论

本专题梳理了 OMNI-QMS 平台的平台接口与受控文件接口两组能力。关键要点如下：

- `GET /health` 以 `SELECT 1` 判定数据库可用性，`status=degraded` 等价于 `database=unavailable`，此时 HTTP 状态为 `503`。
- 登录端点的请求体严格限定 `email`、`password` 两个字段，返回不透明 `token` 与完整的 `actor` 主体；`authenticated_via` 字段指明令牌来源。
- 对象契约端点以 `OBJECT_CONTRACT_NOT_FOUND` 明确表达对非法对象名的负反馈，契约内容由 kernel 注册表驱动，无法与应用层代码漂移。
- 受控文档列表按 `doc_no` 加 `version` 排序，字段 `applicable/applicable_from/applicable_until/effective_at/superseded_by` 共同刻画版本生命周期；详情端点按 `tenant_id + id` 精确检索，缺失时报 `DOCUMENT_NOT_FOUND`。
- 所有 HTTP 错误均收敛至统一信封，并由最外层中间件自动注入 `request_id`，便于全链路追踪。

## 附录：OpenAPI 暴露机制

平台通过 `GET /openapi.json` 暴露一份最终契约文档。其元数据由 `openapi.rs` 中的 `ROUTES` 常量声明，再由 `lib.rs` 的 `openapi_document` 处理器以 `Json(openapi::document())` 的形式返回。声明结构中每项包含 `path`、`method`、`tag`、`summary`、`path_params`、`request_body` 六个关键字段，从而保证“运行时行为—契约声明”同源，不会出现两端不一致。

需要特别注意的是，部分路由的 `path` 声明中省略了 `/api/v1` 前缀（例如 `"/auth/login"`），而实际挂载路径为 `/api/v1/auth/login`。调用方应以 `lib.rs` 中的 `build_router` 挂载结果为准，不要仅依赖 `ROUTES.path` 字段的静态值拼 URL。

**章节来源**
- [openapi.rs:1-100](file://crates/qms-api/src/openapi.rs#L1-L100)
- [lib.rs:20-40](file://crates/qms-api/src/lib.rs#L20-L40)
- [lib.rs:260-275](file://crates/qms-api/src/lib.rs#L260-L275)