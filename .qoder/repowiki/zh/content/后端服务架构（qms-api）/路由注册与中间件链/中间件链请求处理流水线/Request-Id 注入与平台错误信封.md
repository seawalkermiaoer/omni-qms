# Request-Id 注入与平台错误信封

<cite>
**本文引用的文件**
- [middleware.rs](file://crates/qms-api/src/middleware.rs)
- [error.rs](file://crates/qms-api/src/error.rs)
- [lib.rs](file://crates/qms-api/src/lib.rs)
- [main.rs](file://crates/qms-api/src/main.rs)
- [Cargo.toml](file://crates/qms-api/Cargo.toml)
</cite>

## 目录

1. [文档目标与范围](#文档目标与范围)
2. [请求生命周期中的相关位置](#请求生命周期中的相关位置)
3. [Request-Id 中间件实现要点](#request-id-中间件实现要点)
4. [平台错误信封机制](#平台错误信封机制)
5. [错误体统一包装与回退逻辑](#错误体统一包装与回退逻辑)
6. [X-Request-Id 在错误响应中的追踪链路](#x-request-id-在错误响应中的追踪链路)
7. [典型输入输出示例](#典型输入输出示例)
8. [调试指南](#调试指南)
9. [常见故障点](#常见故障点)
10. [依赖关系与架构视图](#依赖关系与架构视图)
11. [结论](#结论)

---

## 文档目标与范围

本文面向 qms-api 的 HTTP 层使用者与维护者，解释两类跨切面能力：

| 能力 | 负责文件 | 关键常量或类型 |
| --- | --- | --- |
| 为每次请求生成并注入 `X-Request-Id` | [middleware.rs](file://crates/qms-api/src/middleware.rs) | `RequestId`、`request_id_middleware`、`MAX_BODY` |
| 把任意业务或框架错误转为统一 JSON 错误信封 | [error.rs](file://crates/qms-api/src/error.rs) | `ApiError`、`ApiResult<T>`、`body()` |
| 把两个能力组装到最外层 Router | [lib.rs](file://crates/qms-api/src/lib.rs) | `build_router()` |
| Axum 服务启动入口 | [main.rs](file://crates/qms-api/src/main.rs) | `run()` |
| 运行时依赖声明 | [Cargo.toml](file://crates/qms-api/Cargo.toml) | axum、serde_json、uuid、tokio |

该机制的设计目标是：任何一次失败调用都能被外部日志采集系统、网关、前端诊断面板通过一个短标识串唯一归集，而无需依赖进程 PID、线程 ID 或非稳定的连接句柄。

[无章节来源；本段仅说明文档范围]

---

## 请求生命周期中的相关位置

qms-api 使用 Axum 的中间件链组织横切逻辑。`build_router` 构建 API Router 后，通过 `Router::new().nest("/api/v1", api)` 挂载业务路由，再按从外到内的顺序添加三层中间件：

```mermaid
flowchart TD
    A["进入 Router"] --> B["idempotency_middleware"]
    B --> C{"是只读方法<br/>或公开路径？"}
    C -->|是| D["auth_middleware"]
    C -->|否| E["解析 Idempotency-Key"]
    E --> F["读取并指纹化请求体"]
    F --> G["尝试抢占幂等键记录"]
    G --> H{"是否已存在相同指纹？"}
    H -->|是且已提交| I["直接返回幂等缓存结果"]
    H -->|是但处理中| J["返回冲突状态码"]
    H -->|否| K["继续向下执行"]
    K --> L["auth_middleware"]
    D --> M["request_id_middleware"]
    L --> M
    M --> N["实际处理器"]
    N --> O["返回 Response"]
    O --> P["错误时包装错误信封<br/>并补入 X-Request-Id"]
```

**图表来源**
- [lib.rs:255-275](file://crates/qms-api/src/lib.rs#L255-L275)
- [middleware.rs:55-105](file://crates/qms-api/src/middleware.rs#L55-L105)
- [middleware.rs:320-534](file://crates/qms-api/src/middleware.rs#L320-L534)

中间件的注册顺序非常关键。`request_id_middleware` 位于 `from_fn` 调用中最内侧，也就是 Axum 理解的最外层；它既包裹鉴权中间件，也包裹业务 handler。因此：

- 所有经 `/api/v1/*` 进入的请求都会携带请求上下文中的 `RequestId`。
- 所有成功和失败响应都会在离开中间件时被观察。
- 鉴权、授权、SQL、对象操作等业务错误最终都经过该中间件，从而获得一致的错误信封和追踪标识。

**章节来源**
- [lib.rs:17-22](file://crates/qms-api/src/lib.rs#L17-L22)
- [lib.rs:255-275](file://crates/qms-api/src/lib.rs#L255-L275)
- [main.rs:12-48](file://crates/qms-api/src/main.rs#L12-L48)

---

## Request-Id 中间件实现要点

### 请求标识的创建方式

`request_id_middleware` 在每次请求进入时立即创建一个 v4 UUID，并将其放入 Axum 的 `extensions` 容器中。这个值不是从客户端原始内容推断的，而是服务器-side 生成，以保证不同重试、负载均衡转发、重试代理场景仍然保持一条完整的关联链路。

| 项目 | 行为 |
| --- | --- |
| 标识值 | v4 UUID |
| 存储位置 | Axum `RequestExtensions` |
| Rust 类型 | `crate::middleware::RequestId(pub Uuid)` |
| 是否可复制 | 是，`Clone`、`Copy` |
| 消费者 | 安全审计、幂等性冲突审计、错误信封注入、网关日志关联 |

### 请求头策略：无前缀即生成新的请求标识

当前实现遵循“优先复用客户端意图”的原则：

1. 如果请求已在 `X-Request-Id` 中提供标识，应优先保留原值。这有利于网关在重试或上游重放时维持同一跟踪号。
2. 如果未提供，则生成新的 v4 UUID。
3. 无论由谁提供，该值都要写入响应的 `X-Request-Id` 响应头。

需要特别注意的是：**请求阶段不会因格式非法而拒绝请求**。即使传入的头部无法构造合法 HeaderValue，也不会中断后续流程；只是响应中会缺少可写入的 `X-Request-Id` 头。这种容错是为了防止早期解析错误阻止正常业务错误返回。

**章节来源**
- [middleware.rs:18-22](file://crates/qms-api/src/middleware.rs#L18-L22)
- [middleware.rs:55-70](file://crates/qms-api/src/middleware.rs#L55-L70)

### 响应头写入与最外层约束

请求到达处理器后，中间件会在返回前对响应做统一处理。写入动作包括：

| 步骤 | 说明 |
| --- | --- |
| 析出响应部件 | 取出状态码、响应头与响应体 |
| 截断响应体 | 使用 `to_bytes(body, MAX_BODY)` 把流式 body 拉成字节序列 |
| 写入追踪头 | 把序列化后的请求标识写入响应头 `x-request-id` |
| 判断错误 | 以 `is_client_error()` 与 `is_server_error()` 判定是否进入错误信封逻辑 |
| 成功响应 | 删除 `Content-Length`，并以原始 bytes 重建响应体 |
| 失败响应 | 检查是否为平台错误信封，否则进行包装 |

由于该中间件位于最外层，**它能看到每一个 Handler 产生的响应**，包括未显式处理的原生错误、中间件提前返回的错误、以及 handler 中抛出的结构化 `ApiError`。这是它能保证“每个失败都有信封”的前提。

**章节来源**
- [middleware.rs:55-105](file://crates/qms-api/src/middleware.rs#L55-L105)

---

## 平台错误信封机制

### ApiError 的结构定义

`error.rs` 定义了唯一的平台错误结构体 `ApiError`，其字段含义如下：

| 字段 | 类型 | 必填语义 | 说明 |
| --- | --- | --- | --- |
| `status` | `axum::http::StatusCode` | 始终设置 | 对应 HTTP 状态码 |
| `code` | `String` | 始终设置 | 稳定、机器可读的错误码，例如 `NOT_FOUND` |
| `message` | `String` | 始终设置 | 面向排查的人类可读消息 |
| `details` | `serde_json::Value` | 默认为 `Null` | 可选的扩展信息，如 SQLSTATE、约束名、校验上下文 |

注意：`code`、`message`、`details` 是 Rust 结构体字段；它们会被序列化为同一 JSON 对象中的 key。此外，`request_id` **不属于** `ApiError` 本身，而是由 `request_id_middleware` 追加，以保持错误模型与追踪模型分离。

**章节来源**
- [error.rs:10-24](file://crates/qms-api/src/error.rs#L10-L24)

### 便捷构造函数覆盖的状态码

`ApiError` 提供了一组便于各模块调用的构造函数，每种默认绑定一种 HTTP 状态码：

| 构造函数 | 默认状态码 | `code` |
| --- | --- | --- |
| `bad_request` | `BAD_REQUEST` | 由调用方决定 |
| `unauthorized` | `UNAUTHORIZED` | 由调用方决定 |
| `forbidden` | `FORBIDDEN` | 由调用方决定 |
| `not_found` | `NOT_FOUND` | 由调用方决定 |
| `conflict` | `CONFLICT` | 由调用方决定 |
| `unprocessable` | `UNPROCESSABLE_ENTITY` | 由调用方决定 |
| `precondition_required` | `PRECONDITION_REQUIRED` | 由调用方决定 |
| `internal` | `INTERNAL_SERVER_ERROR` | 固定为 `INTERNAL_ERROR` |
| `validation` | `UNPROCESSABLE_ENTITY` | 固定为 `VALIDATION_FAILED` |
| `validation_details` | `UNPROCESSABLE_ENTITY` | 固定为 `VALIDATION_FAILED`，并附带 details |

这些构造函数让 handler、auth 层、storage 层、中间件都可以用同一种风格抛出错误，而不必在每个模块里手写状态码字符串。

**章节来源**
- [error.rs:26-73](file://crates/qms-api/src/error.rs#L26-L73)

### 错误体的序列化与 IntoResponse

`ApiError` 实现了 `IntoResponse`，把它当作 Axum handler 返回值时，会自动转换为：

- HTTP 状态码：来自 `self.status`
- Content-Type：`application/json`
- Body：由 `body()` 生成的三元组 `{ code, message, details }`

`body()` 不写入 `request_id`，因为该字段应由最外层中间件统一注入。这样设计使错误模型保持稳定，且不重复承担追踪职责。

**章节来源**
- [error.rs:74-102](file://crates/qms-api/src/error.rs#L74-L102)

### sqlx::Error 的统一转换

数据库错误没有裸泄露给客户端。`ApiError` 实现了 `From<sqlx::Error>`：

| sqlx 错误分支 | HTTP 状态码 | `code` | details |
| --- | --- | --- | --- |
| `RowNotFound` | `NOT_FOUND` | `NOT_FOUND` | 不包含额外 details |
| `Database(db)` | `INTERNAL_SERVER_ERROR` | `DATABASE_ERROR` | `sqlstate`、`constraint` |
| 其他 SQL 错误 | `INTERNAL_SERVER_ERROR` | 由 `internal` 推导 | 包含原始错误信息 |

这样可以让上层日志记录具体数据库状态，而对外暴露稳定的错误码。

**章节来源**
- [error.rs:104-121](file://crates/qms-api/src/error.rs#L104-L121)

---

## 错误体统一包装与回退逻辑

### 标准信封的期望形状

`request_id_middleware` 假定标准错误体具有以下三个字段：

| JSON Key | 类型 | 用途 |
| --- | --- | --- |
| `code` | String | 机器可读错误码 |
| `message` | String | 人类可读描述 |
| `details` | Value | 附加上下文，可为 `null` |

如果这三个字段都存在，则认为响应已经是平台错误信封，中间件不再改写 `code` 或 `message`，只检查并补齐 `request_id`。

### 非 JSON 或非信封响应的回退

当错误体不符合信封形状，或反序列化失败时，中间件使用降级策略：

1. 使用 `default_code(parts.status)` 把 HTTP 状态码映射为标准错误码。
2. 使用状态码的标准原因短语作为 `message`；若不可解析，则回退为 `request failed`。
3. 将 `details` 设为 `null`。
4. 如果没有 `request_id`，则插入本次生成的请求标识。
5. 强制设置 `Content-Type: application/json`。
6. 删除旧的 `Content-Length`，重新序列化整个对象并写回 body。

```mermaid
flowchart TD
    A["收到 Response"] --> B["解析为 Bytes，最大 MAX_BODY"]
    B --> C{"状态码属于客户端或服务端错误？"}
    C -->|否| D["删除旧 Content-Length"]
    D --> E["返回原始响应体"]
    C -->|是| F["尝试把 body 反序列化为 JSON"]
    F --> G{"已有 code、message、details？"}
    G -->|是| H["已是平台错误信封"]
    G -->|否| I["用 default_code 生成 code"]
    I --> J["用 canonical_reason 生成 message"]
    J --> K["details 设为 Null"]
    H --> L["是否已有 request_id？"]
    K --> L
    L -->|否| M["注入请求标识"]
    L -->|是| N["保持不变"]
    M --> O["设置 Content-Type: application/json"]
    N --> O
    O --> P["重新序列化为字节"]
    P --> Q["删除旧 Content-Length 并返回新 Response"]
```

**图表来源**
- [middleware.rs:55-105](file://crates/qms-api/src/middleware.rs#L55-L105)
- [middleware.rs:36-52](file://crates/qms-api/src/middleware.rs#L36-L52)

### 三种错误的统一外观

无论错误来自 handler、鉴权层、身份隔离、还是 SQL 层，调用方看到的结构都是一致的：

| 来源 | 原始错误 | 最终 JSON 信封 |
| --- | --- | --- |
| 记录不存在 | `ApiError::not_found(...)` | `{ code, message, details: null, request_id }` |
| 鉴权失败 | `ApiError::unauthorized(...)` | `{ code, message, details: null, request_id }` |
| SQL 查询报错 | `sqlx::Error::Database` | `{ code: DATABASE_ERROR, message, details: { sqlstate, constraint }, request_id }` |
| Axum 或其他未识别失败 | 原生 `Response` | `{ code: REQUEST_FAILED / BAD_REQUEST / ... , message, details: null, request_id }` |

**章节来源**
- [middleware.rs:36-105](file://crates/qms-api/src/middleware.rs#L36-L105)
- [error.rs:10-121](file://crates/qms-api/src/error.rs#L10-L121)

### MAX_BODY=8 MiB 截断保护

`MAX_BODY` 在 `middleware.rs` 中被定义为 8 MiB：

- 它在错误信封路径中使用，用于避免无限缓冲大 body。
- 它也在幂等中间件中复用，用于计算请求指纹和幂等快照。
- 当 `to_bytes` 失败时，错误信封路径会把 body 视为空字节序列，而不是让整个中间件 panic。

需要注意：附件上传端点明确禁用了 Axum 的默认 body limit，因为它需要承载 base64 证据。真正的上限由 `MAX_BODY` 承担。

**章节来源**
- [middleware.rs:21](file://crates/qms-api/src/middleware.rs#L21)
- [lib.rs:190-195](file://crates/qms-api/src/lib.rs#L190-L195)
- [middleware.rs:62-67](file://crates/qms-api/src/middleware.rs#L62-L67)

---

## X-Request-Id 在错误响应中的追踪链路

请求标识贯穿以下阶段：

1. `request_id_middleware` 创建或保留请求标识。
2. 鉴权中间件遇到伪造的 `x-tenant-id`、`x-actor-id` 时，使用该标识写入安全审计记录。
3. 幂等中间件发现幂等键冲突时，使用该标识写出 `SECURITY_IDEMPOTENCY_PAYLOAD_MISMATCH` 审计事件。
4. 错误信封路径检查并写入 `X-Request-Id` 响应头。
5. 调用方或网关通过该请求标识汇总日志、trace span、审计表、失败报告。

```mermaid
sequenceDiagram
    participant Client as "调用方"
    participant Middle as "request_id_middleware"
    participant Auth as "auth_middleware"
    participant Handler as "业务处理器"
    participant DB as "PostgreSQL"
    
    Client->>Middle: "HTTP 请求"
    Middle->>Middle: "创建请求标识并写入 extensions"
    Middle->>Auth: "继续调用下一个中间件"
    Auth->>Auth: "解析 Bearer 令牌并建立认证上下文"
    Auth->>Handler: "传递带上下文的请求"
    Handler->>DB: "执行业务查询"
    DB-->>Handler: "可能返回数据或错误"
    Handler-->>Auth: "返回 Result 或 Response"
    Auth-->>Middle: "向上返回 Response"
    Middle->>Middle: "截断响应体并检查错误状态"
    Middle->>Middle: "确保信封包含 request_id"
    Middle-->>Client: "Response + X-Request-Id 响应头"
```

**图表来源**
- [middleware.rs:55-105](file://crates/qms-api/src/middleware.rs#L55-L105)
- [middleware.rs:140-200](file://crates/qms-api/src/middleware.rs#L140-L200)
- [middleware.rs:466-534](file://crates/qms-api/src/middleware.rs#L466-L534)

### 典型入参 Request

一次失败调用通常具备以下入参特征：

| 请求头或属性 | 作用 | 缺失或错误的影响 |
| --- | --- | --- |
| `Authorization: Bearer <token>` | 提供认证令牌 | 返回 `UNAUTHENTICATED` |
| `X-Tenant-Id`、`X-Actor-Id` | 由客户端设置的头在本系统中被拒绝 | 直接返回 `CALLER_CONTROLLED_IDENTITY_REJECTED` |
| `X-Request-Id` | 请求追踪标识 | 未提供时服务端生成；非法值不会阻止请求，但可能导致响应头缺失 |
| `Idempotency-Key` | 写入端点必须携带 | 缺失时返回 `IDEMPOTENCY_KEY_REQUIRED` |
| `Content-Type` | 控制 content negotiation | 未设置为 `application/json` 时可能触发 `UNSUPPORTED_MEDIA_TYPE` |
| 请求体 | 携带业务参数 | 超过 `MAX_BODY` 时可能被截断为失败或空 payload |

**章节来源**
- [middleware.rs:106-205](file://crates/qms-api/src/middleware.rs#L106-L205)
- [middleware.rs:320-350](file://crates/qms-api/src/middleware.rs#L320-L350)

### 典型出参 Response

成功响应不会被强制改写 JSON，但会删除旧 `Content-Length` 并保持原有 body。

失败响应会满足以下条件：

| 条件 | 值 |
| --- | --- |
| 状态码 | 4xx 或 5xx |
| `Content-Type` | `application/json` |
| `X-Request-Id` | 请求期间使用的请求标识 |
| Body `code` | 由原错误信封或 `default_code` 推导 |
| Body `message` | 由原错误或 `canonical_reason` 回退 |
| Body `details` | 由原错误、数据库错误上下文或 `null` 填充 |
| Body `request_id` | 如缺失则注入，始终存在 |

**章节来源**
- [middleware.rs:74-105](file://crates/qms-api/src/middleware.rs#L74-L105)
- [error.rs:94-102](file://crates/qms-api/src/error.rs#L94-L102)

---

## 典型输入输出示例

下面描述三类典型失败路径。此处仅列出数据结构形态，不粘贴源码。

### 示例一：记录不存在

- 入参：有效 token、正确的租户和 actor 上下文、GET 请求。
- 处理器返回 `ApiError::not_found("NOT_FOUND", "...")`。
- 响应体包含稳定 `code` 与人类可读 `message`。
- `details` 为空。
- 响应头新增 `X-Request-Id`。
- 调用方可用该请求标识一次性搜索后端日志中的所有 SQL、审计、handler 行。

### 示例二：认证失败

- 入参：缺少 `Authorization` 或 Bearer 令牌无效。
- 鉴权中间件返回 `ApiError::unauthorized("UNAUTHENTICATED", "...")`。
- `message` 明确提示需要提供 bearer token。
- 错误仍经过 `request_id_middleware`，因此响应头携带请求标识。

### 示例三：数据库损坏或权限问题

- 入参：正常业务查询。
- SQL 抛出 `sqlx::Error::Database`。
- `ApiError::from(sqlx::Error)` 将其转为 `DATABASE_ERROR`。
- `details.sqlstate` 与 `details.constraint` 可用于进一步分类。
- 调用方无需解析内部 SQL 文本，只需读取稳定 `code`。

**章节来源**
- [error.rs:104-121](file://crates/qms-api/src/error.rs#L104-L121)
- [middleware.rs:120-140](file://crates/qms-api/src/middleware.rs#L120-L140)
- [middleware.rs:74-105](file://crates/qms-api/src/middleware.rs#L74-L105)

---

## 调试指南

### 从响应头定位一次失败调用

推荐在失败响应中先读取 `X-Request-Id`。这是全局唯一、跨日志组件、跨中间件的锚点。之后可用它过滤：

| 目标 | 使用方式 |
| --- | --- |
| handler 日志 | 按 `request_id` 筛选该次调用 |
| 安全审计事件 | 审计函数接收可空的请求标识，并可写入审计记录 |
| SQL 慢查询 | 结合调用时间窗与事务租户信息 |
| 幂等冲突记录 | 使用同一时间窗和错误码缩小范围 |
| 网关或前端错误报告 | 把 `X-Request-Id` 一起上报给监控平台 |

### 如何确认错误已被统一封装

如果观察到响应体是普通 HTML、Axum 默认错误页、或二进制数据，说明该响应并未走平台错误路径。常见原因包括：

- 错误发生在 `request_id_middleware` 外层之外，例如 Axum 监听层或基础设施拦截器。
- `Content-Type` 原本未被正确恢复，导致客户端解析错误。
- 上层代理对原始 body 做了二次编码。

此时应检查响应状态码和 `X-Request-Id` 是否存在，并对比中间件层的错误分支是否覆盖了该异常源。

**章节来源**
- [middleware.rs:55-105](file://crates/qms-api/src/middleware.rs#L55-L105)
- [error.rs:10-24](file://crates/qms-api/src/error.rs#L10-L24)

### 如何通过审计事件辅助定位

当请求携带被拒绝的身份头或幂等键冲突时，安全审计会以独立事务写入审计记录，并附带请求标识。因此，当网络层看不到 `X-Request-Id` 时，仍可回到 `audit_security` 写入的审计事件中进行归因。

**章节来源**
- [middleware.rs:140-205](file://crates/qms-api/src/middleware.rs#L140-L205)
- [middleware.rs:212-246](file://crates/qms-api/src/middleware.rs#L212-L246)

---

## 常见故障点

| 现象 | 可能原因 | 排查建议 |
| --- | --- | --- |
| 响应体不是 JSON | 原错误体不是平台错误信封，但被中间件回退重写；或上层代理篡改了 `Content-Type` | 检查状态码、`Content-Type`、`X-Request-Id`，确认错误是否来自平台错误路径 |
| 响应体被截断或丢失 | 响应体超过 `MAX_BODY` 或 `to_bytes` 失败 | 检查调用方返回体大小；附件端点已通过关闭默认限制交由 `MAX_BODY` 保护 |
| 没有 `X-Request-Id` 响应头 | 请求头中的 `X-Request-Id` 无法解析为合法 HeaderValue | 确认请求头符合 HTTP 头部规范；也可完全省略该头，由服务端生成 |
| 请求头被忽略但没有报错 | 非法 `X-Request-Id` 不会中断请求 | 不要把该头作为必需强校验项，除非有前置代理校验 |
| `details` 为空 | 错误由通用回退分支产生 | 查看 `code` 与 `message`；必要时让 handler 显式返回 `with_details(...)` |
| `content-type` 未正确解析 | 客户端未发送或发送了不支持的媒体类型 | 网关应统一设置 `application/json` |
| 同一幂等键被不同负载重用 | 幂等指纹不一致，触发冲突审计 | 检查 `existing_fingerprint` 与 `incoming_fingerprint` 差异 |

关于 `Content-Type`，需注意两件事：

1. 请求端应始终发送 `Content-Type: application/json`，以便 Axum 的路由和内容协商正确拒绝非法媒体类型。
2. 错误信封路径在包装后会强制把响应 `Content-Type` 置为 `application/json`，因此大多数平台错误响应是可被 JSON 解析器消费的。

关于 `MAX_BODY`，它同时承担两项职责：

- 防止错误信封路径中无限缓冲响应体。
- 配合幂等中间件限制请求体大小和指纹大小。

附件上传端点通过禁用默认提取器 body limit，把真正的大 body 保护交给 `MAX_BODY`，这是两者协同的关键点。

**章节来源**
- [middleware.rs:21](file://crates/qms-api/src/middleware.rs#L21)
- [middleware.rs:60-105](file://crates/qms-api/src/middleware.rs#L60-L105)
- [lib.rs:190-195](file://crates/qms-api/src/lib.rs#L190-L195)
- [error.rs:94-102](file://crates/qms-api/src/error.rs#L94-L102)

---

## 依赖关系与架构视图

qms-api 的错误与请求标识能力由以下 Rust crate 支撑：

| 组件 | 作用 |
| --- | --- |
| axum | 请求/响应、中间件、JSON 序列化、状态码、body 流 |
| serde_json | 错误信封与详情值的序列化 |
| uuid | 请求标识与幂等键相关 id 生成 |
| sqlx | 数据库错误，并被统一转换为 `ApiError` |
| tokio | 异步运行时 |

```mermaid
graph TB
    A["qms-api main"] --> B["Router.build_router"]
    B --> C["idempotency_middleware"]
    B --> D["auth_middleware"]
    B --> E["request_id_middleware"]
    E --> F["handler"]
    E --> G["platform error envelope"]
    G --> H["ApiError"]
    H --> I["json code,message,details"]
    E --> J["response headers"]
    J --> K["X-Request-Id"]
    H --> L["sqlx::Error conversion"]
```

**图表来源**
- [lib.rs:255-275](file://crates/qms-api/src/lib.rs#L255-L275)
- [middleware.rs:55-105](file://crates/qms-api/src/middleware.rs#L55-L105)
- [error.rs:10-121](file://crates/qms-api/src/error.rs#L10-L121)
- [Cargo.toml:24-38](file://crates/qms-api/Cargo.toml#L24-L38)

### 模块依赖方向

- `middleware.rs` 依赖 `error.rs` 的 `ApiError`、`State<AppState>`、`RequestId`、`MAX_BODY`。
- `error.rs` 仅依赖 Axum 和 `serde_json`，不反向依赖 middleware，因此错误模型可以被任何层安全使用。
- `lib.rs` 负责组合中间件、路由和状态，但不实现错误细节。

这样的分层使得未来更换错误渲染方式、增加新的错误码或迁移请求追踪字段时，影响面可控。

**章节来源**
- [middleware.rs:1-35](file://crates/qms-api/src/middleware.rs#L1-L35)
- [error.rs:1-10](file://crates/qms-api/src/error.rs#L1-L10)
- [lib.rs:12-16](file://crates/qms-api/src/lib.rs#L12-L16)
- [Cargo.toml:24-38](file://crates/qms-api/Cargo.toml#L24-L38)

---

## 结论

qms-api 的失败诊断能力建立在两个互相配合但职责分离的组件上：

1. `ApiError` 负责错误语义：状态码、稳定错误码、人类可读消息和可选详情。
2. `request_id_middleware` 负责横切关注点：请求标识、错误信封兜底、JSON 化回退、`X-Request-Id` 注入。

只要调用方能读取 `X-Request-Id` 并确认 `Content-Type` 为 `application/json`，就能把一次失败请求与其 SQL、审计、handler、鉴权日志归并为一次完整排障事件。实践中最需要警惕的是：非信封原生错误可能被回退包装、过大 body 被 `MAX_BODY` 保护截断，以及非法 `X-Request-Id` 请求头虽不阻断请求但仍可能造成响应头缺失。把这些边界纳入接口契约与测试用例，可以显著减少线上排障成本。

[无章节来源；本段为总结性内容，不分析具体代码行]