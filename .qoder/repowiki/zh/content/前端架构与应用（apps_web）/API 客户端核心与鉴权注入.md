# API 客户端核心与鉴权注入

<cite>
**本文引用的文件**
- [client.ts](file://apps/web/src/shared/api/client.ts)
- [client.test.ts](file://apps/web/src/shared/api/client.test.ts)
- [qms.ts](file://apps/web/src/shared/api/qms.ts)
- [types.ts](file://apps/web/src/shared/types.ts)
- [wire.ts](file://apps/web/src/shared/api/wire.ts)
- [session.tsx](file://apps/web/src/shared/auth/session.tsx)
- [App.tsx](file://apps/web/src/App.tsx)
- [WorkbenchPage.tsx](file://apps/web/src/features/workbench/WorkbenchPage.tsx)
- [vite.config.ts](file://apps/web/vite.config.ts)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构与调用边界](#项目结构与调用边界)
3. [核心组件：API 客户端](#核心组件api-客户端)
4. [架构总览](#架构总览)
5. [详细机制分析](#详细机制分析)
6. [调用链路起点示例](#调用链路起点示例)
7. [依赖关系分析](#依赖关系分析)
8. [性能与并发特性](#性能与并发特性)
9. [错误排查指南](#错误排查指南)
10. [扩展新端点的封装步骤](#扩展新端点的封装步骤)
11. [与对象模型及 Schema 文档的引用关系](#与对象模型及-schema-文档的引用关系)
12. [结论](#结论)

## 引言

`client.ts` 是前端请求层的统一入口，负责把业务侧的函数调用转换为 HTTP 请求、附加鉴权头、解析平台错误信封以及执行 Schema 校验。它不直接感知具体业务流程，而是通过 `ApiClientOptions` 注入三个关键能力：基础地址、令牌来源和底层网络实现。这一设计使认证策略、重试配置、日志埋点和测试替换都可以集中在少数位置，而不需要侵入各个业务 hook。

## 项目结构与调用边界

请求层位于 `apps/web/src/shared/api/`，业务页面通过上层 `QmsApi` 等接口访问后端，而不是直接调用 `fetch`。基础 URL 在开发阶段由 Vite 代理处理；生产构建产物只保留相对路径 `/api`，由部署网关或反向代理转发到实际后端。

```mermaid
flowchart LR
    Feature["业务页面<br/>React Query Hook"] --> QmsApi["QmsApi 封装"]
    QmsApi --> Client["ApiClient.request"]
    Client --> Headers["Authorization / Idempotency-Key<br/>If-Match / Content-Type"]
    Client --> FetchLayer["fetch / fetchImpl"]
    FetchLayer --> DevProxy["Vite 开发代理"]
    FetchLayer --> ProdGateway["部署网关或反向代理"]
    DevProxy --> Backend["QMS 后端服务"]
    ProdGateway --> Backend
    Backend --> ErrorEnvelope["平台错误信封"]
    Backend --> BusinessData["业务数据响应"]
    Client --> Zod["Zod Schema 校验"]
```

**图表来源**
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)
- [vite.config.ts:1-20](file://apps/web/vite.config.ts#L1-L20)

当前 `request` 方法本身没有内置重试逻辑。应用级重放由 React Query 控制，而客户端只负责一次完整请求的生命周期：构造头部 → 发起请求 → 解析文本 → 判断成功 → 校验业务契约。

**本节来源**
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)
- [vite.config.ts:1-20](file://apps/web/vite.config.ts#L1-L20)

## 核心组件：API 客户端

`createApiClient` 返回一个轻量 `ApiClient` 对象，仅提供 `request`。所有跨领域横切关注点都在此实现：

| 横切点 | 实现位置 | 说明 |
|---|---|---|
| 基础 URL | `baseUrl` 参数 | 由创建方传入，业务调用点不应拼接服务器地址 |
| 鉴权头 | `getToken()` | 每次请求时动态读取，支持登录后即时更新 |
| 幂等键 | `idempotencyKey` | 对应 `Idempotency-Key` 请求头 |
| 版本控制 | `ifMatch` | 对应 `If-Match` 请求头 |
| 载荷序列化 | `body` | 未定义时使用无 `Content-Type`，否则强制 `application/json` |
| 取消信号 | `signal` | 透传给 `RequestInit`，便于路由切换或页面卸载取消请求 |
| 成功契约校验 | `schema` | 必须提供 zod schema，失败抛出契约类错误 |
| 网络失败 | HTTP 非 `ok` | 解析 `ApiErrorBody`，否则生成 `INVALID_ERROR_ENVELOPE` |
| 测试注入 | `fetchImpl` | 单元测试替换底层 fetch，避免真实网络 |

### 主要类型关系

```mermaid
classDiagram
    class ApiClient {
        +request(path, options) Promise
    }

    class RequestOptions {
        +method
        +body
        +idempotencyKey
        +ifMatch
        +schema
        +signal
    }

    class ApiClientOptions {
        +baseUrl
        +getToken
        +fetchImpl
    }

    class ApiError {
        +string code
        +number status
        +string requestId
        +unknown details
    }

    class ApiErrorBody {
        +string code
        +string message
        +details
        +string request_id
    }

    class ErrorResponseSchema {
        +code
        +message
        +details
        +request_id
    }

    ApiClient ..> RequestOptions : "接收"
    ApiClient ..> ApiClientOptions : "由工厂创建"
    ApiError --|> Error
    ApiError --> ApiErrorBody : "携带结构化错误"
    ErrorResponseSchema --> ApiErrorBody : "用于安全解析"
```

**图表来源**
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)
- [types.ts:1-200](file://apps/web/src/shared/types.ts#L1-L200)

**本节来源**
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)
- [types.ts:1-200](file://apps/web/src/shared/types.ts#L1-L200)

## 架构总览

整个请求流程可以划分为四层。

| 层级 | 职责 | 典型文件 |
|---|---|---|
| 业务界面层 | 发起用户操作、选择缓存键与查询策略 | [WorkbenchPage.tsx](file://apps/web/src/features/workbench/WorkbenchPage.tsx) |
| Query 层 | 声明式缓存、去重、生命周期与界面刷新 | React Query Hook |
| API 封装层 | 按资源暴露语义化函数 | [qms.ts](file://apps/web/src/shared/api/qms.ts) |
| 通用客户端层 | 鉴权、头部、URL、错误、Schema 校验 | [client.ts](file://apps/web/src/shared/api/client.ts) |

```mermaid
graph TB
    subgraph "UI 层"
        Workbench["工作区页面"]
        ObjectsSection["对象面板"]
        Session["会话上下文"]
    end

    subgraph "查询与状态层"
        ReactQuery["React Query"]
    end

    subgraph "API 封装层"
        QmsApi["QmsApi"]
    end

    subgraph "通用请求层"
        Client["ApiClient"]
    end

    subgraph "运行时环境"
        Proxy["Vite 代理"]
        Gateway["生产网关"]
    end

    subgraph "后端服务"
        PlatformAuth["认证端点"]
        DomainApis["资源端点"]
    end

    Workbench --> ReactQuery
    ObjectsSection --> ReactQuery
    ReactQuery --> QmsApi
    QmsApi --> Client
    Client --> Proxy
    Client --> Gateway
    Proxy --> PlatformAuth
    Proxy --> DomainApis
    Gateway --> PlatformAuth
    Gateway --> DomainApis
    Session -. "注入 getToken" .-> Client
```

**图表来源**
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)
- [qms.ts:1-31](file://apps/web/src/shared/api/qms.ts#L1-L31)
- [App.tsx:60-90](file://apps/web/src/App.tsx#L60-L90)

## 详细机制分析

### 请求构造

`request` 使用 `Headers` 构建头部集合。只有显式提供的字段才会设置，避免默认空值污染请求头：

| 输入选项 | 影响 | 触发条件 |
|---|---|---|
| `method` | 写入 `RequestInit.method` | 总是使用 |
| `body` | 序列化并写入 `Content-Type: application/json` | `body` 为 `undefined` 以外时 |
| `idempotencyKey` | 写入 `Idempotency-Key` | 该属性存在时 |
| `ifMatch` | 写入 `If-Match` | 该属性存在时 |
| `signal` | 透传至 `RequestInit.signal` | 该属性存在时 |
| `token` | 写入 `Authorization: Bearer` | `getToken()` 返回值非空 |

当前没有自动附加 `tenant_id`、`Actor-Id` 或 `Source-Token` 等头。这些上下文需要通过 `getToken` 或其他外部方式注入，或在不侵入业务调用点的前提下，通过外部包装函数完成。

**本节来源**
- [client.ts:41-73](file://apps/web/src/shared/api/client.ts#L41-L73)

### base URL 与代理策略

开发环境使用 Vite 本地代理：

| 路径前缀 | 目标 |
|---|---|
| `/api` | `process.env.E2E_API_BASE_URL ?? http://127.0.0.1:8080` |
| `/health` | `process.env.E2E_API_BASE_URL ?? http://127.0.0.1:8080` |

因此业务代码中的请求路径应保持相对形式，例如 `/api/v1/events/drafts`。客户端仅进行字符串拼接：`${baseUrl}${path}`。当 `baseUrl` 为空或不含尾随斜杠时，相对路径可直接生效。

需要注意，`vite.config.ts` 没有公开 `BASE_URL`、`ENV_PROXY` 等环境变量开关，也没有在生产模式下单独配置远程代理地址。若要改为生产环境变量驱动，应在构建系统或运行环境中确保浏览器发出的 `/api/*` 请求由部署网关正确转发。

**本节来源**
- [vite.config.ts:1-20](file://apps/web/vite.config.ts#L1-L20)
- [client.ts:60-65](file://apps/web/src/shared/api/client.ts#L60-L65)

### 鉴权头注入与令牌生命周期

令牌由 `getToken()` 回调获取。`SessionProvider` 持有持久化的令牌和当前 Actor 信息：

```mermaid
sequenceDiagram
    participant UI as "登录页或界面"
    participant Session as "SessionProvider"
    participant Qms as "QmsApi.login"
    participant Client as "ApiClient.request"
    participant Network as "后端认证接口"

    UI->>Session: login(credentials)
    Session->>Qms: POST /api/v1/auth/login
    Qms->>Client: request with credentials and schema
    Client->>Network: Authorization 未填充
    Network-->>Client: token 响应
    Client-->>Qms: LoginResponse
    Qms-->>Session: LoginResponse
    Session->>Session: 存储 token 并恢复当前用户
    UI->>Qms: GET /api/v1/auth/me
    Qms->>Client: request
    Client->>Client: 读取 getToken()
    Client->>Network: Authorization: Bearer token
    Network-->>Client: 当前 actor
    Client-->>Qms: Actor
    Qms-->>Session: Actor
```

**图表来源**
- [session.tsx:1-98](file://apps/web/src/shared/auth/session.tsx#L1-L98)
- [qms.ts:1-31](file://apps/web/src/shared/api/qms.ts#L1-L31)
- [client.ts:41-73](file://apps/web/src/shared/api/client.ts#L41-L73)

`getToken()` 是一个纯函数，这意味着：

- 不需要手动监听令牌变化后刷新客户端。
- 登录后再次请求即可读到新令牌。
- 退出登录后若未正确移除存储，已有客户端仍会继续读取旧令牌。

当前没有针对“actor”、“source token”或“tenant_id”的头。如果这些字段来自同一 session，则应将其组合进 `getToken()` 的实现中；如果来自不同凭证，则需要扩展 `ApiClientOptions` 或引入额外的上下文注入机制。

**本节来源**
- [session.tsx:25-75](file://apps/web/src/shared/auth/session.tsx#L25-L75)
- [client.ts:41-73](file://apps/web/src/shared/api/client.ts#L41-L73)

### 网络失败与平台错误信封解析

客户端把所有非 `response.ok` 的情况统一转为 `ApiError`：

1. 读取响应文本。
2. 尝试用内部 `errorSchema` 解析为平台错误信封。
3. 解析成功时，将 `code`、`message`、`details`、`request_id` 映射到 `ApiError`。
4. 解析失败时，生成 `INVALID_ERROR_ENVELOPE`，并从响应头读取 `x-request-id`，缺失时回退为 `unknown`。

| 字段 | 类型 | 说明 |
|---|---|---|
| `code` | string | 后端业务错误码，如租户隔离、签名拒绝等 |
| `message` | string | 人类可读消息，构造函数作为 `super(message)` 传递 |
| `details` | unknown | 可选字段级或上下文信息 |
| `requestId` | string | 调试追踪编号，优先使用响应体中的 `request_id` |
| `status` | number | HTTP 状态码 |

平台错误信封并不包含字段级错误数组；字段级错误目前被整体保留在 `details` 中。具体字段名应由后端约定，前端不进行猜测。

**本节来源**
- [client.ts:1-40](file://apps/web/src/shared/api/client.ts#L1-L40)
- [types.ts:140-152](file://apps/web/src/shared/types.ts#L140-L152)
- [client.test.ts:33-54](file://apps/web/src/shared/api/client.test.ts#L33-L54)

### 成功响应与 Schema 契约校验

成功响应必须携带 zod schema。如果没有提供 `schema`，会立即抛出普通 `Error`；如果响应数据不符合 schema，则抛出带有 `'errors.contract'` 消息的错误。该错误不会包含后端 `request_id`，适合区分“协议错误”和“网络错误”。

| 场景 | 结果 |
|---|---|
| 缺少 `schema` | 抛出 `Error` |
| 响应 JSON 与 schema 不匹配 | 抛出 `Error('errors.contract')` |
| 响应符合 schema | 返回已校验的 TypeScript 类型 |

`QmsApi.me` 是对原始响应的简单转换示例：它调用 `client.request`，再从 body 中提取 `actor`。这种封装使业务侧只需要关心 `Actor` 类型，无需理解认证模块的 wire 结构。

**本节来源**
- [client.ts:66-83](file://apps/web/src/shared/api/client.ts#L66-L83)
- [qms.ts:1-31](file://apps/web/src/shared/api/qms.ts#L1-L31)

### 在不侵入业务调用点的情况下附加请求上下文

现有 `ApiClient` 只支持通过 `options` 显式传入 `idempotencyKey` 和 `ifMatch`。要追加其余请求上下文，推荐以下三种方式，且都不需要修改每个业务 hook：

| 方案 | 适用场景 | 侵入范围 |
|---|---|---|
| 扩展 `ApiClientOptions` | 新增固定请求头 | 仅需更改工厂入口 |
| 外部包装函数 | 特定资源的 tenant_id、source-token | 只在 API 封装层改动 |
| 自定义 `fetchImpl` | 全局日志、监控、重试、拦截器 | 仅在创建客户端时注入 |

当前 `fetchImpl` 默认使用原生 `fetch`，测试用例也可以安全注入模拟实现。这使其成为注入全局拦截器的合适位置。

```mermaid
flowchart TD
    Start["业务调用 QmsApi 方法"] --> Wrap["外部包装或 fetchImpl"]
    Wrap --> ResolveContext["解析当前 Actor、租户、来源令牌"]
    ResolveContext --> Attach["附加 Context 相关请求头"]
    Attach --> BaseRequest["调用 ApiClient.request"]
    BaseRequest --> ValidateSchema{"Schema 校验是否通过"}
    ValidateSchema -->|"否"| ContractError["抛出 errors.contract"]
    ValidateSchema -->|"是"| Success["返回校验后的数据"]
```

**图表来源**
- [client.ts:41-83](file://apps/web/src/shared/api/client.ts#L41-L83)

**本节来源**
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)

## 调用链路起点示例

以事件列表为例，请求链如下：

```mermaid
sequenceDiagram
    participant Page as "WorkbenchPage"
    participant Query as "React Query useQuery"
    participant Qms as "QmsApi.listEvents"
    participant Client as "ApiClient.request"
    participant Server as "后端 /api/v1/events"

    Page->>Query: 注册 queryFn
    Query->>Qms: listEvents()
    Qms->>Client: request(path, options)
    Client->>Client: 附加 Authorization / Content-Type
    Client->>Server: 发出 HTTP 请求
    Server-->>Client: JSON 数据
    Client->>Client: Zod 校验
    Client-->>Qms: 类型化数据
    Qms-->>Query: 结果
    Query-->>Page: 渲染工作区
```

**图表来源**
- [WorkbenchPage.tsx:24-66](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L24-L66)
- [qms.ts:1-31](file://apps/web/src/shared/api/qms.ts#L1-L31)
- [client.ts:41-83](file://apps/web/src/shared/api/client.ts#L41-L83)

`App.tsx` 中 `QueryClient` 的默认重试全部关闭，意味着客户端抛出的错误会直接向上传播，而不是由 React Query 自动静默重试。这样可以避免网络失败造成重复写操作误判。

**本节来源**
- [App.tsx:60-90](file://apps/web/src/App.tsx#L60-L90)

## 依赖关系分析

```mermaid
graph LR
    types["types.ts"] --> client["client.ts"]
    client --> qms["qms.ts"]
    session["session.tsx"] --> qms
    App["App.tsx"] --> qms
    App --> session
    Workbench["WorkbenchPage.tsx"] --> qms
    wire["wire.ts"] -. "供业务 Schema 使用" .-> qms
```

**图表来源**
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)
- [qms.ts:1-31](file://apps/web/src/shared/api/qms.ts#L1-L31)
- [session.tsx:1-98](file://apps/web/src/shared/auth/session.tsx#L1-L98)
- [App.tsx:1-30](file://apps/web/src/App.tsx#L1-L30)

当前依赖方向清晰：业务页面依赖 `QmsApi`，`QmsApi` 依赖 `ApiClient`，`ApiClient` 依赖 zod、HTTP 和环境注入。没有出现从 `client.ts` 向上反向导入业务页面的循环依赖。

**本节来源**
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)
- [qms.ts:1-31](file://apps/web/src/shared/api/qms.ts#L1-L31)

## 性能与并发特性

| 方面 | 当前行为 | 建议 |
|---|---|---|
| 重试 | 客户端无重试；应用层 `retry: false` | 读操作可由 React Query 控制；写操作必须由幂等键保护 |
| 超时 | 未在客户端设置 `signal` | 对长耗时查询显式传入 `AbortSignal` |
| 请求去重 | 由 React Query 的 `queryKey` 管理 | 相同 key 的并发 read 只发一次请求 |
| 重复写入 | 仅当提供 `idempotencyKey` 时才向服务端标识 | 写入 mutation 应始终带幂等键 |
| 取消 | `signal` 可透传 | 路由切换和页面卸载时需取消活跃请求 |
| 基准 URL | 字符串拼接 | 保持 `baseUrl` 不含路径，避免双斜杠问题 |

`RequestOptions` 中的 `idempotencyKey` 是防止重复发送的核心字段。如果幂等键缺失，后端会把后续请求视为独立操作。当前 `qms.ts` 的 `login` 和 `me` 没有传入幂等键，因为它们属于认证流和只读用户描述；若业务要求严格，可在更高一层包装时补齐。

**本节来源**
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)
- [App.tsx:65-72](file://apps/web/src/App.tsx#L65-L72)

## 错误排查指南

### 401 令牌过期

表现特征为授权失败。排查顺序：

1. 确认 `getToken()` 返回非空值，否则不会出现 `Authorization` 头。
2. 确认登录成功后已通过 `storage.setItem` 保存令牌。
3. 检查 `session.tsx` 中 `useEffect` 是否因异步异常进入匿名态。
4. 注意 `LoginResponse.token` 是否正确落盘。
5. 若在测试中使用 `getToken: () => null`，401 会被当作正常鉴权分支，不会走真实后端。

当前客户端没有自动刷新令牌能力。令牌失效时应由上层捕获 `ApiError.code` 并引导重新登录或清理缓存。

### 403 租户隔离

`ApiError` 会携带后端 `code` 和 `message`，同时把 `details` 原样传出。若租户或 Actor 无法访问目标资源，通常会出现以下情况：

| 现象 | 检查点 |
|---|---|
| `code` 为租户相关错误码 | 查看 `ApiError.code` |
| `details` 包含资源范围 | 结合 `Actor` 的访问范围判定 |
| 缺少鉴权头 | 确认 `getToken()` 已注入 |
| 租户上下文为空 | 检查是否需要额外租户请求头 |

当前 `client.ts` 没有把 `x-request-id` 暴露给用户界面上的字段级错误。建议在错误边界或国际化翻译层展示该 ID，以便后端定位日志。

### 超时与重试

客户端不自动重试。如果后端慢查询导致请求长期挂起：

- 使用 `AbortController` 创建信号，并在页面离开或导航时取消。
- 在 `queryClient` 层面为只读查询开启适度重试。
- 不要对写入 mutation 启用隐式自动重试，除非对应的 `Idempotency-Key` 完全稳定。
- `signals` 仅在 `RequestInit` 中生效；若未来加入重试中间层，必须在取消后停止重试计时器。

### 重复请求去重

- 相同 `queryKey` 的查询请求由 React Query 合并。
- 相同 `mutationKey` + `idempotencyKey` 的请求在后端可被识别为幂等操作。
- `qms.ts` 当前没有给认证和只读接口添加幂等键，这是低风险操作，但不应推广到任意写入。
- 如果业务 hook 每次渲染都重新构造唯一 key，会导致去重失效。应使用稳定的 key 数组。

### 契约校验失败

当后端返回 2xx 但不符合 zod schema 时，会抛出普通错误，消息为 `errors.contract`。常见原因包括：

| 可能原因 | 处理方式 |
|---|---|
| wire 字段改名 | 更新对应 wire schema |
| 可选字段后端变为必填 | 调整 zod 规则 |
| 枚举值新增 | 更新 schema 而非隐藏报错 |
| 嵌套对象结构变化 | 分层维护 wire 与 domain 映射 |

由于该错误不包含 `request_id`，无法直接关联后端日志。建议在上层捕获后追加 `traceId` 或使用 `x-request-id`。

**本节来源**
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)
- [client.test.ts:1-67](file://apps/web/src/shared/api/client.test.ts#L1-L67)
- [session.tsx:30-65](file://apps/web/src/shared/auth/session.tsx#L30-L65)
- [qms.ts:1-31](file://apps/web/src/shared/api/qms.ts#L1-L31)

## 扩展新端点的封装步骤

添加一个新的资源端点时，只需依次处理以下几步。

```mermaid
flowchart TD
    Define["定义后端 wire schema"] --> WireFile["放入 wire.ts 或专用 schema 文件"]
    WireFile --> Types["补充 TypeScript 类型"]
    Types --> ApiFunction["在 qms.ts 新增语义化函数"]
    ApiFunction --> Options["指定 method、body、schema"]
    Options --> Auth{"是否需要幂等或 If-Match"}
    Auth -->|"写入操作"| Idem["添加 idempotencyKey"]
    Auth -->|"强一致性"| IfMatch["添加 ifMatch 版本号"]
    Idem --> Use["在 React Query Hook 中调用"]
    IfMatch --> Use
    Use --> Errors["捕获 ApiError 并显示提示"]
```

| 步骤 | 产出 | 注意事项 |
|---|---|---|
| 1 | wire schema | 使用 `looseObject` 允许后端新增字段 |
| 2 | domain 类型 | 放在 `types.ts` 或更贴近业务的模块 |
| 3 | `QmsApi` 方法 | 只暴露业务需要的参数和返回值 |
| 4 | `client.request` 选项 | 明确方法、body、schema |
| 5 | 幂等键 | 写入操作必须提供稳定 key |
| 6 | 版本号 | 覆盖写需提供 `ifMatch` |
| 7 | 取消信号 | 复杂查询传入 `signal` |
| 8 | 测试用例 | 验证错误信封、契约校验和请求头 |

新增端点时不要把 `baseUrl` 拼接到文件名或函数内，也不要直接调用 `fetch`。这样可以在未来替换为 `fetchImpl`、添加全局日志或调整鉴权策略。

**本节来源**
- [client.ts:41-83](file://apps/web/src/shared/api/client.ts#L41-L83)
- [qms.ts:1-31](file://apps/web/src/shared/api/qms.ts#L1-L31)
- [wire.ts:1-303](file://apps/web/src/shared/api/wire.ts#L1-L303)

## 与对象模型及 Schema 文档的引用关系

本文件聚焦请求层的构造、鉴权和错误契约。与以下相邻文档的关系如下：

| 主题 | 本文边界 | 相邻文档职责 |
|---|---|---|
| 数据与对象模型封装 | 不建模对象实体结构 | 负责 `Actor`、`Event`、`Containment` 等领域类型和序列化策略 |
| Schema 校验与 Wire 映射 | 负责调用时的 zod 契约绑定 | 负责 wire 字段到业务字段的逐项映射与宽松兼容 |
| 请求层 | 负责 HTTP 生命周期、鉴权头和错误信封 | 不决定数据结构含义 |

`qms.ts` 中的 `Actor` 和 `LoginResponse` 是两者交汇点：请求层只把它作为契约参数和返回值传递，真正的 wire 映射应保存在 Schema 文档和 wire schema 定义处。这样即使后端字段命名变化，也不需要逐个修改业务 hook。

**本节来源**
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)
- [qms.ts:1-31](file://apps/web/src/shared/api/qms.ts#L1-L31)
- [wire.ts:1-303](file://apps/web/src/shared/api/wire.ts#L1-L303)
- [types.ts:1-200](file://apps/web/src/shared/types.ts#L1-L200)

## 结论

`client.ts` 实现了最小且高内聚的请求基础设施：它承担 URL 拼接、鉴权头注入、平台错误信封解析、Zod 契约校验和测试注入，但没有越界承担业务语义。当前版本的关键限制是：

- 没有内置重试、超时和取消控制器，需要在业务层补充。
- 没有自动附加租户、Actor、Source Token 等头，需通过 `getToken` 或外部包装完成。
- 幂等性完全依赖调用方提供 `idempotencyKey`。
- 成功响应契约错误不包含 `request_id`，不利于定位后端日志。

在扩展现有端点时，应继续坚持“业务 hook 不直接发请求、不调用 fetch、不拼 base URL”的分层原则，使鉴权、错误格式和网络实现变更保持在 `client.ts` 及其附近位置。