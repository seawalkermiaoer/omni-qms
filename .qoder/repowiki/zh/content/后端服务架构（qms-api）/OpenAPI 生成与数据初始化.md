# OpenAPI 生成与数据初始化

<cite>
**本文档引用的文件 **
- [lib.rs](file://crates/qms-api/src/lib.rs)
- [openapi.rs](file://crates/qms-api/src/openapi.rs)
- [state.rs](file://crates/qms-api/src/state.rs)
- [main.rs](file://crates/qms-api/src/main.rs)
- [routes/mod.rs](file://crates/qms-api/src/routes/mod.rs)
- [config.rs](file://crates/qms-api/src/config.rs)
- [seed.rs](file://crates/qms-api/src/seed.rs)
- [qms-admin.rs](file://crates/qms-api/src/bin/qms-admin.rs)
- [Cargo.toml](file://crates/qms-api/Cargo.toml)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考虑](#性能考虑)
8. [常见问题](#常见问题)
9. [结论](#结论)

## 简介

本仓库的 `qms-api` crate 提供以 Axum 为 HTTP 基础、由 PostgreSQL 行级安全约束租户隔离的质量管理系统接口。它有两个常被外部工具直接使用的“横切面”能力：

- **OpenAPI 文档**：服务暴露一个只读端点，返回符合 OpenAPI 3.1.0 的服务契约 JSON；该契约从内核对象注册表与服务路由常量共同生成，避免运行时实现和文档描述产生偏差。
- **开发/测试种子数据**：`qms-admin` 命令行工具可在迁移之后一次性写入租户、演员、凭据、受控文档以及审计创世记录；所有种子数据都以明确标记区分于真实业务数据。

这两个功能共享一条设计原则：**契约与演示数据都必须可重复、可验证、且不被当作生产默认值**。因此 OpenAPI 输出绑定包版本，而种子数据只在管理员显式指定的数据库上执行，并由运行模式决定是否允许其凭据登录。

## 项目结构

与 OpenAPI 和 seed 相关的代码集中在 `crates/qms-api/src`：

| 文件 | 职责 |
| --- | --- |
| `openapi.rs` | 维护静态路由清单、构造 OpenAPI schemas 与 `paths`，并导出 `document()`。 |
| `lib.rs` | 构建 Axum `Router`，挂载业务路由以及 `GET /openapi.json` 处理器。 |
| `state.rs` | 持有应用配置与数据库连接池。 |
| `config.rs` | 定义 `AppEnv`、`AppConfig` 以及是否允许已播种演示凭据的行为。 |
| `seed.rs` | 导出 `SeedOptions`、`seed()`、`count_actors()` 及一系列低层 INSERT。 |
| `bin/qms-admin.rs` | 解析 `migrate` / `seed` / `prepare` 等命令，调用 seed 并在已有租户时拒绝二次播种。 |

```mermaid
graph TB
    A["命令行入口<br/>qms-admin.rs"] --> B["种子写入器<br/>seed.rs"]
    A --> C["迁移执行器<br/>db::run_migrations"]
    B --> D["PostgreSQL"]
    E["Axum 主程序<br/>main.rs"] --> F["路由器构建<br/>lib.rs"]
    F --> G["开放合约文档端点<br/>openapi.rs"]
    F --> H["业务路由集合<br/>routes/*.rs"]
    G --> I["内核对象注册表<br/>qms_kernel::objects"]
    G --> J["OpenAPI 3.1 JSON"]
```

**图示来源**
- [main.rs:20-46](file://crates/qms-api/src/main.rs#L20-L46)
- [lib.rs:20-28](file://crates/qms-api/src/lib.rs#L20-L28)
- [lib.rs:32-200](file://crates/qms-api/src/lib.rs#L32-L200)
- [openapi.rs:618-907](file://crates/qms-api/src/openapi.rs#L618-L907)
- [seed.rs:248-455](file://crates/qms-api/src/seed.rs#L248-L455)

**本节引用来源**
- [openapi.rs:1-10](file://crates/qms-api/src/openapi.rs#L1-L10)
- [lib.rs:1-28](file://crates/qms-api/src/lib.rs#L1-L28)
- [main.rs:1-48](file://crates/qms-api/src/main.rs#L1-L48)

## 核心组件

### OpenAPI 元模型：`RouteDoc`

OpenAPI 不是通过 derive 宏从响应体反向推导，而是用一组静态描述来“声明式”映射服务契约。每个操作由一个 `RouteDoc` 描述，包含路径、HTTP 方法、标签、摘要、路径参数、是否存在请求体等信息。这些条目构成常量数组，是后续路径段与 schema 合并的基础。

这种选择带来的影响是：

- 新增端点必须同时修改两处注册信息才能进入文档。
- 文档结构与实际 Axum 路由保持一致的可读性。
- 没有编译期自动同步风险，也没有 utoipa 这样的外部 API 描述框架需要保持版本兼容。

### OpenAPI 文档构建流程

`document()` 负责产出完整 JSON。它的步骤如下：

1. 收集内核对象注册表中每个对象的 JSON Schema，附加 `x-qms` 扩展字段，包括对象名称、版本、工作流状态、初始状态、状态机过渡、必填字段和 trait。
2. 插入 `Error` 与 `Actor` 两个共享 schema。
3. 将 `ROUTES` 转换为 OpenAPI `paths` 对象：把路径参数统一序列化为字符串类型参数，为每个方法写入 `summary`、`tags`、可选 `requestBody`，并为常见错误码预设 `#/components/schemas/Error` 引用。
4. 填充 `info.title`、`info.version`、服务基准路径与全局 `securitySchemes`。

```mermaid
flowchart TD
    Start(["调用 openapi::document()"]) --> Schemas["遍历内核对象注册表<br/>组装对象 Schema"]
    Schemas --> AddBuiltin["添加 Error 与 Actor 内建 Schema"]
    AddBuiltin --> Paths["遍历 ROUTES 数组<br/>生成 paths 条目"]
    Paths --> Params["为路径参数构造 string 参数"]
    Params --> Responses["写入通用响应错误 schema 引用"]
    Responses --> Request{"是否携带请求体"}
    Request -->|是| Body["添加 requestBody"]
    Request -->|否| Finalize["组装顶层 info、servers、components、security"]
    Body --> Finalize
    Finalize --> Output(["返回 OpenAPI 3.1.0 Value"])
```

**图示来源**
- [openapi.rs:700-732](file://crates/qms-api/src/openapi.rs#L700-L732)
- [openapi.rs:734-785](file://crates/qms-api/src/openapi.rs#L734-L785)
- [openapi.rs:787-863](file://crates/qms-api/src/openapi.rs#L787-L863)
- [openapi.rs:865-905](file://crates/qms-api/src/openapi.rs#L865-L905)

### `get /openapi.json` 处理器

`lib.rs` 中定义的 `openapi_document` 处理器只做一件事：调用模块内的 `document()`，再以 JSON 响应。它是纯计算逻辑，不读取数据库或请求上下文。由于 `document()` 返回的是 `serde_json::Value`，任何外部消费者都可以直接用任意 OpenAPI 校验器消费。

### AppState 与配置中的版本/环境语义

`AppState` 当前持有一个不可变配置引用和 PgPool。它不包含独立的 OpenAPI 版本号字段；OpenAPI 输出的 `info.version` 来自构建时 Cargo 包版本，服务器监听时会打印 `QMS_APP_ENV`。这种“构建期固定版本、运行期固定环境变量”的组合构成了本项目的 OpenAPI 版本策略：

| 维度 | 位置 | 取值方式 |
| --- | --- | --- |
| OpenAPI `info.version` | `openapi.rs` | `CARGO_PKG_VERSION` |
| 部署环境 | `config.rs` | `QMS_APP_ENV` |
| 客户端基路径 | `openapi.rs` | 硬编码为 `/api/v1` |
| 认证方案 | `openapi.rs` | `bearerAuth` |
| 是否允许演示凭据 | `config.rs` | 非 production 模式时默认为真 |

### seed 的核心结构

`SeedOptions` 把种子所需的 UUID、角色邮箱、密码、源系统列表集中传入，而不是让 `seed()` 再解析环境或查询数据库。错误类型 `SeedError` 把数据库、密码哈希和规范化差异分开，便于上层对 `seed_database` 报告具体原因。`ActorSeed` 作为插入时的模板，把角色、允许源系统和 `is_demo = true` 一起持久化。

```mermaid
classDiagram
    class SeedOptions {
        +Uuid tenant_a
        +Uuid tenant_b
        +Uuid qa_actor_id
        +Uuid agent_actor_id
        +Uuid source_actor_id
        +Uuid source_b_actor_id
        +Vec~String~ source_b_systems
        +Uuid director_actor_id
        +Uuid operator_actor_id
        +String operator_email
        +String operator_password
        +Uuid tenant_b_actor_id
        +String qa_email
        +String qa_password
        +String director_email
        +String director_password
        +String tenant_b_email
        +String tenant_b_password
        +Vec~String~ source_systems
    }

    class SeedError {
        <<error>>
    }

    class ActorSeed {
        +Uuid id
        +Uuid tenant_id
        +str kind
        +str display_name
        +Option~&str~ email
        +str max_gate
        +&[&str] roles
        +&[String] allowed_source_systems
    }

    SeedOptions ..> ActorSeed : "构造演员模板"
    ActorSeed ..> SeedError : "insert_actor 失败后包装"
```

**图示来源**
- [seed.rs:21-58](file://crates/qms-api/src/seed.rs#L21-L58)
- [seed.rs:60-72](file://crates/qms-api/src/seed.rs#L60-L72)
- [seed.rs:74-82](file://crates/qms-api/src/seed.rs#L74-L82)

**本节引用来源**
- [openapi.rs:10-120](file://crates/qms-api/src/openapi.rs#L10-L120)
- [openapi.rs:734-905](file://crates/qms-api/src/openapi.rs#L734-L905)
- [lib.rs:20-28](file://crates/qms-api/src/lib.rs#L20-L28)
- [state.rs:1-31](file://crates/qms-api/src/state.rs#L1-L31)
- [config.rs:14-44](file://crates/qms-api/src/config.rs#L14-L44)
- [config.rs:70-108](file://crates/qms-api/src/config.rs#L70-L108)
- [config.rs:142-169](file://crates/qms-api/src/config.rs#L142-L169)
- [seed.rs:21-82](file://crates/qms-api/src/seed.rs#L21-L82)

## 架构总览

```mermaid
sequenceDiagram
    participant Admin as "开发者或 CI"
    participant CLI as "qms-admin"
    participant Pool as "PgPool"
    participant Seed as "seed.rs"
    participant App as "Axum 服务"
    participant OpenApi as "openapi::document()"

    Admin->>CLI: "qms-admin prepare"
    CLI->>Pool: "应用 migrations"
    Pool-->>CLI: "迁移成功"
    CLI->>Seed: "检查 tenants 是否为空"
    Seed-->>CLI: "空则继续"
    CLI->>Pool: "写入租户、演员、凭据、文档与创世审计"
    Pool-->>CLI: "seed 完成"
    Admin->>App: "获取 GET /openapi.json"
    App->>OpenApi: "生成路径、schema 与安全方案"
    OpenApi-->>App: "OpenAPI 3.1.0 JSON"
    App-->>Admin: "服务端点契约"
```

**图示来源**
- [qms-admin.rs:220-330](file://crates/qms-api/src/bin/qms-admin.rs#L220-L330)
- [seed.rs:248-455](file://crates/qms-api/src/seed.rs#L248-L455)
- [lib.rs:20-28](file://crates/qms-api/src/lib.rs#L20-L28)
- [openapi.rs:865-905](file://crates/qms-api/src/openapi.rs#L865-L905)

## 详细组件分析

### openapi.rs：手动聚合的“静态 route 契约”

#### 为什么不是 utoipa

仓库 `Cargo.toml` 未引入 `utoipa`，也未发现任何 `#[derive(OpenApi)]` 或 `#[utoipa::path(...)]` 使用点。实际约定是：

- `openapi.rs` 中的 `ROUTES` 是唯一的端点权威声明之一。
- `lib.rs` 中的 `build_router` 是另一个端点权威声明。
- 二者需要人工对齐。

这种权衡适合当前规模：不需要在编译阶段解析 Axum handler 生命周期，也避免了 derive 框架随 utoipa 大版本升级带来的破坏性变更。代价是新增路由时遗漏描述会在编译期不会被拦截。

#### 标签分组

`tags` 字段并非按控制器模块划分，而是按业务领域划分，包括身份、合约、文档、源数据、同步、事件、CAPA、召回、审计、委托、对象、外箱、保留、验收、谱系、合同制造、附件与交付等领域。这使文档阅读器能快速识别某条 API 属于哪个质量流程，而不是属于哪个 Rust 文件。

#### 版本与兼容性策略

OpenAPI 输出本身不含 URL 前缀；`info.servers` 的 URL 为 `/api/v1`。因此对外呈现的路径形式是 `/api/v1/openapi.json`，但 Axum 只把 `/openapi.json` 映射到 `openapi_document`。若网关或前端期望 `/api/v1/openapi.json`，通常应由上游路由前缀或反向代理承担前缀归一化。

| 兼容点 | 当前行为 | 注意事项 |
| --- | --- | --- |
| OpenAPI 规范版本 | 固定为 `3.1.0` | 不要因新版本特性修改该字面量而不更新说明 |
| `info.version` | 编译期包版本 | 升级 crate 版本会改变文档头部，但不改变路径 |
| `paths.*.parameters` | 全部序列化为字符串 | 当前不会根据内核 schema 推导 path parameter 格式 |
| 请求体 schema | 仅标注存在且为 `object` | 不暴露每个端点的字段约束，只保证 presence |
| 错误响应 | 统一引用 `Error` schema | 不区分 401、403、404、409、422 的实际负载 |
| 安全性 | 全局要求 bearer token | 不区分人、代理与系统令牌的具体签发机制 |

**本节引用来源**
- [openapi.rs:1-10](file://crates/qms-api/src/openapi.rs#L1-L10)
- [openapi.rs:14-118](file://crates/qms-api/src/openapi.rs#L14-L118)
- [openapi.rs:734-863](file://crates/qms-api/src/openapi.rs#L734-L863)
- [openapi.rs:865-905](file://crates/qms-api/src/openapi.rs#L865-L905)
- [lib.rs:20-28](file://crates/qms-api/src/lib.rs#L20-L28)
- [Cargo.toml:23-44](file://crates/qms-api/Cargo.toml#L23-L44)

### lib.rs：路由器与 OpenAPI 挂载点

`build_router` 以外层到内层顺序依次组合中间件和业务路由。`openapi_document` 没有经过身份认证中间件，也不读取租户上下文，因为它描述的是无状态契约而非租户数据。这是刻意的设计：任何能够访问服务的客户端都应当能拿到契约，即使尚未具备业务凭据。

### seed.rs：播种时机与作用范围

#### 作用范围

`seed.rs` 顶部的注释明确指出，这些数据是“明显具有开发性质的合成数据”。它被用于：

1. 管理员显式指向的目标数据库。
2. 集成测试公共测试夹具中重建服务容器时。

它不应该被视为持续集成中每次 build 后自动执行的常规启动钩子，除非测试夹具已经显式调用。

#### 种子记录的创建内容

| 步骤 | 数据 | 关键保护点 |
| --- | --- | --- |
| 租户 | 测试租户 A、B | `is_demo = true`，状态为 `ACTIVE` |
| 演员 | QA、质量总监、操作员、AI 代理、源连接器、租户 B QA | 角色、最大关口、允许源系统、`is_demo` |
| 凭据 | 多个账号的 password_hash | 使用 argon2id，失败时返回 `SeedError::Password` |
| 受控文档 | 有效版、已替代版、草稿版 | 含内容哈希、有效期与适用性标志 |
| 对象合约 | 内核注册表的全部对象 | 与内核一致性绑定 |
| 审计创世 | 每个租户一条 SM3 链起点 | 使用 kernel 的 `AuditRecord` 和 `genesis_hash` |

#### 与迁移的关系

种子数据**不是**迁移的替代品：

- 迁移负责数据库结构变化。
- 种子负责结构就绪后的初始行。
- 当存在租户记录时，`qms-admin seed` 会主动拒绝再次执行，避免覆盖或重复演示数据。

```mermaid
flowchart TD
    Entry(["管理员执行 qms-admin seed"]) --> Connect["建立数据库连接"]
    Connect --> Check{"tenants 是否为空"}
    Check -->|否| Refuse["返回错误并拒绝二次播种"]
    Check -->|是| Tenants["写入演示租户"]
    Tenants --> Actors["写入演示演员"]
    Actors --> Credentials["写入密码哈希"]
    Credentials --> Documents["写入演示受控文档"]
    Documents --> Contracts["写入内核对象合约"]
    Contracts --> Genesis["写入每个租户的审计创世记录"]
    Genesis --> Done(["输出演示账号与令牌"])
    Refuse --> End(["退出"])
    Done --> End
```

**图示来源**
- [qms-admin.rs:220-330](file://crates/qms-api/src/bin/qms-admin.rs#L220-L330)
- [seed.rs:248-455](file://crates/qms-api/src/seed.rs#L248-L455)

**本节引用来源**
- [seed.rs:1-82](file://crates/qms-api/src/seed.rs#L1-L82)
- [seed.rs:84-246](file://crates/qms-api/src/seed.rs#L84-L246)
- [seed.rs:248-455](file://crates/qms-api/src/seed.rs#L248-L455)
- [qms-admin.rs:220-330](file://crates/qms-api/src/bin/qms-admin.rs#L220-L330)

### qms-admin：安全的第一次播种边界

`seed_database` 是一个较易出错的入口，因为它是唯一会向用户提供的数据库写入初始行的工具。当前实现包含三个重要防护：

1. 通过 `SELECT count(*) FROM tenants` 判断目标数据库是否已被占用。
2. 检测到已有租户时立即关闭连接并返回错误，不进行任何写操作。
3. 在成功完成后打印租户 ID、邮箱、密码和令牌，提示它们在生产模式下会被拒绝。

这意味着“仅在开发环境使用”这一约束目前主要靠操作流程和环境变量共同保障，而不是由 `seed()` 函数自身检测 `AppEnv`。这是一个值得在团队约定或脚本层强化的点：不要在生产连接字符串上执行 `qms-admin seed`。

**本节引用来源**
- [qms-admin.rs:230-330](file://crates/qms-api/src/bin/qms-admin.rs#L230-L330)
- [config.rs:70-108](file://crates/qms-api/src/config.rs#L70-L108)
- [config.rs:121-169](file://crates/qms-api/src/config.rs#L121-L169)

### 如何在添加新端点后自动同步 OpenAPI 文档

由于项目采用“手动 `ROUTES` + `build_router`”模式，目前没有真正的零接触自动化。推荐的同步纪律如下：

1. 先在 `lib.rs` 的 `build_router` 中新增路由。
2. 随后在 `openapi.rs` 的 `ROUTES` 中加入对应的 `RouteDoc`。
3. 如果新接口需要新的业务 schema，使用 `object_schemas` 的方式追加到组件 schema 中。
4. 如果新接口有独特的成功返回值结构，可在 `paths()` 中将对应响应替换为 `$ref`，而不是继续沿用 `200` 的简化描述。
5. 如果端点涉及特定权限、人类操作或租户过滤，应在 summary 里写出约束条件，因为这些信息无法从 JSON 结构自动推断。

对于希望进一步降低人工成本的团队，可以在新增路由的单元测试中以断言方式加载一次 `openapi::document()`，从而把“文档缺失”变成编译或测试失败。但这仍是约定层面的强化，不是编译器强制要求。

**本节引用来源**
- [lib.rs:32-200](file://crates/qms-api/src/lib.rs#L32-L200)
- [openapi.rs:14-118](file://crates/qms-api/src/openapi.rs#L14-L118)
- [openapi.rs:734-905](file://crates/qms-api/src/openapi.rs#L734-L905)

### Swagger 与 API 文档平台的集成方式

从当前实现看，Swagger UI 或其他文档平台只需消费 `/openapi.json` 返回的 JSON。典型集成方式如下：

| 集成位置 | 输入 | 说明 |
| --- | --- | --- |
| 浏览器中的 OpenAPI Explorer | `/openapi.json` | 直接读取服务端生成的契约 |
| 内部 API 门户 | `/openapi.json` | 可作为发布物归档和版本比较 |
| 契约校验流水线 | `/openapi.json` | 对比 client 请求是否符合 `paths` 与 `components` |
| 网关或网关 SDK 生成 | `/openapi.json` | 需先确认网关如何把 `/openapi.json` 映射到预期的 `/api/v1/openapi.json` |

需要注意的部署细节：

- `info.servers.url` 为 `/api/v1`，所以文档中的路径会带这个前缀。
- 如果前端应用位于同一主机且由网关做路由转发，应避免网关对 `/openapi.json` 增加额外路径嵌套。
- 认证头只应在尝试调用业务端点时携带；获取 OpenAPI 文档不需要会话，因此不应把文档端点与鉴权网关强耦合。

**本节引用来源**
- [lib.rs:20-28](file://crates/qms-api/src/lib.rs#L20-L28)
- [openapi.rs:865-905](file://crates/qms-api/src/openapi.rs#L865-L905)

## 依赖关系分析

```mermaid
graph LR
    Main["main.rs"] --> State["state.rs"]
    Main --> Router["lib.rs build_router"]
    Router --> Routes["routes/*.rs"]
    Router --> OpenapiEndpoint["openapi::document()"]
    OpenapiEndpoint --> KernelObjects["qms_kernel::objects"]
    Seed["seed.rs"] --> AuthHash["auth::hash_password"]
    Seed --> KernelAudit["qms_kernel::audit"]
    Seed --> KernelCanonical["qms_kernel::canonical"]
    Seed --> Sqlx["sqlx::PgPool"]
    Admin["bin/qms-admin.rs"] --> Seed
    Admin --> Config["config.rs AppConfig"]
```

**图示来源**
- [main.rs:20-46](file://crates/qms-api/src/main.rs#L20-L46)
- [lib.rs:20-28](file://crates/qms-api/src/lib.rs#L20-L28)
- [openapi.rs:787-905](file://crates/qms-api/src/openapi.rs#L787-L905)
- [seed.rs:1-20](file://crates/qms-api/src/seed.rs#L1-L20)
- [seed.rs:248-455](file://crates/qms-api/src/seed.rs#L248-L455)
- [config.rs:14-169](file://crates/qms-api/src/config.rs#L14-L169)
- [qms-admin.rs:230-330](file://crates/qms-api/src/bin/qms-admin.rs#L230-L330)

**本节引用来源**
- [main.rs:20-46](file://crates/qms-api/src/main.rs#L20-L46)
- [state.rs:1-31](file://crates/qms-api/src/state.rs#L1-L31)
- [config.rs:14-169](file://crates/qms-api/src/config.rs#L14-L169)
- [openapi.rs:787-905](file://crates/qms-api/src/openapi.rs#L787-L905)
- [seed.rs:248-455](file://crates/qms-api/src/seed.rs#L248-L455)

## 性能考虑

OpenAPI 文档端点在每次请求时都会重新构建 JSON。它不涉及网络请求，主要开销来自序列化，但 `ROUTES` 与内核对象注册表的规模决定了它仍是一个相对轻量的操作。可以接受的优化空间包括：

| 优化方向 | 成本收益评估 |
| --- | --- |
| 进程内缓存 `document()` 结果 | 减少序列化与对象遍历，但会延迟 `CARGO_PKG_VERSION` 以外的变更感知 |
| 按租户环境缓存 | 当前实现不区分租户，缓存可按 `CARGO_PKG_VERSION` 加键 |
| 预计算路径段 | 可将 `paths()` 改为静态数据，但会使文档失去与内核注册表的一致性 |
| 限制 `objects::registry()` 规模 | 对象合约较多时会线性增加 schema 大小 |

种子数据则是一次性批写入。`seed()` 内部为每个演员、每个凭据、每份文档和创世记录执行独立 SQL。如果将来数据量增长，应关注事务边界和批量写入，避免过多串行查询拖慢测试套件启动时间。

**本节引用来源**
- [openapi.rs:787-905](file://crates/qms-api/src/openapi.rs#L787-L905)
- [seed.rs:248-455](file://crates/qms-api/src/seed.rs#L248-L455)

## 常见问题

### OpenAPI 描述不完整

症状是文档中存在端点，但没有请求体字段约束；或者某个端点成功后返回了复杂结构，而文档只有 `success` 描述。

根因是 `paths()` 只为携带请求体的端点生成空的 `object` schema，并把所有错误响应统一引用到 `Error`。`Error` schema 虽然声明 `code` 与 `message` 必填，但仍缺少更细致的结构化错误分类。此外，路径参数的 `schema.type` 是 `"string"`，没有携带 UUID 或枚举格式。

处理建议：

1. 不要把文档视为字段级契约校验器，只把它当作端点发现入口。
2. 需要严格验证时，以内核注册的 `contract.schema()` 和 `x-qms` 扩展为准。
3. 为重要端点补充更精确的请求体和响应 schema。
4. 为常用错误码补充独立的 response reference，而不是复用过于通用的 `Error`。
5. 如果路径参数需要更具体类型，应把 `parameter` 构造逻辑改造成可从路由元数据读取的类型映射，而不是继续在 `paths()` 中手工拼字符串 schema。

**本节引用来源**
- [openapi.rs:700-785](file://crates/qms-api/src/openapi.rs#L700-L785)
- [openapi.rs:787-863](file://crates/qms-api/src/openapi.rs#L787-L863)

### seed 在测试环境中误执行

种子数据的副作用很强：它会写入租户、演员、凭据、文档和审计创世记录。若测试夹具没有控制其执行，可能出现：

- 测试间共享数据库的状态互相污染。
- `tenants` 计数不为空导致 `seed` 提前返回。
- 开发人员在误连到共享库或预置库时看到“已存在租户”。
- 测试结束后未清理，留下演示账号。

处理建议：

1. 在测试夹具中显式控制种子数据的生命周期，而不是把它挂到应用主进程的启动流程中。
2. 使用独立的临时 PostgreSQL 数据库或每次启动前清空必要表。
3. 保留 `count_actors` 之类的观测点，便于测试报告播种是否正确落地。
4. 不要让 `qms-admin prepare` 出现在生产流水线中；它会把演示凭据写入最终实例。
5. 利用 `allow_seeded_demo` 和 `AppEnv::Production` 防止演示凭据在真实环境中生效。

**本节引用来源**
- [seed.rs:248-455](file://crates/qms-api/src/seed.rs#L248-L455)
- [qms-admin.rs:230-330](file://crates/qms-api/src/bin/qms-admin.rs#L230-L330)
- [config.rs:121-169](file://crates/qms-api/src/config.rs#L121-L169)

### 多租户下 seed 数据的隔离处理

种子数据并不跨租户泄露。租户 A 的演示账号位于 `tenant_a`，租户 B 的演示账号位于 `tenant_b`；源连接器只把 `allowed_source_systems` 列进演员行，且密钥哈希按 actor ID 参与运算。但“演示”身份仍然可能成为管理上的陷阱：

- 两个租户都标记 `is_demo`，但服务侧没有在 `seed` 入口处检查部署环境。
- 演示凭据的拒绝主要由 `AppEnv::Production` 控制，而不是由单条记录自动触发。
- 如果测试环境被误认为开发环境，`allow_seeded_demo` 可能被开启，从而允许这些演示账号登录。
- 租户隔离最终依赖行级安全，但如果跳过 RLS 角色的正确配置，演示记录可能被其他进程读取。

推荐的处理方式是把“演示记录”看作一个特殊的多租户资源类别，并补充如下规则：

| 场景 | 期望行为 | 当前实现现状 |
| --- | --- | --- |
| 读取同租户演示文档 | 应正常返回 | 取决于业务查询是否按租户过滤 |
| 不同租户访问对方演示账号 | 应拒绝 | 由 RLS 与租户 ID 共同约束 |
| 生产环境使用演示凭据 | 应拒绝 | 由 `allow_seeded_demo` 与业务守卫判定 |
| 测试重置数据库后 | 演示租户不能残留 | 需由测试夹具或备份恢复流程保证 |
| 演示账号可被删除 | 运维应支持 | 现有 seed 不支持幂等移除 |

最稳健的改进是把演示资源放到统一的命名空间下，例如使用固定的前缀 ID、固定的 `code` 或专用标志列，从而在批量清理、审计导出和数据保留评估时都能一眼识别。

**本节引用来源**
- [seed.rs:74-150](file://crates/qms-api/src/seed.rs#L74-L150)
- [seed.rs:248-420](file://crates/qms-api/src/seed.rs#L248-L420)
- [config.rs:80-82](file://crates/qms-api/src/config.rs#L80-L82)
- [config.rs:161-169](file://crates/qms-api/src/config.rs#L161-L169)

## 结论

`qms-api` 的 OpenAPI 与 seed 功能体现了清晰的分层思路：

- OpenAPI 文档通过静态 `ROUTES` 和内核对象注册表共同决定，把“服务端点是什么”和“对象契约是什么”放在一处可读的 Rust 常量中；它不依赖 utoipa，也没有在运行时读取业务数据。
- `get /openapi.json` 只是一个薄适配器，真正价值在于 `openapi::document()` 输出的 `3.1.0` 结构及其对 `x-qms` 元数据的注入。
- seed 数据被设计成明显的人工制品，通过 `is_demo`、`allow_seeded_demo`、`AppEnv` 和 `qms-admin` 的二次播种保护共同形成边界。
- 需要特别注意的不是技术瓶颈，而是约定漂移：新增路由需要同步 `ROUTES`，新增 schema 需要更新组件，演示凭据需要被当作敏感开发资产而非普通配置。

如果未来需要更强的自动性，优先考虑两条路径：一是为 `openapi::document()` 增加基于路由注解的派生；二是把 seed 封装为幂等的数据契约迁移，使其既能回滚、又能在不删除真实数据的前提下恢复到预期基线。当前实现更适合以“人工审查 + 测试断言”作为同步手段。