# 平台能力、健康检查与 OpenAPI

<cite>
**本文引用的文件**
- [main.rs](file://crates/qms-api/src/main.rs)
- [lib.rs](file://crates/qms-api/src/lib.rs)
- [middleware.rs](file://crates/qms-api/src/middleware.rs)
- [openapi.rs](file://crates/qms-api/src/openapi.rs)
- [routes/mod.rs](file://crates/qms-api/src/routes/mod.rs)
- [platform.rs](file://crates/qms-api/src/routes/platform.rs)
- [actors.rs](file://crates/qms-api/src/routes/actors.rs)
- [auth.rs](file://crates/qms-api/src/auth.rs)
- [config.rs](file://crates/qms-api/src/config.rs)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [端点详解](#端点详解)
6. [依赖分析](#依赖分析)
7. [性能考虑](#性能考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录](#附录)

## 简介

该文档描述 OMNI-QMS 平台能力与基础设施的 REST API，重点覆盖以下内容：

- 服务存活与健康检查。
- 运行时动态生成的 OpenAPI 规范及本地端点的映射关系。
- 平台能力发现，即可用 Actor 清单。
- 通过站点范围设置代理主体的资源访问边界。
- 中间件链的顺序：请求标识 → 认证 → 幂等性 → 路由。
- 各端点返回字段、错误码及 curl 调用示例。
- 基于 OpenAPI 自动生成前端 Client 的工作流程。

健康检查位于 `/api/v1` 分组之外，因此不受租户约束；所有业务端点均经过认证、隔离与授权链保护。

## 项目结构

服务器入口使用 Tokio 启动异步事件循环，读取环境变量配置并建立数据库连接池。路由由 `qms_api::build_router` 构建，外层注册全局中间件，内层聚合全部业务路由模块。OpenAPI 文档处理器从内核对象注册表中生成 JSON 响应。

```mermaid
graph TB
    Main["HTTP 服务入口<br/>监听 TCP 端口"] --> BuildRouter["构建 Router<br/>注册中间件与路由"]
    BuildRouter --> Health["健康检查 GET /health"]
    BuildRouter --> ApiGroup["/api/v1 路由组"]
    ApiGroup --> Middlewares["中间件链"]
    ApiGroup --> Openapi["GET /api/v1/openapi.json"]
    ApiGroup --> Actors["Actor 清单 GET /actors"]
    ApiGroup --> SiteScope["Actor 站点范围<br/>POST /actors/{id}/site-scope"]
    Middlewares --> RequestId["请求标识生成"]
    Middlewares --> Auth["Bearer 令牌解析与身份守卫"]
    Middlewares --> Idempotency["幂等与租户事务准备"]
    Middlewares --> Handlers["具体业务处理器"]
```

**图示来源**
- [main.rs:20-47](file://crates/qms-api/src/main.rs#L20-L47)
- [lib.rs:30-45](file://crates/qms-api/src/lib.rs#L30-L45)

**章节来源**
- [main.rs:1-48](file://crates/qms-api/src/main.rs#L1-L48)
- [lib.rs:1-45](file://crates/qms-api/src/lib.rs#L1-L45)

## 核心组件

### HTTP 服务与运行环境

服务从 `QMS_APP_ENV`、`QMS_DATABASE_URL` 以及一组可选的身份与存储配置中加载应用配置。默认监听地址为 `127.0.0.1:8080`，可通过 `QMS_HTTP_HOST` 和 `QMS_HTTP_PORT` 覆盖。日志会输出运行环境与行级安全强制说明。

### 应用状态

`AppState` 同时持有应用配置和数据库连接池。处理器通过 `State<AppState>` 获取共享资源，AuthContext 则承载服务端解析后的 Actor、租户 ID、站点范围与会话信息。

### 认证上下文

认证结果封装为 `AuthContext`，包含 Actor 实例、租户 ID、会话 ID、身份来源、站点范围。生产模式下禁止复用种子化的演示令牌；Agent 或源系统令牌必须通过环境变量提供，并映射到对应的固定 Actor。

**章节来源**
- [config.rs:70-169](file://crates/qms-api/src/config.rs#L70-L169)
- [auth.rs:20-45](file://crates/qms-api/src/auth.rs#L20-L45)
- [auth.rs:150-200](file://crates/qms-api/src/auth.rs#L150-L200)

## 架构总览

请求进入 Web 服务器后按以下顺序处理：

1. 最外层记录 `x-request-id`，并把非成功响应统一包装为平台错误信封。
2. `/health` 与登录路径作为公开路径直接放行。
3. 其余路径校验 Bearer 令牌，并将身份放入请求扩展。
4. 阻止客户端伪造 `x-tenant-id` 和 `x-actor-id`。
5. 根据 Act-As 头部加载服务器端委派引用。
6. 最终到达具体路由处理器。

```mermaid
flowchart TD
    Inbound["HTTP 请求"] --> Outer["外层请求标识中间件"]
    Outer --> Public{"是否属于公开路径"}
    Public -->|是| AllowPublic["放行 /health 或登录"]
    Public -->|否| Auth["认证中间件"]
    Auth --> TokenValid{"是否存在有效 Bearer 令牌"}
    TokenValid -->|否| Unauthorized["拒绝未认证请求"]
    TokenValid -->|是| Guard{"是否出现客户端控制的身份头"}
    Guard -->|是| IdentityRefused["拒绝来自客户端的 tenant/actor 控制"]
    Guard -->|否| Delegate["解析 Act-As 委派"]
    Delegate --> Route["进入业务路由"]
    AllowPublic --> Route
    Route --> Handler["平台、Actor、数据等业务处理器"]
```

**图示来源**
- [middleware.rs:35-100](file://crates/qms-api/src/middleware.rs#L35-L100)
- [middleware.rs:100-200](file://crates/qms-api/src/middleware.rs#L100-L200)

**章节来源**
- [middleware.rs:1-200](file://crates/qms-api/src/middleware.rs#L1-L200)

## 端点详解

### 健康检查

**端点**

- `GET /health`

该端点位于 `nest("/api/v1")` 之外，不经过租户限制与业务授权链，也不受平台错误信封之外的业务中间件约束。它直接查询数据库以验证可用性，并将结果转换为标准响应。

**请求参数**

无请求体。

**成功响应字段**

| 字段 | 类型 | 含义 |
|---|---|---|
| `status` | `string` | 正常时返回 `ok`，数据库不可用时返回 `degraded` |
| `database` | `string` | 数据库探测结果为 `ok` 或 `unavailable` |
| `service` | `string` | 服务名称，为 `omni-qms-api` |
| `env` | `string` | 当前运行环境，例如 `development`、`test` 或 `production` |

**HTTP 状态码**

| 状态码 | 含义 |
|---|---|
| `200 OK` | 健康且数据库可用 |
| `503 Service Unavailable` | 数据库不可用或服务退化 |

**curl 示例**

```bash
curl --silent --show-error "http://127.0.0.1:8080/health"
```

**错误行为**

健康检查本身不返回统一业务错误信封；当数据库连接失败时会返回 `503` 状态及退化状态的主体。上层 `request-id` 中间件会在遇到非成功响应时尝试写入统一的 `code`、`message`、`details` 和 `request_id` 字段。

**章节来源**
- [platform.rs:20-45](file://crates/qms-api/src/routes/platform.rs#L20-L45)
- [middleware.rs:30-100](file://crates/qms-api/src/middleware.rs#L30-L100)

### OpenAPI 规范

**端点**

- `GET /api/v1/openapi.json`

**用途**

该端点返回符合 OpenAPI 3.0 语义的平台契约 JSON。其内容并非静态快照，而是通过同一内核对象注册表与服务实际执行逻辑对齐的动态文档。`RouteDoc` 清单维护方法、路径、标签、摘要、路径参数以及是否需要请求体等信息。

**请求参数**

无请求体。

**成功响应**

响应内容为 `application/json`，顶层是合法 OpenAPI 文档值。文档应包含服务器、路径、操作、安全方案、公共错误结构与数据类型定义，其中 `/actors/{id}/site-scope`、`/actors` 以及其他已注册的十四个对象端点都应出现在运行时生成结果中。

**curl 示例**

```bash
curl --silent --show-error "http://127.0.0.1:8080/api/v1/openapi.json"
```

**本地端点对应关系**

| 开放文档条目 | 对应本地实现 |
|---|---|
| `/auth/login` | 人类登录处理器 |
| `/auth/me` | 当前认证上下文 |
| `/actors/{id}/site-scope` | 站点范围设置处理器 |
| `/contracts/objects/{name}` | 内核对象合约查询 |
| `/source-*` | 源系统事实、校正、删除、重放等 |
| `/sync-*` | 同步运行、新鲜度、责任矩阵 |
| `/objects/*` | 十六个已注册对象的运行时模型与记录接口 |
| `/health` | 不在 `/api/v1` 分组中的基础设施端点 |

前端可使用 `@hey-api/openapi-generator`、`openapi-typescript`、`swagger-js-codegen`、`openapi-ts` 或任意符合 OpenAPI 规范的代码生成器，对返回值进行 TypeScript 类型声明、请求函数封装以及请求前缀管理。

**章节来源**
- [lib.rs:30-40](file://crates/qms-api/src/lib.rs#L30-L40)
- [openapi.rs:1-60](file://crates/qms-api/src/openapi.rs#L1-L60)
- [openapi.rs:60-150](file://crates/qms-api/src/openapi.rs#L60-L150)

### 平台能力与对象清单

**端点**

- `GET /actors`

该端点用于发现当前平台可用的 Actor 集合。它与 `/actors/{id}/site-scope` 处于同一功能域：后者负责写入某个 Actor 的资源访问边界。

**适用权限**

调用方需要通过 Bearer 令牌完成认证；后续权限由服务端 Actor 的最大门限及对象动作授权共同决定。

**成功响应字段**

响应是一个包含可用 Actor 的集合，每个 Actor 至少暴露标识、显示名称、身份种类及与其相关的能力信息。

**curl 示例**

```bash
curl \
  --header "Authorization: Bearer <bearer-token>" \
  --silent --show-error \
  "http://127.0.0.1:8080/api/v1/actors"
```

**章节来源**
- [routes/mod.rs:30-40](file://crates/qms-api/src/routes/mod.rs#L30-L40)
- [openapi.rs:1-45](file://crates/qms-api/src/openapi.rs#L1-L45)

### Actor 站点范围

**端点**

- `GET /actors/{id}/site-scope`
- `POST /actors/{id}/site-scope`

站点范围用于限定某 Actor 可访问的工厂站点。该变更属于租户级配置，需要人类身份和质量总监角色，且不允许由受限范围的调用者或 Actor 自身修改。

**路径参数**

| 参数 | 位置 | 类型 | 必填 | 说明 |
|---|---|---|---|---|
| `id` | 路径 | UUID | 是 | 目标 Actor 标识，必须存在于当前租户 |

**请求体**

| 字段 | 类型 | 必填 | 说明 |
|---|---|---|---|
| `site_scope` | `string[]` | 是 | 站点字符串数组；空项会被拒绝，重复项将被去重 |
| `reason` | `string` | 是 | 变更原因，必须为非空白字符串 |
| `dry_run` | `boolean` | 否 | 为 `true` 时只返回预测结果且不提交数据库事务 |

**成功响应**

| 字段 | 类型 | 含义 |
|---|---|---|
| `actor_id` | string 或 UUID | 被设置的 Actor 标识 |
| `site_scope` | `string[]` | 新站点范围，已去重为空字符串过滤后的结果 |
| `reason` | `string` | 请求中提交的变更原因 |
| `dry_run` | `boolean` | 仅在干跑请求中返回，表示本次未持久化变更 |

**curl 示例**

```bash
curl \
  --header "Authorization: Bearer <bearer-token>" \
  --header "Content-Type: application/json" \
  --data-binary '{
    "site_scope": ["site-a", "site-b"],
    "reason": "导入首批供应商站点",
    "dry_run": true
  }' \
  --request POST \
  --silent --show-error \
  "http://127.0.0.1:8080/api/v1/actors/<actor-id>/site-scope"
```

**拒绝场景**

| 业务错误码 | 触发条件 |
|---|---|
| `SITE_SCOPE_HUMAN_ONLY` | 调用身份不是人类 |
| `SITE_SCOPE_ADMIN_ONLY` | 调用者缺少质量总监角色 |
| `SITE_SCOPE_CALLER_SCOPED` | 调用者自身的站点范围受限 |
| `SITE_SCOPE_SELF_CHANGE_REFUSED` | Actor 试图修改自身站点范围 |
| `ACTOR_NOT_FOUND` | 目标 Actor 不存在于当前租户 |
| `INVALID_JSON` | 请求体格式不符合预期 |
| `UNAUTHENTICATED` | 缺少有效 Bearer 令牌或令牌无法解析 |

**审计行为**

每次站点范围变更都会写入审计链，包含原始范围、新范围与原因。被拒绝的高风险更改也会单独记录安全审计，以便在后续审计核验中出现。

```mermaid
flowchart TD
    Start["接收 Actor 站点范围请求"] --> Parse["解析 actor_id、site_scope 和 reason"]
    Parse --> Validate["校验 site_scope 元素与 reason"]
    Validate --> HumanCheck{"是否为人类身份"}
    HumanCheck -->|否| RefuseHuman["拒绝非人类身份"]
    HumanCheck -->|是| RoleCheck{"是否有质量总监角色"}
    RoleCheck -->|否| RefuseRole["仅质量总监可配置站点范围"]
    RoleCheck -->|是| ScopeCheck{"调用者是否自身受限"}
    ScopeCheck -->|是| RefuseCaller["受限调用者不能配置站点范围"]
    ScopeCheck -->|否| SelfCheck{"是否修改自身 Actor"}
    SelfCheck -->|是| RefuseSelf["Actor 不得修改自身站点范围"]
    SelfCheck --> DryRun{"是否启用 dry_run"}
    DryRun -->|是| DryRunResult["返回预测结果且不提交事务"]
    DryRun -->|否| UpdateDB["锁定 Actor 并更新站点范围"]
    UpdateDB --> AppendAudit["追加审计记录"]
    AppendAudit --> Commit["提交事务"]
    Commit --> Success["返回 actor_id、site_scope 与 reason"]
```

**图示来源**
- [actors.rs:20-155](file://crates/qms-api/src/routes/actors.rs#L20-L155)

**章节来源**
- [actors.rs:1-155](file://crates/qms-api/src/routes/actors.rs#L1-L155)
- [routes/mod.rs:120-190](file://crates/qms-api/src/routes/mod.rs#L120-L190)

### 通用错误信封

任何非成功响应最终可能被外层请求标识中间件包装为统一结构。

**错误字段**

| 字段 | 类型 | 说明 |
|---|---|---|
| `code` | `string` | 机器可读的错误分类，例如 `NOT_FOUND`、`BAD_REQUEST`、`UNAUTHENTICATED` |
| `message` | `string` | 面向开发者的人类可读消息 |
| `details` | 任意值 | 附加结构化细节；部分场景可能为 `null` |
| `request_id` | `string` | 请求生命周期内的唯一关联标识 |

**常用状态码**

| 状态码 | 常见错误码 | 场景 |
|---|---|---|
| `400 Bad Request` | `BAD_REQUEST`、`INVALID_JSON`、`CALLER_CONTROLLED_IDENTITY_REJECTED` | 参数无效或禁止传入客户端控制的租户/Actor 标识 |
| `401 Unauthorized` | `UNAUTHENTICATED`、`DEMO_CREDENTIAL_REJECTED` | 缺少令牌、令牌无效或生产模式拒绝演示凭证 |
| `403 Forbidden` | `FORBIDDEN`、`SITE_SCOPE_*` | 角色不足、Actor 已受限或拒绝的业务策略 |
| `404 Not Found` | `NOT_FOUND` | Actor 或对象不存在 |
| `405 Method Not Allowed` | `METHOD_NOT_ALLOWED` | HTTP 方法不支持 |
| `413 Payload Too Large` | `PAYLOAD_TOO_LARGE` | 请求体超过 8 MiB 限制 |
| `500 Internal Server Error` | `REQUEST_FAILED` | 内部异常 |
| `503 Service Unavailable` | — | 健康检查检测到数据库不可用 |

**章节来源**
- [middleware.rs:30-100](file://crates/qms-api/src/middleware.rs#L30-L100)

## 依赖分析

```mermaid
graph LR
    Main["服务启动 main.rs"] --> BuildRouter["路由构建 lib.rs"]
    BuildRouter --> Platform["平台处理器 platform.rs"]
    BuildRouter --> Actors["Actor 处理器 actors.rs"]
    BuildRouter --> OpenApi["OpenAPI 处理器 openapi.rs"]
    BuildRouter --> Middlewares["中间件 middleware.rs"]
    Middlewares --> Auth["认证 auth.rs"]
    Middlewares --> RoutesCommon["路由公共工具 routes/mod.rs"]
    Platform --> Database["数据库连接池"]
    Actors --> Database
    OpenApi --> Kernel["内核对象注册表 qms-kernel"]
```

**图示来源**
- [main.rs:20-47](file://crates/qms-api/src/main.rs#L20-L47)
- [lib.rs:30-45](file://crates/qms-api/src/lib.rs#L30-L45)
- [openapi.rs:1-60](file://crates/qms-api/src/openapi.rs#L1-L60)

**章节来源**
- [lib.rs:1-45](file://crates/qms-api/src/lib.rs#L1-L45)
- [main.rs:1-48](file://crates/qms-api/src/main.rs#L1-L48)

## 性能考虑

- 健康检查直接执行极简查询，适合容器就绪探针与负载均衡器探针。
- 认证解析发生在请求链路外部，避免每个业务处理器重复解析用户态令牌。
- 请求体上限为 8 MiB，避免过大载荷占用内存。
- 站点范围写入使用行锁读取旧范围并追加审计，保持审计记录与主数据在同一租户事务范围内。
- OpenAPI 文档从运行时对象注册表生成，可在频繁调用的网关缓存；注意缓存刷新策略需与部署版本一致。
- 若大量并发进行健康检查，确保数据库连接池容量能容忍探针风暴。

[本节为通用指导，不直接分析特定源码]

## 故障排查指南

| 现象 | 检查要点 |
|---|---|
| `/health` 返回 `503` | 查看 `QMS_DATABASE_URL`、数据库角色权限及行级安全配置 |
| 其他端点返回 `401` | 检查 `Authorization` 头是否为 `Bearer <token>`，确认 Agent 或源系统 token 已通过环境变量注入 |
| 返回 `CALLER_CONTROLLED_IDENTITY_REJECTED` | 客户端不应传入 `x-tenant-id` 或 `x-actor-id`，这些值必须由服务端解析 |
| 站点范围操作返回 `SITE_SCOPE_ADMIN_ONLY` | 当前人类 Actor 必须拥有质量总监角色 |
| 站点范围操作返回 `SITE_SCOPE_CALLER_SCOPED` | 调用 Actor 的自身站点范围已受限 |
| 站点范围操作返回 `SITE_SCOPE_SELF_CHANGE_REFUSED` | 不得修改自身 Actor 的站点范围 |
| 站点范围返回 `ACTOR_NOT_FOUND` | 校验 `{id}` 是否属于当前租户 |
| OpenAPI 与预期端点不一致 | 确认 `RouteDoc` 清单与路由注册位置是否同步，重新获取 `/api/v1/openapi.json` 而不是依赖本地缓存 |
| 调试困难 | 利用 `x-request-id` 追踪请求，结合审计链和平台错误信封定位问题 |

**章节来源**
- [middleware.rs:30-120](file://crates/qms-api/src/middleware.rs#L30-L120)
- [actors.rs:20-155](file://crates/qms-api/src/routes/actors.rs#L20-L155)
- [auth.rs:150-200](file://crates/qms-api/src/auth.rs#L150-L200)

## 结论

健康检查提供了独立于租户的生命周期探测点；OpenAPI 端点将后端能力与运行时对象注册表保持一致；Actor 列表与站点范围端点构成平台能力的发现与管理面；认证与委托机制确保租户与 Actor 身份不可由客户端伪造。建议运维在生产环境中禁用演示令牌、开启审计核验流程，并在 API 网关侧缓存 OpenAPI 响应。

[本节为总结，不直接分析特定源码]

## 附录

### 用 OpenAPI 生成前端 Client 的工作流程

1. 启动本地或测试环境服务并确认 `/health` 返回正常。
2. 拉取 `GET /api/v1/openapi.json`，保存到项目的 OpenAPI 定义文件。
3. 使用 `openapi-typescript` 生成类型，或使用 `@hey-api/openapi-generator` 生成请求函数、错误类型与序列化规则。
4. 将基础路径配置为服务实际入口，把 `/health`、`/openapi.json` 和业务路径区分处理。
5. 在请求拦截器中携带 `Authorization` 头，不要手动构造 `x-tenant-id` 与 `x-actor-id`。
6. 将 `x-request-id` 加入日志跟踪。
7. 通过 CI 校验 OpenAPI 文件是否发生变化，防止前后端契约漂移。

**章节来源**
- [openapi.rs:1-60](file://crates/qms-api/src/openapi.rs#L1-L60)