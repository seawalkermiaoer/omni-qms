# 后端服务架构（qms-api）

<cite>
**本文档引用的文件**
- [main.rs](file://crates/qms-api/src/main.rs)
- [lib.rs](file://crates/qms-api/src/lib.rs)
- [config.rs](file://crates/qms-api/src/config.rs)
- [auth.rs](file://crates/qms-api/src/auth.rs)
- [error.rs](file://crates/qms-api/src/error.rs)
- [db.rs](file://crates/qms-api/src/db.rs)
- [storage.rs](file://crates/qms-api/src/storage.rs)
- [openapi.rs](file://crates/qms-api/src/openapi.rs)
- [seed.rs](file://crates/qms-api/src/seed.rs)
- [middleware.rs](file://crates/qms-api/src/middleware.rs)
- [state.rs](file://crates/qms-api/src/state.rs)
- [routes/mod.rs](file://crates/qms-api/src/routes/mod.rs)
- [Cargo.toml](file://crates/qms-api/Cargo.toml)
- [qms-kernel Cargo.toml](file://crates/qms-kernel/Cargo.toml)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [启动流水线详解](#启动流水线详解)
6. [路由与中间件链详解](#路由与中间件链详解)
7. [配置中心详解](#配置中心详解)
8. [认证与会话详解](#认证与会话详解)
9. [错误处理规范](#错误处理规范)
10. [数据库事务与存储语义](#数据库事务与存储语义)
11. [OpenAPI 文档与 Seed 初始化](#openapi-文档与-seed-初始化)
12. [依赖关系分析](#依赖关系分析)
13. [性能特征与建议](#性能特征与建议)
14. [故障排查指南](#故障排查指南)
15. [扩展新路由的步骤](#扩展新路由的步骤)
16. [结论](#结论)

## 简介

`qms-api` 是 OMNI-QMS 的后端 HTTP 服务，负责把业务领域规则暴露为 RESTful 接口。它本身不实现业务流程判断，而是把对象契约、状态机、行级授权、审计链和幂等指纹交给 `qms-kernel`，并在 PostgreSQL 中完成租户隔离、会话、审计记录和 Outbox 持久化。

服务的设计重点包括：

- 所有运行期设置只来自环境变量；
- 客户端请求不能控制 `tenant_id` 或 `actor_id`；
- 每个写请求都受 Idempotency-Key 保护；
- 成功写入必须产生事务内可观察的 Outbox 记录；
- 所有平台错误统一返回 `{ code, message, details, request_id }`；
- OpenAPI 描述与内核注册的 Object Contract 保持同一份来源。

该包对外暴露库目标 `qms_api`，并由 `qms-api`、`qms-admin` 两个二进制入口复用构建出的路由。

## 项目结构

仓库根包含前端 `apps/web`、领域内核 `crates/qms-kernel`、HTTP 服务 `crates/qms-api`、SQL 迁移 `migrations`、测试种子脚本 `scripts` 以及顶层工作区配置文件。

```mermaid
graph TB
    QmsApi["qms-api 包<br/>HTTP 表面"]
    Kernel["qms-kernel 包<br/>领域内核"]
    Pg["PostgreSQL"]
    Filesystem["本地对象存储目录"]
    OpenApi["/api/v1/openapi.json"]

    QmsApi --> Kernel
    QmsApi --> Pg
    QmsApi --> Filesystem
    QmsApi --> OpenApi
    Kernel -.-> Pg
```

**图源**
- [Cargo.toml:1-44](file://crates/qms-api/Cargo.toml#L1-L44)
- [qms-kernel Cargo.toml:1-22](file://crates/qms-kernel/Cargo.toml#L1-L22)
- [lib.rs:1-15](file://crates/qms-api/src/lib.rs#L1-L15)

`crates/qms-api/src` 采用“横向模块 + 纵向功能”混合组织：

| 模块 | 职责 |
|---|---|
| `main.rs` | 进程入口、环境变量解析、数据库连接池、Axum 服务器绑定 |
| `lib.rs` | 模块声明、全部 HTTP 路由注册、中间件层序 |
| `config.rs` | `AppEnv`、`AppConfig`、环境变量读取和生产模式保护 |
| `auth.rs` | Agent/Source/Human 双 Token 鉴权、登录与会话生命周期 |
| `middleware.rs` | 请求 ID、身份守卫、Act-As 委派校验、幂等性拦截器 |
| `error.rs` | 平台错误信封及 `sqlx::Error` 转换 |
| `db.rs` | 租户事务、SM3 审计追加、CloudEvents 封装、Outbox 插入、迁移执行 |
| `storage.rs` | 按 `tenant_id` 与内容摘要寻址的文件对象存储 |
| `openapi.rs` | 从内核注册表生成 HTTP 契约文档 |
| `seed.rs` | 开发/测试环境的演员、凭据、控制和审计报告初始化 |
| `state.rs` | 共享应用状态，持有配置与数据库连接池 |
| `routes/` | `/auth`、`/events`、`/objects`、`/outbox`、`/audit` 等前缀处理器 |
| `bin/` | `qms-api` 主服务和 `qms-outbox-worker` 外发投递进程 |

**章节引用**
- [lib.rs:1-15](file://crates/qms-api/src/lib.rs#L1-L15)
- [Cargo.toml:1-44](file://crates/qms-api/Cargo.toml#L1-L44)

## 核心组件

### 应用状态

`AppState` 是路由器、中间件和处理器共享的可克隆句柄，它用 `Arc<AppConfig>` 避免复制字符串和 UUID，并直接持有 `sqlx` 的连接池。

| 成员 | 含义 |
|---|---|
| `config` | 只读运行时配置，含环境、令牌、会话 TTL 和对象存储根路径 |
| `pool` | PostgreSQL 连接池，用于租户事务、会话查询、审计和 Outbox |

**章节引用**
- [state.rs:1-31](file://crates/qms-api/src/state.rs#L1-L31)

### 平台错误信封

`ApiError` 是唯一的结构化错误类型，它同时承担：

- 指定 HTTP 状态码；
- 定义机器可读的 `code`；
- 提供人类可读 `message`；
- 携带可选的 `details`；
- 转换为 Axum `IntoResponse`；
- 把 `sqlx::Error` 转换为 `NOT_FOUND`、`DATABASE_ERROR` 或 `INTERNAL_ERROR`。

外层 `request_id_middleware` 会在非标准信封上自动包装为平台错误格式，并把 `request_id` 注入失败响应。

**章节引用**
- [error.rs:1-121](file://crates/qms-api/src/error.rs#L1-L121)
- [middleware.rs:71-132](file://crates/qms-api/src/middleware.rs#L71-L132)

## 架构总览

整体调用顺序由 Axum 的中间件栈和 `build_router` 决定。一个典型写请求会依次经过请求 ID、认证、幂等性、实际路由、安全审计、Outbox 持久化和最终响应封装。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant RequestId as "请求 ID 中间件"
    participant Auth as "认证中间件"
    participant Idem as "幂等中间件"
    participant Route as "具体路由处理器"
    participant Db as "PostgreSQL 事务"
    participant Store as "对象存储"

    Client->>RequestId: "HTTP 请求"
    RequestId->>Auth: "注入 x-request-id 后继续"
    Auth->>Auth: "验证 Bearer 令牌"
    Auth->>Db: "加载演员、租户与会话"
    Auth-->>Idem: "放入 AuthContext 与 site_scope"
    Idem->>Db: "申请幂等键并计算指纹"
    Idem->>Route: "附带 RawBody"
    Route->>Db: "开启 begin_tenant 事务"
    Route->>Store: "写入不可变附件"
    Route->>Db: "追加审计链"
    Route->>Db: "写入 Outbox"
    Route-->>Client: "2xx 平台 JSON 响应"
    Note over Client,Store: "失败响应由请求 ID 中间件包装为平台错误信封"
```

**图源**
- [lib.rs:266-275](file://crates/qms-api/src/lib.rs#L266-L275)
- [middleware.rs:71-132](file://crates/qms-api/src/middleware.rs#L71-L132)
- [middleware.rs:288-534](file://crates/qms-api/src/middleware.rs#L288-L534)
- [db.rs:40-65](file://crates/qms-api/src/db.rs#L40-L65)

## 启动流水线详解

启动发生在 `#[tokio::main]` 标记的 `run()` 函数中。流程如下：

1. 从环境变量构造 `AppConfig`；
2. 从 `QMS_HTTP_HOST` 和 `QMS_HTTP_PORT` 计算监听地址，未提供时分别为 `127.0.0.1` 和 `8080`；
3. 创建 `PgPoolOptions`：最大连接数 `10`，获取超时 `10s`；
4. 使用配置中的 `database_url` 建立连接；
5. 打印运行环境和 RLS 执行位置；
6. 通过 `AppState::new(config, pool)` 组装共享状态；
7. 调用 `qms_api::build_router(state)` 建立完整路由树；
8. 用 `tokio::net::TcpListener::bind(address)` 绑定端口；
9. 使用 `axum::serve(listener, router).await` 开始请求循环。

```mermaid
flowchart TD
    Start(["Tokio main"]) --> ReadConfig["解析 AppConfig 环境变量"]
    ReadConfig --> Address["解析 QMS_HTTP_HOST 与 QMS_HTTP_PORT"]
    Address --> Pool["创建 PgPool<br/>max_connections=10<br/>acquire_timeout=10s"]
    Pool --> State["构造 AppState"]
    State --> Router["调用 build_router 构建中间件链"]
    Router --> Bind["绑定 TCP 监听地址"]
    Bind --> Serve["axum::serve 进入事件循环"]
    Serve --> End(["进程退出"])
```

**图源**
- [main.rs:1-48](file://crates/qms-api/src/main.rs#L1-L48)

启动阶段没有嵌入任何 LLM 调用逻辑或外部网络依赖，这使服务更容易部署在质量数据面内部。

**章节引用**
- [main.rs:1-48](file://crates/qms-api/src/main.rs#L1-L48)

## 路由与中间件链详解

### 路由层次

`build_router` 先创建一个集中挂载 API 操作的内层 `Router`，然后通过 `.with_state(...)` 传递共享状态，再在最外层套入中间件栈。公开的健康检查 `/health` 与整个 `api` 路由共同挂在 `/api/v1` 之下。

内层路由覆盖以下业务前缀：

| 前缀 | 主要能力 |
|---|---|
| `/api/v1/auth/*` | 人工账号登录与当前身份信息读取 |
| `/api/v1/source-records/*` | 源系统事实记录、修正与删除 |
| `/api/v1/sync-runs/*` | 同步声明、差异解释和源系统时效性 |
| `/api/v1/events/*` | 事件列表、草稿、版本修订、过渡与电子签名 |
| `/api/v1/objects/*` | 合同记录建模、状态过渡与电子签名 |
| `/api/v1/outbox/*` | 未投递消息查询、重放和投递回执 |
| `/api/v1/audit/*` | 审计记录查询、完整性核验和自动化 OQ 触发 |
| `/api/v1/attachments/*` | 证据附件捕获与内容检索 |
| `/api/v1/capas` / `/api/v1/recalls` | 纠正预防措施与召回管理 |
| `/api/v1/delegations/*` | Act-As 委派生命周期 |
| `/api/v1/retention/*` | 保留规则、暂停、处置审批与到期评估 |
| `/api/v1/acceptance/*` | 接受度轮次、验收门禁和质量基线 |
| `/api/v1/genealogy/*` | 批次注册、边关系与追溯 |
| `/api/v1/contract-manufacturing/*` | 受托生产协议与报告义务 |
| `/api/v1/documents` | 受控文档列表与版本详情 |
| `/api/v1/actors/{id}/site-scope` | 演员站点范围设置 |
| `/api/v1/openapi.json` | 由内核注册表生成的公开契约文档 |

**章节引用**
- [lib.rs:29-265](file://crates/qms-api/src/lib.rs#L29-L265)
- [openapi.rs:27-907](file://crates/qms-api/src/openapi.rs#L27-L907)

### 外层到内层中间件链

外层首先注入请求 ID，其次进行 Bearer Token 认证和 caller-controlled 身份拒绝校验，最后对写请求加上幂等性约束。最内层才是业务路由。

| 层级 | 名称 | 职责 |
|---|---|---|
| 最外层 | `request_id_middleware` | 生成 `x-request-id`，标准化失败响应信封 |
| 第二层 | `auth_middleware` | 解析 `Authorization`，禁止 `x-tenant-id`、`x-actor-id`，解析 Act-As 引用 |
| 第三层 | `idempotency_middleware` | 校验写请求 Idempotency-Key，防止重复写入 |
| 最内层 | 业务路由 | 从 `ReqCtx` 读取认证上下文并进行内核授权 |

```mermaid
flowchart TD
    Ingress["HTTP 请求进入 /api/v1"] --> Health{"是否 /health"}
    Health -->|是| HealthResp["直接返回健康结果"]
    Health -->|否| ReqId["request_id_middleware"]
    ReqId --> AuthGuard["auth_middleware"]
    AuthGuard --> Public{"是否公开路径"}
    Public -->|是| IdemSkip["跳过认证"]
    Public -->|否| ParseToken["提取 Bearer 令牌"]
    ParseToken --> CheckCallerHeaders{"是否存在 x-tenant-id 或 x-actor-id"}
    CheckCallerHeaders -->|是| RejectIdentity["拒绝并写入安全审计"]
    CheckCallerHeaders -->|否| ResolveIdentity["resolve_token 构建 AuthContext"]
    ResolveIdentity --> ActAs{"是否存在委派引用"}
    ActAs -->|是| LoadDelegation["加载委派并校验 tenant"]
    ActAs -->|否| SiteScope["绑定 ALLOWED_SITES"]
    SiteScope --> IdempotentCheck{"是否为写请求"}
    IdemSkip --> IdempotentCheck
    IdemSkip --> Routes["业务路由"]
    IdempotentCheck -->|否| Routes
    IdempotentCheck -->|是| Idempotent["idempotency_middleware"]
    Idempotent --> Routes
```

**图源**
- [lib.rs:266-275](file://crates/qms-api/src/lib.rs#L266-L275)
- [middleware.rs:46-132](file://crates/qms-api/src/middleware.rs#L46-L132)
- [middleware.rs:201-287](file://crates/qms-api/src/middleware.rs#L201-L287)

### 请求上下文与认证注入

`req.ctx` 从 Axum 扩展中取出 `AuthContext`、`RequestId` 和 `ActAsDelegation`，并为处理器提供统一的 actor、tenant、审计追踪点。任何无法取到 `AuthContext` 的请求都会直接返回未认证错误。

| 字段 | 来源 |
|---|---|
| `actor` | `resolve_token` 从固定 Actor 表或会话视图中解析 |
| `tenant_id` | 认证上下文唯一确定，不在请求头中传播 |
| `session_id` | 仅人工会话路径设置 |
| `via` | `AGENT_TOKEN`、`SOURCE_TOKEN`、`SOURCE_B_TOKEN` 或 `SESSION` |
| `site_scope` | Actor 所在站点范围，通过任务本地变量限制 SQL 生效区域 |
| `request_id` | 最外层 `request_id_middleware` 生成 |
| `act_as` | 合法委派 UUID，经服务端委托表解析 |

**章节引用**
- [routes/mod.rs:47-128](file://crates/qms-api/src/routes/mod.rs#L47-L128)
- [middleware.rs:132-201](file://crates/qms-api/src/middleware.rs#L132-L201)
- [db.rs:16-28](file://crates/qms-api/src/db.rs#L16-L28)

### 幂等性语义

写请求若缺少 `Idempotency-Key` 头部，会立即被 `BAD_REQUEST` 拦截。对于带 key 的请求，中间件会：

1. 读取原始 Body；
2. 通过 `qms-kernel::idempotency::fingerprint` 计算 `method + path + bytes` 指纹；
3. 尝试 `ON CONFLICT DO NOTHING` 插入幂等键；
4. 若未成功申请，则对比已有指纹并返回冲突；
5. 若已存在可用成功响应，则以 `x-idempotent-replay` 原样返回；
6. 处理器成功后写入 `response_status` 和 `response_body`；
7. 非成功响应或写入失败时会释放未完成占位，使重试真正重新执行业务。

请求体还可携带 `dry_run: true`，此时只执行幂等判定而不会持久化成功结果。对于跨源事件，中间件还从负载中提取 `source_system` 和 `source_record_id`、`source_event_id`、`command_id`，从而让不同来源事件获得独立幂等作用域。

**章节引用**
- [middleware.rs:288-534](file://crates/qms-api/src/middleware.rs#L288-L534)

### 公开路径

`is_public_path` 只放行 `/health` 和 `/api/v1/auth/login`。其余接口都需要 Bearer 令牌，并且必须在后续 handler 中满足 `qms-kernel` 的门限和行为限制。

**章节引用**
- [middleware.rs:40-44](file://crates/qms-api/src/middleware.rs#L40-L44)
- [lib.rs:272-275](file://crates/qms-api/src/lib.rs#L272-L275)

## 配置中心详解

### 应用环境

`AppEnv` 有三种部署模式：

| 枚举值 | 输入别名 | 用途 |
|---|---|---|
| `Development` | `development`、`dev` | 允许演示 Actor 和令牌 |
| `Test` | `test`、`testing` | 集成测试默认值 |
| `Production` | `production`、`prod` | 拒绝演示凭据、关闭 demo 标志 |

**章节引用**
- [config.rs:15-48](file://crates/qms-api/src/config.rs#L15-L48)

### AppConfig 全量配置项

| 环境变量 | 说明 |
|---|---|
| `QMS_DATABASE_URL` | PostgreSQL 连接串，必需 |
| `QMS_APP_ENV` | `development`、`test` 或 `production` |
| `QMS_AGENT_TOKEN` | Agent 令牌 |
| `QMS_AGENT_ACTOR_ID` | Agent 固定 Actor UUID |
| `QMS_AGENT_TENANT_ID` | Agent 所属租户 |
| `QMS_SOURCE_TOKEN` | 第一源系统令牌 |
| `QMS_SOURCE_ACTOR_ID` | 源系统 Actor UUID |
| `QMS_SOURCE_TENANT_ID` | 源系统租户 |
| `QMS_SOURCE_B_TOKEN` | 第二源系统令牌 |
| `QMS_SOURCE_B_ACTOR_ID` | 第二源系统 Actor UUID |
| `QMS_SOURCE_B_TENANT_ID` | 第二源系统租户 |
| `QMS_SESSION_TTL_SECONDS` | 会话有效期，默认 3600 秒 |
| `QMS_OBJECT_STORE_ROOT` | 对象存储根目录，默认临时目录下的 `omni-qms-object-store` |
| `QMS_HTTP_HOST` | 服务监听主机，默认 `127.0.0.1` |
| `QMS_HTTP_PORT` | 服务监听端口，默认 `8080` |

所有令牌和租户均来自环境变量。`allow_seeded_demo` 由 `AppEnv` 推导，仅在非 production 模式下允许演示 Actor 参与认证。生产模式可通过 `AppConfig::production(...)` 显式构建，确保无任何预置令牌。

**章节引用**
- [config.rs:49-169](file://crates/qms-api/src/config.rs#L49-L169)

### 配置解析策略

- `from_env()` 要求 `QMS_DATABASE_URL` 存在，否则返回 `ConfigError::Missing`；`QMS_APP_ENV` 无效则返回 `ConfigError::Invalid`；
- `from_env_for_tests(database_url)` 供集成测试使用，把未知环境回退为 `Test`；
- `build(...)` 集中填充 Agent、源系统 A/B、会话 TTL、演示开关和对象存储根；
- `allow_seeded_demo` 只在非 `production` 时启用。

**章节引用**
- [config.rs:100-169](file://crates/qms-api/src/config.rs#L100-L169)

## 认证与会话详解

### 三类身份来源

认证服务支持两类“从环境配置注入的令牌”，以及一类“请求携带的不透明会话令牌”。

| 身份类型 | 来源 | Actor 类别 | 示例 `via` |
|---|---|---|---|
| Agent | `QMS_AGENT_TOKEN` | `IdentityKind::Agent` | `AGENT_TOKEN` |
| 源系统 A | `QMS_SOURCE_TOKEN` | `IdentityKind::System` | `SOURCE_TOKEN` |
| 源系统 B | `QMS_SOURCE_B_TOKEN` | `IdentityKind::System` | `SOURCE_B_TOKEN` |
| 人工账号 | `Authorization: Bearer ...` | `Human` | `SESSION` |

人工 Session Token 会先对原始 token 做 SM3 摘要，再通过存储过程 `qms_session_resolve` 查询存活会话。只有 `AUTHENTICATION` 阶段的 Bearer Token 会被读取；`Tenant`、`Actor` 和站点权限一律由服务端 Actor 表和会话视图提供。

**章节引用**
- [auth.rs:19-42](file://crates/qms-api/src/auth.rs#L19-L42)
- [auth.rs:155-329](file://crates/qms-api/src/auth.rs#L155-L329)

### 固定 Actor 与安全兜底

`load_fixed_actor` 使用 `begin_tenant` 打开事务，并通过 `tenant_id` 与 `id` 双重匹配 Actor。它会检查：

1. Actor 是否存在；
2. `active` 标志；
3. `kind` 是否匹配预期；
4. 是否处于 `DEMO_CREDENTIAL_REJECTED` 保护范围；
5. 最高门限 Gate 能否被 `Gate::parse` 解析；
6. 角色与允许源系统集合是否有效。

**章节引用**
- [auth.rs:103-152](file://crates/qms-api/src/auth.rs#L103-L152)

### 人工登录与会话恢复

`login` 从 `qms_login_lookup` 查询凭据，先判断演示标记，再用 Argon2id 校验密码，随后检查 `active`。通过后：

1. 生成不透明 Session Token；
2. 生成 `token_hash = SM3(token)`；
3. 计算 `expires_at = now + session_ttl_seconds`；
4. 插入 `sessions` 表；
5. 在同一个事务中追加 `SESSION_CREATED` 审计；
6. 返回 `token`、`expires_at`、`actor` 和 `session_id`。

`verify_actor_password` 提供电子签名前的二次认证，查询后立刻回滚事务，只在内存中比对哈希。

```mermaid
stateDiagram-v2
    [*] --> Unauthenticated
    Unauthenticated --> Validating : "登录或校验签名"
    Validating --> Denied : "凭证不存在或密码错误"
    Validating --> ExpiredOrInactive : "账号停用或演示令牌被拒绝"
    Validating --> Active : "验证成功"
    Active --> Suspended : "停止访问或令牌失效"
    Suspended --> Active : "重新启用"
    Denied --> Unauthenticated
    Active --> Unauthenticated : "令牌过期或会话清理"
```

**图源**
- [auth.rs:331-397](file://crates/qms-api/src/auth.rs#L331-L397)
- [auth.rs:399-418](file://crates/qms-api/src/auth.rs#L399-L418)

### 身份注入与站点范围

认证完成后，中间件将 `AuthContext` 放入请求扩展。随后把 `site_scope` 写入 `ALLOWED_SITES` 任务本地存储；`begin_tenant` 会把 `app.tenant_id` 和 `app.allowed_sites` 设为会话级配置，最终由数据库行级安全决定行可见性。

**章节引用**
- [middleware.rs:172-201](file://crates/qms-api/src/middleware.rs#L172-L201)
- [db.rs:40-65](file://crates/qms-api/src/db.rs#L40-L65)

## 错误处理规范

### 信封结构

平台错误响应必须是 `application/json`，字段包括：

| 字段 | 含义 | 是否必填 |
|---|---|---|
| `code` | 平台错误码 | 必填 |
| `message` | 人类可读消息 | 必填 |
| `details` | 结构化附加信息 | 可为 `null` |
| `request_id` | 请求链路标识 | 失败响应必填 |

常见 `code` 包括：

| 错误码 | HTTP 状态 | 典型场景 |
|---|---|---|
| `UNAUTHENTICATED` | 401 | 缺失 Bearer Token、会话无效、Actor 不存在 |
| `INVALID_CREDENTIALS` | 401 | 邮箱或密码不正确 |
| `SIGNATURE_PASSWORD_INVALID` | 401 | 电子签名密码不正确 |
| `DEMO_CREDENTIAL_REJECTED` | 401 | 生产环境使用演示令牌 |
| `ACTOR_INACTIVE` | 403 或 401 | Actor 停用 |
| `CALLER_CONTROLLED_IDENTITY_REJECTED` | 400 | 请求携带 `x-tenant-id`、`x-actor-id` |
| `IDEMPOTENCY_KEY_REQUIRED` | 400 | 写请求缺少幂等键 |
| `IDEMPOTENCY_KEY_CONFLICT` | 409 | 幂等键已被不同负载占用 |
| `IDEMPOTENCY_KEY_IN_PROGRESS` | 409 | 相同幂等键正在处理 |
| `VALIDATION_FAILED` | 422 | 输入校验失败 |
| `NOT_FOUND` | 404 | 记录不存在 |
| `DATABASE_ERROR` | 500 | 含 `sqlstate` 和约束信息 |
| `INTERNAL_ERROR` | 500 | 内部实现错误 |
| `REQUEST_FAILED` | 其他 | 未识别的错误路径兜底 |

### 异常响应自动生成

`request_id_middleware` 会取出下层响应体，若其不是平台信封，则用状态码对应的默认 `code` 和状态码原因构建 `{ code, message, details }`，再补上 `request_id`，同时改写 `Content-Type` 并移除长度头。若下层已提供信封但未带 `request_id`，也会被补齐。

```mermaid
flowchart TD
    Next["下层响应"] --> ReadBody["读取最多 MAX_BODY 字节"]
    ReadBody --> Classify{"状态码是否错误"}
    Classify -->|否| Forward["透传响应"]
    Classify -->|是| Envelope{"是否已有平台信封"}
    Envelope -->|否| BuildEnvelope["用状态码推断 code"]
    Envelope -->|是| KeepEnvelope["保留 code、message、details"]
    BuildEnvelope --> Inject["注入 request_id"]
    KeepEnvelope --> Inject
    Inject --> Rewrite["替换为 application/json"]
    Rewrite --> Response["返回错误响应"]
```

**图源**
- [middleware.rs:46-132](file://crates/qms-api/src/middleware.rs#L46-L132)
- [error.rs:60-121](file://crates/qms-api/src/error.rs#L60-L121)

**章节引用**
- [error.rs:1-121](file://crates/qms-api/src/error.rs#L1-L121)
- [middleware.rs:46-132](file://crates/qms-api/src/middleware.rs#L46-L132)

## 数据库事务与存储语义

### 租户事务

`begin_tenant(pool, tenant_id)` 会：

1. 以 `pool.begin()` 开启事务；
2. 通过 `set_config('app.tenant_id', ..., true)` 设置事务级租户；
3. 合并 `ALLOWED_SITES` 任务本地值为 `app.allowed_sites`；
4. 返回 `Tx`。

`true` 参数保证这些配置仅在事务内生效，避免连接池复用导致泄漏到后续无关查询。

**章节引用**
- [db.rs:40-65](file://crates/qms-api/src/db.rs#L40-L65)

### 追加审计链

`append_audit` 通过 `pg_advisory_xact_lock(hashtextextended("omni-qms-audit:{tenant}", 0))` 在同一租户内串行追加审计记录，防止并发写入分叉审计链。每次新增：

1. 获取上一个记录的 `seq` 与 `record_hash`；
2. 首次写入时使用 `genesis_hash(tenant_id)`；
3. 用 `qms_kernel::audit::AuditRecord` 生成规范化记录；
4. 一次性写入包括 `prev_hash` 和 `record_hash` 的整行；
5. 返回审计记录 ID。

审计记录还会链接 `object_type`、`object_id`、`request_id`、`correlation_id`，使平台诊断工具可以关联单个 HTTP 请求及其影响的资源。

**章节引用**
- [db.rs:113-196](file://crates/qms-api/src/db.rs#L113-L196)

### CloudEvents 与 Outbox

`cloudevent(...)` 生成包含 `specversion`、`type`、`subject`、`tenantid` 和 JSON data 的标准云事件骨架。`insert_outbox` 在事务中向 `outbox_messages` 写入 `PENDING` 状态消息，由 `qms-outbox-worker` 异步投递。这种“写事务内写 Outbox”的模式使业务变更和外发事件具备原子性。

**章节引用**
- [db.rs:198-234](file://crates/qms-api/src/db.rs#L198-L234)

### 对象存储语义

`ObjectStore` 使用 `tenant_id` 加 64 位十六进制内容摘要作为文件名：

- `put` 先校验摘要长度和字符；
- 若文件已存在且字节不同，返回 `ATTACHMENT_CONTENT_IMMUTABLE`；
- 相同字节是幂等的无操作；
- `get` 找不到文件时返回 `ATTACHMENT_CONTENT_MISSING`；
- 读取后的哈希仍需由上层与证据元数据中的哈希一致比较。

这与 qms-kernel 使用的 SM3 摘要形成端到端一致性：文件内容无法被匿名替换，也不因重试写入而产生副本。

**章节引用**
- [storage.rs:1-73](file://crates/qms-api/src/storage.rs#L1-L73)

### 迁移执行

`db.rs` 使用 `sqlx::migrate!("../../migrations").run(pool).await` 应用仓库根下的 `migrations/*.sql`。这是开发、测试和 CI 环境中创建表和行的统一入口，不应在业务 handler 中散落地执行建表语句。

**章节引用**
- [db.rs:226-234](file://crates/qms-api/src/db.rs#L226-L234)

## OpenAPI 文档与 Seed 初始化

### 公开 OpenAPI 文档

`/api/v1/openapi.json` 由路由上的 `GET /openapi.json` 映射。`openapi_document` 处理器直接把 `openapi::document()` 的结果序列化为 JSON。文档常量数组定义了路径、HTTP 方法、分类标签、摘要、路径参数和业务体是否需要请求体，使公开契约与代码路由保持一致，而不是手写维护。

文档生成的信任根是 `qms_kernel::objects` 注册表；只要内核注册的对象契约变更，公开文档应随之反映该版本契约。

**章节引用**
- [lib.rs:25-28](file://crates/qms-api/src/lib.rs#L25-L28)
- [openapi.rs:1-26](file://crates/qms-api/src/openapi.rs#L1-L26)
- [openapi.rs:27-170](file://crates/qms-api/src/openapi.rs#L27-L170)

### Seed 初始化

`seed.rs` 创建的所有 Actor 和记录都有明确的合成语义：

- `SeedOptions` 显式传入租户、Actor、Email、Password、源系统清单；
- 用户凭据用 `hash_password(password, actor_id.as_bytes())` 写入 `argon2id`；
- 受控文档内容由 `doc_no:version:title` 的 SM3 摘要构成；
- 审计链使用 `TENANT_GENESIS` 行为作为初始条目；
- 每类数据有独立插入辅助函数，便于测试组合和调试失败位置。

由于 seed 会明确标记演示 Actor，`AppConfig.allow_seeded_demo` 才能在生产模式中拒绝它们；若未正确配置，演示凭据会在认证阶段被明确拒绝。

**章节引用**
- [seed.rs:1-200](file://crates/qms-api/src/seed.rs#L1-L200)
- [config.rs:150-169](file://crates/qms-api/src/config.rs#L150-L169)

## 依赖关系分析

### 包级依赖

`qms-api` 依赖 Web、异步、数据库、加密和 `qms-kernel` 五条外部依赖：

| 依赖 | 用途 |
|---|---|
| `axum` | HTTP 路由、中间件与响应体系 |
| `tokio` | 异步运行时和 TCP 监听 |
| `sqlx` | PostgreSQL 连接池、迁移和类型安全查询 |
| `serde` / `serde_json` | 平台错误信封、OpenAPI、审计负载 |
| `chrono` | 会话过期与审计时间戳 |
| `uuid` | 请求、会话、Actor、租户和 Outbox 标识符 |
| `argon2` | 人工密码哈希 |
| `sm3` | 会话 Token 摘要、对象内容和审计链 |
| `base64` / `url` | 附件载荷与 URL 工具 |
| `thiserror` | 错误类型转换 |

`qms-kernel` 仅依赖序列化、UUID、时间和 SM3，明确不包含网络和数据库依赖，这使得内核可以在纯 Rust 单元测试中模拟质量规则和状态机。

```mermaid
graph LR
    Main["qms-api main.rs"] --> Router["lib.rs 路由"]
    Router --> Middle["middleware.rs"]
    Router --> Routes["routes/mod.rs"]
    Router --> OpenApi["openapi.rs"]
    Router --> Seed["seed.rs"]
    Middle --> Auth["auth.rs"]
    Routes --> Kernel["qms-kernel"]
    Auth --> Kernel
    Router --> Config["config.rs"]
    Router --> State["state.rs"]
    Router --> Error["error.rs"]
    Routes --> Db["db.rs"]
    Routes --> Storage["storage.rs"]
```

**图源**
- [Cargo.toml:24-44](file://crates/qms-api/Cargo.toml#L24-L44)
- [qms-kernel Cargo.toml:1-22](file://crates/qms-kernel/Cargo.toml#L1-L22)

### 运行时耦合

| 组件 | 耦合方式 | 风险 |
|---|---|---|
| 路由 → 中间件 | Axum 分层 | 中间件顺序改变会直接影响幂等性和认证边界 |
| 路由 → `qms-kernel` | 门限、授权、状态机和审计模型 | 领域规则变化会影响全部相关路由 |
| 中间件 → `db::begin_tenant` | 会话级租户配置 | 忘记包裹租户会导致 RLS 失效 |
| 认证 → 存储过程 | `qms_login_lookup`、`qms_session_resolve` | 存储过程变动需同步更新错误分支 |
| 审计 → `qms-kernel::audit` | `AuditRecord`、`genesis_hash` | 哈希不一致会破坏链校验 |
| 存储 → `qms-kernel::canonical::sm3_hex` | 内容摘要 | 摘要算法切换需要迁移既有附件 |

**章节引用**
- [db.rs:19-28](file://crates/qms-api/src/db.rs#L19-L28)
- [auth.rs:19-27](file://crates/qms-api/src/auth.rs#L19-L27)
- [routes/mod.rs:33-45](file://crates/qms-api/src/routes/mod.rs#L33-L45)

## 性能特征与建议

### 连接池与阻塞边界

默认连接池最大连接数为 10，获取超时为 10 秒。这意味着：

- 高并发写入时，多余请求可能等待连接而非立即失败；
- 数据库慢查询会拖满连接，应配合监控告警；
- 出列、Outbox 投递和人工批量导出应考虑单独线程或 Worker；
- 对象存储目前基于文件系统 `read`/`write`，不适合极高吞吐附件集群。

### 中间件开销

- 请求 ID 中间件会读取响应体，上限为 `MAX_BODY = 8 MiB`；大响应会增加内存峰值；
- 幂等中间件会对写请求至少两次读写 `idempotency_keys`：一次抢占、一次更新成功结果；
- 幂等指纹解析会解析请求 Body，因此超大请求体应先在传输层限制；
- `content-type`、`content-length` 和响应体均会被重组，适合大多数平台错误，但流式超大响应需额外评估。

### 数据库建议

- 幂等键表应按 `tenant_id + key` 建立强唯一索引；
- Outbox 表需要按 `status + tenant_id` 的查询索引；
- 审计表按 `tenant_id + seq` 查询，应保留排序性能；
- `begin_tenant` 已在事务内设置 `app.*` 配置，避免在每个查询里重复配置；
- 行级安全应成为租户隔离的强制边界，即使应用层也做了校验。

[本节为通用性能指导，不涉及具体文件行定位]

## 故障排查指南

### 未收到 x-request-id

检查请求是否到达最外层 `request_id_middleware`。若 Axum 直接返回 404、405 等底层错误，响应体会被中间件再次读取并包装成平台错误；如果响应体为空，会被退回空对象。

### 提示调用方不得控制身份

当请求头包含 `x-tenant-id` 或 `x-actor-id` 时，`auth_middleware` 会：

1. 写入 `SECURITY_CALLER_CONTROLLED_IDENTITY_REJECTED` 安全审计；
2. 返回 `CALLER_CONTROLLED_IDENTITY_REJECTED`；
3. 在 `details.rejected_header` 中标记具体头部。

这是有意设计，而不是配置错误。

### 演示凭据在生产环境被拒

`DEMO_CREDENTIAL_REJECTED` 出现在三个位置：

- Agent 或 Source A/B Token 走的是演示 Actor；
- 人工登录发现 `is_demo`；
- 会话解析后发现 `is_demo`。

检查 `QMS_APP_ENV` 与种子初始化是否混入了测试数据。

### 写请求报幂等键冲突

`IDEMPOTENCY_KEY_CONFLICT` 表示同一 key 使用了不同负载或不同源事件作用域。错误细节会同时返回 `existing_fingerprint`、`incoming_fingerprint` 以及两侧的作用域值，可用于确认上游重试是否修改了请求体。

### 附件写入报错

| 错误码 | 含义 | 排查方向 |
|---|---|---|
| `ATTACHMENT_CONTENT_IMMUTABLE` | 相同摘要写入不同字节 | 上游摘要计算错误或篡改证据 |
| `ATTACHMENT_CONTENT_MISSING` | 摘要存在但文件丢失 | 存储根路径不可读、权限不足或磁盘损坏 |
| `DATABASE_ERROR` | 含 `sqlstate` 与约束名 | 查看 Postgres 日志和索引 |

**章节引用**
- [middleware.rs:132-201](file://crates/qms-api/src/middleware.rs#L132-L201)
- [auth.rs:155-329](file://crates/qms-api/src/auth.rs#L155-L329)
- [middleware.rs:404-447](file://crates/qms-api/src/middleware.rs#L404-L447)
- [storage.rs:29-73](file://crates/qms-api/src/storage.rs#L29-L73)

## 扩展新路由的步骤

1. 在 `src/routes/` 下新增处理器模块，复用 `AppState`、`ApiResult`、`ReqCtx`、`deny_error`、`security_audit` 和 `authorize_action`。
2. 在 `routes/mod.rs` 增加模块声明，并决定是否引入新的提取器。
3. 在 `lib.rs` 的 `build_router` 内层 `api` 路由中注册 HTTP 方法、路径和 handler。
4. 在 `lib.rs` 最外层路由中使用 `.nest("/api/v1", api)` 和中间件链，不要手工嵌套到错误路径。
5. 在 `openapi.rs` 的 `ROUTES` 常量中增加路径、方法、tag、summary、path_params 和是否带请求体。
6. 如果需要写，确保 handler 调用 `begin_tenant`、追加审计，并把结果事件写入 `cloudevent` / `insert_outbox`。
7. 为新写接口补充幂等键校验：消费方必须添加 `Idempotency-Key` 头；若接口不支持幂等语义，应在文档中明确说明。
8. 在 `tests/` 中添加端到端用例，覆盖正常路径、演示模式、未认证、幂等冲突、租户隔离和 Outbox 回执。
9. 若涉及对象附件，使用 `ObjectStore::put`/`get`，并用 `qms_kernel::canonical::sm3_hex` 计算摘要。
10. 若新增全局配置，则在 `config.rs` 增加字段并在 `build` 中读取环境变量。

**章节引用**
- [lib.rs:29-265](file://crates/qms-api/src/lib.rs#L29-L265)
- [lib.rs:266-275](file://crates/qms-api/src/lib.rs#L266-L275)
- [routes/mod.rs:10-45](file://crates/qms-api/src/routes/mod.rs#L10-L45)
- [routes/mod.rs:129-200](file://crates/qms-api/src/routes/mod.rs#L129-L200)
- [openapi.rs:27-60](file://crates/qms-api/src/openapi.rs#L27-L60)
- [config.rs:100-169](file://crates/qms-api/src/config.rs#L100-L169)

## 结论

`qms-api` 的结构体现了“Web 表层与领域内核分离”的工程选择：路由、认证、租户事务、审计、幂等、Outbox 和 OpenAPI 集中在 `qms-api`，而对象契约、状态机、门限行为和确定性哈希集中在 `qms-kernel`。`main.rs` 只做连接池、监听和路由构建，`build_router` 显式表达中间件顺序，`config.rs` 把所有敏感信息和部署开关收敛到环境变量。

这套模型最关键的约束是：身份、租户和站点范围永远不能从请求头继承；写操作必须幂等；审计和 Outbox 必须落在事务内；失败响应必须有稳定信封；公开的 OpenAPI 必须由内核注册表派生。只要遵循这些规则，新增路由就会自然继承租户隔离、安全审计、幂等保护和可观测性。

[本节总结上述分析，不再引用具体文件]