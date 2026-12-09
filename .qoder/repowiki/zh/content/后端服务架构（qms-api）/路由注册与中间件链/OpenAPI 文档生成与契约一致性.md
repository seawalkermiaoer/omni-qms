# OpenAPI 文档生成与契约一致性

<cite>
**本文引用的文件**
- [openapi.rs](file://crates/qms-api/src/openapi.rs)
- [lib.rs](file://crates/qms-api/src/lib.rs)
- [contract_openapi.rs](file://crates/qms-api/tests/contract_openapi.rs)
- [Cargo.toml](file://crates/qms-api/Cargo.toml)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖分析](#依赖分析)
7. [性能考虑](#性能考虑)
8. [常见问题排查](#常见问题排查)
9. [结论](#结论)
10. [附录：端到端使用示例](#附录端到端使用示例)

## 引言

OMNI-QMS 的公开 API 契约由运行时生成的 OpenAPI 文档承载。该机制有两个对外暴露点：根路径下的 `/openapi.json`，以及命名空间下的 `/api/v1/openapi.json`。两者共享同一份产物，避免维护手写 Swagger YAML 造成描述漂移。

设计的核心约束是：OpenAPI 文档不能手工编写后独立演进，它必须来自服务运行的事实来源。业务对象合约定义在 `qms-kernel` 的对象注册表中；HTTP 路由表定义在 `lib.rs` 的 `build_router`；而 HTTP 表面的文字化声明集中在 `RouteDoc` 常量数组中。因此，OpenAPI 生成器同时消费内核注册表和路由描述，把三者绑定在一起，使“运行行为”“路由配置”“文档描述”成为一份不可分割的契约。

本文将说明两个暴露点的实现、`RouteDoc` 字段设计、`document()` 构建流程、为什么必须以 kernel registry 为唯一真相来源、如何随 `routes/*.rs` 同步更新，并给出常见不一致问题的排查方式。

## 项目结构

`qms-api` 通过 `crate::openapi::document()` 直接返回一个 `serde_json::Value`，再由 Axum 处理器包装成 JSON 响应。路由注册发生在 `lib.rs` 的 `build_router` 中：

- `/openapi.json` 被注册到顶级路由器上。
- `/api/v1/*` 路径通过嵌套路由器引入全部业务路由。
- 顶层中间件链依次装配幂等性、认证和请求 ID。
- 所有租户级路由均位于 `/api/v1` 命名空间下，只有健康检查等少数端点在根层。

```mermaid
graph TB
    Client["客户端"] --> RootRouter["根路由器<br/>请求 ID / 认证 / 幂等中间件"]
    RootRouter --> OpenApiJson["GET /openapi.json"]
    RootRouter --> ApiV1["命名空间 /api/v1"]
    OpenApiJson --> Document["openapi.document()"]
    ApiV1 --> BusinessRoutes["业务路由与 openapi_document"]
    BusinessRoutes --> Document
    Document --> KernelRegistry["qms_kernel.objects.registry()"]
    Document --> RoutesConst["const ROUTES 数组"]
```

**图示来源**
- [lib.rs:25-31](file://crates/qms-api/src/lib.rs#L25-L31)
- [lib.rs:260-275](file://crates/qms-api/src/lib.rs#L260-L275)
- [openapi.rs:880-906](file://crates/qms-api/src/openapi.rs#L880-L906)

**章节来源**
- [lib.rs:1-31](file://crates/qms-api/src/lib.rs#L1-L31)
- [lib.rs:260-275](file://crates/qms-api/src/lib.rs#L260-L275)
- [openapi.rs:1-30](file://crates/qms-api/src/openapi.rs#L1-L30)

## 核心组件

### RouteDoc：集中描述 HTTP 表面

`RouteDoc` 是一个内部结构体，用于静态描述单个 HTTP 操作：

| 字段 | 类型 | 设计意图 |
|---|---|---|
| `path` | 静态字符串 | 路由模式占位符，例如 `/source-records/{id}`。它既是 OpenAPI `paths` 键，也是客户端代码解析路径参数的依据。 |
| `method` | 静态字符串 | 请求方法，包括 `get`、`post`、`put`、`patch`。同一个 `path` 可对应多个 `RouteDoc`。 |
| `tag` | 静态字符串 | OpenAPI 分组名称，例如 `identity`、`sync`、`events`、`objects`。标签决定工具界面和操作归类。 |
| `summary` | 静态字符串 | 面向开发者的人类可读摘要，不进入运行时逻辑，但构成 API 浏览体验。 |
| `path_params` | 参数名切片 | 列出路径中的动态占位符名称。这些名称会被放入 OpenAPI 操作的 `parameters` 列表。 |
| `request_body` | 布尔标志 | 标记该操作是否带有请求体。打开标记后，生成器会加入 `requestBody`，但不会推断具体 JSON Schema。 |

需要特别区分两类“真实来源”：

1. 路由是否生效，由 `lib.rs` 的 `route(...)` 调用实际决定。
2. 文档是否包含该操作，由 `ROUTE*` 数组中的条目决定。

这两处需要同步添加。如果只改路由而不加 `RouteDoc`，浏览器仍可访问接口，但 OpenAPI 不会记录该操作；反之，如果只加 `RouteDoc` 却不注册路由，OpenAPI 会描述一个不存在的方法或状态。

`ROUTE*` 数组目前覆盖身份、源系统记录、同步、事件、收容、CAPA、召回、审计、对象、Outbox、保留策略、验收门、产品谱系、合同制造、附件、导出、投递包等端点，并在末尾显式记录自身所在的 `/openapi.json` 路径。

**章节来源**
- [openapi.rs:11-26](file://crates/qms-api/src/openapi.rs#L11-L26)
- [openapi.rs:28-906](file://crates/qms-api/src/openapi.rs#L28-L906)

### openapi_document：暴露 OpenAPI 产物

`openapi_document` 是一个异步处理器，只做一件事：调用模块级 `crate::openapi::document()` 并把结果交给 `axum::Json`。没有额外验证、缓存或分支逻辑。

这意味着：

- 每次请求都会从 kernel 注册表重新推导对象 Schema。
- 版本号来自编译期 `CARGO_PKG_VERSION`。
- 文档始终是运行时最新的函数计算结果，而不是启动时一次性读取的文件。

### document：从内核注册表反推 Schema，再拼接路径

`document()` 是整个产物的入口，返回完整的 OpenAPI 3.1 结构。其构建流程如下：

1. 调用 `object_schemas()` 遍历 `objects::registry()`。
2. 为每个已注册对象复制其 JSON Schema，并向其插入 `x-qms` 扩展元数据。
3. 将预定义的 `Error` 和 `Actor` Schema 合并进 `components.schemas`。
4. 调用 `paths()`，用 `ROUTES` 数组逐条构造操作对象。
5. 拼装顶层 `openapi`、`info`、`servers`、`paths`、`components.securitySchemes` 和全局 `security`。

```mermaid
flowchart TD
    Start(["调用 document"]) --> ObjectSchema["遍历 objects::registry()"]
    ObjectSchema --> InsertXQms["向对象 Schema 插入 x-qms 元数据"]
    InsertXQms --> ErrorAndActor["追加 Error 和 Actor Schema"]
    ErrorAndActor --> BuildPaths["遍历 ROUTES 构建 paths"]
    BuildPaths --> AddParameters["根据 path_params 生成路径参数"]
    AddParameters --> AddResponses["添加常用错误响应引用"]
    AddResponses --> RequestBody{"request_body 是否为真"}
    RequestBody -->|"是"| MarkRequest["为 method 写入 requestBody"]
    RequestBody -->|"否"| SkipRequest["保留无请求体语义"]
    MarkRequest --> AssembleDocument["组装 openapi.json"]
    SkipRequest --> AssembleDocument
    AssembleDocument --> End(["返回 Value"])
```

**图示来源**
- [openapi.rs:748-812](file://crates/qms-api/src/openapi.rs#L748-L812)
- [openapi.rs:814-878](file://crates/qms-api/src/openapi.rs#L814-L878)
- [openapi.rs:880-906](file://crates/qms-api/src/openapi.rs#L880-L906)

### object_schemas：内核注册表的唯一真相来源

`object_schemas()` 以 `objects::registry()` 为输入，为每个对象完成以下工作：

- 调用对象的 schema 工厂函数，获取当前合约声明的 JSON Schema。
- 将 `states`、`initial_state`、`transitions`、`required_fields`、`traits`、`workflow_status`、`name`、`version`、`description` 和 `source_systems` 放进 `x-qms`。
- 把转换关系从 `(from, to)` 二元组展开为带字段的数组。
- 以对象名作为 Schema 引用键。

由于 `qms_kernel` 提供统一的对象注册表，OpenAPI 产物不需要手写十四种对象模型。新增一个对象只需要在内核注册表中实现其合约，Schema 和状态迁移信息就会自动进入文档。

测试用例 `openapi_document_publishes_all_fourteen_object_contracts` 断言文档必须包含所有 14 个对象 Schema，并且每个 Schema 都必须是非空 `required`、非空状态集合、初始状态和 transitions。这是防止内核契约与文档脱离的第一道防线。

### paths：按方法与路由模板拼装操作

`paths()` 负责把 `ROUTE*` 数组转换为 OpenAPI `paths` 映射：

- 对每个 `path_params` 元素，生成 `in: "path"`、`required: true`、类型为 `string` 的参数。
- 生成基础操作对象，包含 `tags`、`summary`、`parameters` 和一组通用响应。
- 当 `request_body` 为真时，写入 `application/json` 的请求体占位。
- 使用 `entry.or_insert_with` 保证同一 `path` 的多种 HTTP 方法共存。
- 以方法名为键，把操作挂载到对应路径对象下。

通用错误响应覆盖了 `400`、`401`、`403`、`404`、`409` 和 `422`，并将它们统一引用到 `#/components/schemas/Error`。因此，错误响应只是契约描述；真正返回什么仍然由服务端 handler、错误转换器和 RLS 会话处理逻辑决定。

需要注意，`requestBody` 目前只标记“有请求体”，并不会自动填入请求体的 JSON Schema。这是因为 HTTP handler 可能接受任意结构并交由领域逻辑校验，真正的请求/响应结构通常通过对象 Schema、`/contracts/objects/{name}` 或其他专用端点表达。

## 架构总览

下图展示两个文档暴露点之间的执行链路，以及它与内核注册表和路由表的关系。

```mermaid
sequenceDiagram
    participant Browser as "浏览器"
    participant Router as "Axum 路由器"
    participant Middleware as "认证与幂等中间件"
    participant Handler as "openapi_document"
    participant DocModule as "openapi.document"
    participant Registry as "qms_kernel.objects.registry"
    participant Output as "JSON 响应"

    Browser->>Router: "GET /openapi.json"
    Router->>Handler: "路由到 openapi_document"
    Handler->>DocModule: "document()"
    DocModule->>Registry: "读取对象合约与状态机"
    Registry-->>DocModule: "注册表条目"
    DocModule-->>Handler: "serde_json::Value"
    Handler->>Output: "包装为 axum::Json"
    Output-->>Browser: "OpenAPI 3.1 JSON"
```

**图示来源**
- [lib.rs:25-31](file://crates/qms-api/src/lib.rs#L25-L31)
- [lib.rs:260-275](file://crates/qms-api/src/lib.rs#L260-L275)
- [openapi.rs:880-906](file://crates/qms-api/src/openapi.rs#L880-L906)

## 详细组件分析

### 暴露点一：根路径的 /openapi.json

`lib.rs` 在顶部路由器上注册了：

```text
route("/openapi.json", get(openapi_document))
```

它的处理器直接委托给 `crate::openapi::document()`。这个设计的好处是：

- 根路径适合外部工具或快速调试访问。
- `/api/v1/*` 内的租户级资源受完整命名空间约束。
- 两个位置返回完全相同的 JSON，不会存在两份独立文档。

需要注意的是，认证中间件位于 `build_router` 外层，且中间件顺序为请求 ID、认证、幂等。因此，匿名访问 OpenAPI 端点也会经过认证层。`contract_openapi.rs` 明确断言匿名用户请求 `/api/v1/openapi.json` 应返回未认证状态码。

**章节来源**
- [lib.rs:260-275](file://crates/qms-api/src/lib.rs#L260-L275)
- [lib.rs:25-31](file://crates/qms-api/src/lib.rs#L25-L31)
- [contract_openapi.rs:114-124](file://crates/qms-api/tests/contract_openapi.rs#L114-L124)

### 暴露点二：命名空间下的 /api/v1/openapi.json

除根路径外，`build_router` 把所有租户路由挂进 `/api/v1`：

```text
Router::new().route("/health", ...)
              .nest("/api/v1", api)
```

因此 `/api/v1/openapi.json` 并非单独注册的新路由，而是 `/openapi.json` 处理器所生成的文档内容在另一个命名空间下的镜像。测试通过访问 `/api/v1/openapi.json` 验证：

- `openapi` 字段为 `3.1.0`。
- `info.version` 存在。
- `components.schemas` 包含所有对象。
- 至少覆盖 identity、source、sync、events、containment、capa、recall、audit、delegations、objects 等路径。
- 匿名访问返回未认证。

**章节来源**
- [lib.rs:260-275](file://crates/qms-api/src/lib.rs#L260-L275)
- [contract_openapi.rs:16-112](file://crates/qms-api/tests/contract_openapi.rs#L16-L112)

### RouteDoc 与 routes/*.rs 的双写要求

`lib.rs` 的 `build_router` 通过 `.route(path, get(handler).post(handler)...)` 声明真实路由；`openapi.rs` 的 `ROUTES` 数组声明文档路由。两者的路径字符串、方法名、`{param}` 占位符必须保持同义。

| 变更场景 | lib.rs | openapi.rs ROUTES | 风险 |
|---|---|---|---|
| 新增 GET 端点 | 新增 `route` | 新增一条 `RouteDoc` | 忘记加条目会导致文档缺失 |
| 把 POST 改成 PUT | 修改方法链接 | 修改 `method` | 客户端会调用错误方法 |
| 把 `{id}` 重命名为 `{record_id}` | 改路由占位符 | 改 `path_params` | 参数名与路由不再一致 |
| 新增请求体 | 不改即可 | 把 `request_body` 设为 `true` | 否则客户端 SDK 不会附带请求体 |
| 移动分组 | 不改路由 | 更改 `tag` | 文档标签与实际语义脱节 |

注意，`/openapi.json` 本身也登记在 `ROUTES` 中，其 tag 为 `contracts`，路径参数为空，且不携带请求体。

**章节来源**
- [lib.rs:33-258](file://crates/qms-api/src/lib.rs#L33-L258)
- [openapi.rs:28-906](file://crates/qms-api/src/openapi.rs#L28-L906)

### 为什么 kernel registry 是唯一真相来源

OpenAPI 的 `components.schemas` 不复制具体 JSON 模型文本，而是调用内核对象注册的 schema 工厂函数。这带来三个关键保障：

1. **Schema 与运行时不变量同源**：对象类型、属性、必填字段、默认状态都由内核定义，文档只能转述。
2. **状态机和转换不会被手误覆盖**：`states`、`initial_state`、`transitions` 都来自注册表，而不是手写注释。
3. **多版本对象可以同时发布**：每个注册对象自带 `name` 和 `version`，可在同一文档中共存不同版本。

测试 `openapi_document_matches_the_served_object_contract` 进一步要求：文档中的 `QualityEvent` Schema 必须在 `required`、`states`、`initial_state`、`transitions` 和 `workflow_status` 上与 `/api/v1/contracts/objects/QualityEvent` 保持一致。

这个对比很关键——`/contracts/objects/{name}` 是直接读取内核合约的运行接口，而 `components.schemas` 是文档中的静态视图。把两者放在同一份集成测试中，可以尽早发现“文档仍停留在旧版本”的问题。

```mermaid
flowchart LR
    Kernel["qms_kernel 对象合约"] --> SchemaFactory["schema 工厂函数"]
    Kernel --> StateMachine["states / initial_state / transitions"]
    SchemaFactory --> DocumentSchema["components.schemas"]
    StateMachine --> XQms["x-qms 扩展元数据"]
    DocumentSchema --> OpenApi["openapi.json"]
    StateMachine --> OpenApi
    OpenApi --> ContractEndpoint["/contracts/objects/{name}"]
    ContractEndpoint --> OpenApi
```

**图示来源**
- [openapi.rs:748-812](file://crates/qms-api/src/openapi.rs#L748-L812)
- [contract_openapi.rs:126-134](file://crates/qms-api/tests/contract_openapi.rs#L126-L134)

**章节来源**
- [openapi.rs:748-812](file://crates/qms-api/src/openapi.rs#L748-L812)
- [contract_openapi.rs:126-134](file://crates/qms-api/tests/contract_openapi.rs#L126-L134)

## 依赖分析

`qms-api` 通过 `Cargo.toml` 的 `[dependencies]` 引入 `qms-kernel`、`axum`、`serde_json`、`sqlx`、`uuid`、`chrono` 及其他库。OpenAPI 子系统仅依赖 `serde_json` 构造值对象、`qms_kernel::objects` 获取注册表，以及 `axum` 暴露响应格式。

```mermaid
graph TB
    QmsApi["qms-api"] --> Axum["axum"]
    QmsApi --> SerdeJson["serde_json"]
    QmsApi --> QmsKernel["qms-kernel"]
    QmsKernel --> ObjectsRegistry["objects 注册表"]
    QmsApi --> OpenApiMod["openapi 模块"]
    QmsApi --> LibModule["lib 路由模块"]
    OpenApiMod --> ObjectsRegistry
    LibModule --> OpenApiMod
```

**图示来源**
- [Cargo.toml:1-44](file://crates/qms-api/Cargo.toml#L1-L44)
- [openapi.rs:6-9](file://crates/qms-api/src/openapi.rs#L6-L9)
- [lib.rs:10-18](file://crates/qms-api/src/lib.rs#L10-L18)

### 主要依赖关系

| 组件 | 依赖 | 作用 |
|---|---|---|
| `openapi::document` | `qms_kernel::objects` | 读取对象合约、Schema、状态机、元数据 |
| `openapi::paths` | `const ROUTES` | 枚举整个 HTTP 表面 |
| `lib::openapi_document` | `crate::openapi::document` | 封装成 Axum JSON 响应 |
| `lib::build_router` | Axum 路由、中间件、所有 `routes` 模块 | 声明实际执行的端点 |
| 集成测试 | `qms_kernel::objects::OBJECT_NAMES` | 确保文档与内核对象数量一致 |

当前设计避免了循环依赖：`openapi.rs` 只读内核注册表，不反向依赖业务路由；`lib.rs` 负责连接 Axum 与路由处理器；`openapi` 模块由 `lib` 显式 `pub mod` 导出。

**章节来源**
- [Cargo.toml:24-43](file://crates/qms-api/Cargo.toml#L24-L43)
- [openapi.rs:6-9](file://crates/qms-api/src/openapi.rs#L6-L9)
- [lib.rs:10-18](file://crates/qms-api/src/lib.rs#L10-L18)

## 性能考虑

当前实现每次请求都重新运行 `document()`，其中：

- 遍历内核注册表生成对象 Schema。
- 遍历 `ROUTES` 数组构造 paths。
- 构造公共错误响应集合。

这对正常请求而言成本很低，因为注册表和路由描述都是编译期静态数据；真正的开销来自 JSON 序列化。若将来注册表规模增长明显，可以考虑以下优化方向：

1. 在应用初始化时生成一次文档缓存，并提供刷新策略。
2. 分离热路径 `paths()` 与冷路径对象 Schema。
3. 仅在部署发布时更新文档缓存，避免频繁重建。
4. 对 `components.schemas` 做增量更新，而不是每次替换整个对象映射。

不过，当前简单实现的优点是可预测、易调试、难以出现“缓存版本滞后”类问题。对于中等规模的注册表，这是合理权衡。

[本节为一般性指导，不直接分析具体源码行]

## 常见问题排查

### 文档缺失某个端点

**症状**：浏览器能访问 `/api/v1/events/{id}/transition`，但 `/api/v1/openapi.json` 的 `paths` 中没有该键。

**原因**：

- `lib.rs` 中已经注册路由，但 `ROUTES` 缺少对应条目。
- `ROUTES` 中条目使用了不同的 `path` 字符串。
- 方法名大小写不一致，例如写成 `"GET"` 而非 `"get"`。

**排查步骤**：

1. 在 `lib.rs` 中搜索实际路径。
2. 在 `ROUTES` 中搜索相同路径。
3. 确认 `method` 小写且与 Axum 调用一致。
4. 让 `contract_openapi.rs` 中已有的路径断言失败，会得到具体缺失路径消息。

### tag 分组错误

**症状**：某个端点出现在其他功能的标签页里，或找不到合适的功能分组。

**原因**：`RouteDoc.tag` 决定了 OpenAPI 分组；若手动改为不相关名称，SDK 或界面会将该接口归入错误上下文。

**处理方式**：优先复用现有 tag，如 `events`、`objects`、`sync`、`source`、`identity`、`audit`、`acceptance`、`genealogy`、`contract-manufacturing`、`attachments`、`exports`、`delivery`、`outbox`、`retention`、`containment`、`capa`、`recall`。只有确实属于新域时才新增 tag。

### path_params 名称与路由占位符不一致

**症状**：生成的参数名与后端期望的路径变量不一致；OpenAPI 客户端可能发送错误的参数，或解析模板失败。

**原因**：`path_params` 只是文档描述；Axum 路由本身仍然以 `lib.rs` 中的占位符为准。如果只改了其中一个地方，会出现“路由可用、文档有误”。

**排查要点**：

- `{id}`、`{source_system}`、`{object_type}`、`{gate}`、`{defect_ref}` 等占位符必须与 `path` 字段中的大括号名称一致。
- 同一个路径有多个方法时，`path_params` 也必须一致。
- 新增双占位符路径时，不要忘记把两个名字都放进 `path_params`，例如 `/retention/objects/{object_type}/{object_id}`。

### request_body 标记错误导致客户端序列化异常

**症状**：客户端要么始终不带请求体，要么总是带空请求体。

**原因**：`requestBody` 由 `request_body` 控制，但当前实现只会写入 `type: "object"` 的占位 Schema，不会推断具体字段。因此：

- 若 handler 实际需要 JSON，而 `request_body` 为 `false`，生成的文档不会提示客户端发送请求体。
- 若 `request_body` 为 `true`，但没有具体 Schema，下游 SDK 通常仍能发送空对象。
- 若 handler 不接受请求体却被标记为 `true`，客户端可能盲目提交请求体。

**处理方式**：

- 对写入型端点设置 `request_body: true`。
- 对纯查询端点保持 `request_body: false`。
- 不要把 `request_body` 当作“自动填写请求 Schema”的功能。
- 对复杂请求结构，应通过对应的对象合约或专用契约端点补充 Schema。

### 匿名访问 OpenAPI 返回未认证

**症状**：浏览器直接访问文档得到未认证响应。

**原因**：认证中间件包裹了 `/api/v1` 整个命名空间。`contract_openapi.rs` 明确要求匿名访问必须失败，认证令牌必须附加到请求。

**修复建议**：不要为了便于调试而绕过认证；应在调用前取得 session token。若确有内网调试需求，应由运维侧控制网络访问，而不是放宽 API 层认证。

### 文档与运行合约不一致

**症状**：文档显示的状态、`required` 字段与 `/contracts/objects/{name}` 不一致。

**原因**：内核注册表被修改后，文档会自动反映最新 Schema；但如果有人尝试手工编辑文档或通过其它管道输出旧快照，就会产生差异。

**防护手段**：`contract_openapi.rs` 中的第二个测试会逐项比较文档中的对象 Schema 和运行时合约接口。只要这段测试通过，文档和运行契约基本保持同步。

**章节来源**
- [openapi.rs:814-878](file://crates/qms-api/src/openapi.rs#L814-L878)
- [contract_openapi.rs:32-134](file://crates/qms-api/tests/contract_openapi.rs#L32-L134)

## 结论

OMNI-QMS 的 OpenAPI 生成方案采用三层声明：

1. 内核注册表是对象合约、Schema 和状态机的权威。
2. `lib.rs` 中的路由表是 HTTP 行为的权威。
3. `ROUTE*` 数组是人工可读、机器可调度的 HTTP 表面描述。

`document()` 把内核注册表与路由描述合并为一份 OpenAPI 3.1 文档，并通过两个暴露点输出：根路径 `/openapi.json` 和命名空间 `/api/v1/openapi.json`。这种方式显著降低了手写 Swagger YAML 的成本和漂移风险，但仍要求每新增或修改一个端点时，同步更新路由和 `RouteDoc` 条目。测试把对象 Schema、十四个对象数量、路径覆盖和认证约束编入回归用例，使文档不再是“上线后就不管”的附录，而是与运行契约绑定的组成部分。

[本节为总结，不直接分析具体源码行]

## 附录：端到端使用示例

以下流程说明如何通过浏览器或客户端访问文档，并解读关键字段。

### 第一步：启动服务并准备凭证

先启动 QMS API 进程，然后按服务约定获取会话令牌。认证令牌由应用认证流程签发，而不是来自普通浏览器 cookie。

### 第二步：访问文档

通过 `curl` 或浏览器脚本发起请求，URL 可以是：

- `/openapi.json`
- `/api/v1/openapi.json`

请求头需包含认证信息。若未认证，服务器应返回未认证状态码，这与 `contract_openapi.rs` 的预期一致。

### 第三步：检查顶层元数据

解析返回的 JSON 后，首先查看：

| 字段 | 预期值或含义 |
|---|---|
| `openapi` | `3.1.0` |
| `info.title` | OMNI-QMS |
| `info.version` | 由 Cargo 包版本注入 |
| `info.description` | 描述内核对象、四类合约与 G0–G3 门禁 |
| `servers[0].url` | `/api/v1` |
| `components.securitySchemes.bearerAuth.type` | `http` bearer |
| `security` | 全局启用 bearer 安全方案 |

### 第四步：检查路径

`paths` 中应包含登录、查询自身、对象合约、文档、源系统记录、同步、事件、收容、CAPA、召回、审计、授权委派、对象记录、Outbox、保留策略、验收门、产品谱系、合同制造、附件、导出和投递包等路径。文档还会把自身的 `/openapi.json` 描述为普通操作，tag 为 `contracts`。

### 第五步：检查组件 Schema

`components.schemas` 应包含：

- 所有内核注册对象。
- 预定义的 `Error`。
- 预定义的 `Actor`。

每个对象 Schema 都应具备非空的 `required` 字段和非空的 `x-qms` 元数据。`x-qms` 至少应包含对象名称、版本、描述、工作流状态、源系统、状态集、初始状态、转换、必填字段、特性等信息。

### 第六步：检查单个操作方法

打开某个路径的 GET 或 POST 方法对象，确认：

- `tags` 归属正确。
- `summary` 清晰可读。
- `parameters` 中的路径参数名称与路由占位符一致。
- 有请求体的操作含 `requestBody`。
- 返回 `200`、`400`、`401`、`403`、`404`、`409`、`422` 等基本响应结构。
- 错误响应使用 `#/components/schemas/Error` 引用。

### 第七步：核对文档与运行对象合约

最后访问 `/api/v1/contracts/objects/QualityEvent`，比较：

- `schema.required`
- `states`
- `initial_state`
- `transitions`
- `workflow_status`

这些字段应与 `components.schemas.QualityEvent` 中对应字段一致。

```mermaid
sequenceDiagram
    participant Dev as "开发者"
    participant Server as "QMS API"
    participant Json as "openapi.json"
    participant Contract as "/contracts/objects/{name}"

    Dev->>Server: "GET /api/v1/openapi.json"
    Server-->>Dev: "OpenAPI 3.1 JSON"
    Dev->>Json: "检查 openapi / info / servers / security"
    Dev->>Json: "检查 paths 与 tags"
    Dev->>Json: "检查 components.schemas 与 x-qms"
    Dev->>Contract: "GET 实际对象合约"
    Contract-->>Dev: "运行期 Schema 与状态机"
    Dev->>Dev: "比对 required / states / initial_state / transitions / workflow_status"
```

[此图为概念性工作流，不对应单一源码结构，因此不提供图示来源]

**章节来源**
- [openapi.rs:880-906](file://crates/qms-api/src/openapi.rs#L880-L906)
- [contract_openapi.rs:16-134](file://crates/qms-api/tests/contract_openapi.rs#L16-L134)
- [lib.rs:25-31](file://crates/qms-api/src/lib.rs#L25-L31)