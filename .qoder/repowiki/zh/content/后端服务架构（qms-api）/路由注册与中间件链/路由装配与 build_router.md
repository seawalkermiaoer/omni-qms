# 路由装配与 build_router

<cite>
**本文档引用的文件**
- [lib.rs](file://crates/qms-api/src/lib.rs)
- [routes/mod.rs](file://crates/qms-api/src/routes/mod.rs)
- [acceptance.rs](file://crates/qms-api/src/routes/acceptance.rs)
- [platform.rs](file://crates/qms-api/src/routes/platform.rs)
- [state.rs](file://crates/qms-api/src/state.rs)
- [middleware.rs](file://crates/qms-api/src/middleware.rs)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介
本技术文档聚焦 `qms-api` 的 HTTP 路由装配，核心围绕 `crates/qms-api/src/lib.rs` 中导出的 `build_router(state: AppState) -> Router` 函数。文档将说明两层 `Router` 构造方式、嵌套在 `/api/v1` 下的全部业务端点清单、`with_state(state.clone())` 的使用语义、以及新增 API 端点的标准步骤和常见问题的排查方法。术语与代码保持一致：`Router`、`Route`、`nest`、`state`、`handler`。

## 项目结构
`qms-api` 是 Axum 应用，入口层位于 `src/lib.rs`，它通过 `build_router` 构建整张 HTTP 表面；所有业务 handler 以模块形式拆分在 `src/routes/*.rs`，再由 `src/routes/mod.rs` 汇总并暴露公共工具（如 `ReqCtx`、授权辅助函数）。共享状态定义于 `src/state.rs` 中的 `AppState`。

```mermaid
graph TB
    subgraph "API 服务层"
        lib["lib.rs<br/>build_router / Router 装配"]
        mw["middleware.rs<br/>中间件链"]
        st["state.rs<br/>AppState"]
    end
    subgraph "路由处理器层"
        rt_mod["routes/mod.rs<br/>公共工具与 ReqCtx"]
        r_auth["platform.rs<br/>auth/contracts/documents/openapi"]
        r_objects["objects.rs<br/>objects/*"]
        r_acceptance["acceptance.rs<br/>acceptance/*"]
        r_other["其余 routes/*.rs"]
    end
    lib --> mw
    lib --> rt_mod
    rt_mod --> r_auth
    rt_mod --> r_objects
    rt_mod --> r_acceptance
    rt_mod --> r_other
    lib --> st
```

**图表来源**
- [lib.rs:1-275](file://crates/qms-api/src/lib.rs#L1-L275)
- [routes/mod.rs:1-40](file://crates/qms-api/src/routes/mod.rs#L1-L40)
- [platform.rs:1-20](file://crates/qms-api/src/routes/platform.rs#L1-L20)
- [state.rs:1-31](file://crates/qms-api/src/state.rs#L1-L31)

**本节来源**
- [lib.rs:1-275](file://crates/qms-api/src/lib.rs#L1-L275)
- [routes/mod.rs:1-40](file://crates/qms-api/src/routes/mod.rs#L1-L40)

## 核心组件
`build_router` 是整个 API 服务器的唯一路由装配点，承担三项职责：
1. 组装内层 `api` 路由器，挂载所有业务路由（`Router::new().route(...).route(...)...` 链式调用）；
2. 对外层 `Router` 附加三层中间件与根级 `/health` 端点；
3. 管理 `state` 绑定：为内层 `api` 提供一次 clone 的 state，再为外层 Router 再绑定一次完整的 state。

此外，`AppState`（`state.rs`）是所有中间件与 handler 共享的状态载体，内部持有 `AppConfig` 与 `PgPool`。中间件链由 `middleware.rs` 实现，依次负责请求 ID、鉴权与幂等性。

**本节来源**
- [lib.rs:20-275](file://crates/qms-api/src/lib.rs#L20-L275)
- [state.rs:1-31](file://crates/qms-api/src/state.rs#L1-L31)
- [middleware.rs:1-80](file://crates/qms-api/src/middleware.rs#L1-L80)

## 架构总览
`build_router` 采用“两层 Router + 三层中间件”的经典分层：内层 `api` 承载所有业务路由，外层 Router 挂载根级健康检查并按顺序注入中间件，最终把 `AppState` 提供给整棵请求树。

```mermaid
graph TB
    A["调用方 HTTP 请求"] --> B["Router::new()<br/>外层 Router"]
    B --> C[".layer(request_id_middleware)<br/>生成 x-request-id 与错误信封"]
    C --> D[".layer(auth_middleware)<br/>解析令牌 / 填充 AuthContext"]
    D --> E[".layer(idempotency_middleware)<br/>幂等键指纹"]
    E --> F[".route('/health', ...)<br/>根级健康检查"]
    E --> G[".nest('/api/v1', api)<br/>嵌套内层业务路由器"]
    G --> H["api = Router::new()<br/>route(...) 链式挂载全部业务端点"]
    B -. with_state(state) .-> B
    H -. with_state(state.clone()) .-> H
```

**图表来源**
- [lib.rs:24-275](file://crates/qms-api/src/lib.rs#L24-L275)

**本节来源**
- [lib.rs:24-275](file://crates/qms-api/src/lib.rs#L24-L275)

## 详细组件分析

### 整体装配结构：双层 Router
`build_router` 返回值是一个外层 `Router`。其构造分为两段：

- **第一段——内层 `api` 路由器**：使用 `let api = Router::new()...` 并通过大量 `.route(...)` 链式调用逐个登记业务端点，最后在末尾执行 `.with_state(state.clone())`。此时 `api` 携带一份 `AppState` 副本，供所有嵌套内的 handler 抽取。
- **第二段——外层 Router**：`Router::new().route("/health", get(platform::health))` 挂载根级健康检查，再用 `.nest("/api/v1", api)` 把所有业务路由统一收敛到 `/api/v1` 前缀下，然后按从外到内的顺序追加三层中间件，最后再调用 `.with_state(state)` 把 `AppState` 绑定给这棵最外层的请求树。

这一设计的要点在于：`nest` 后的子树虽然已经持有一份 `state`，但 Axum 的中层拦截器（例如后续的 `from_fn_with_state`）需要从当前 `Router` 节点上读取 `State<T>`，因此必须在最外层再次 `.with_state(state)`。

```mermaid
flowchart TD
    S(["AppState 进入 build_router"]) --> L["内层 api = Router::new()<br/>route(...) 逐个挂载"]
    L --> CS["api.with_state(state.clone())"]
    CS --> N["Router::new().route('/health')"]
    N --> NE[".nest('/api/v1', api)"]
    NE --> M1[".layer(request_id_middleware)"]
    M1 --> M2[".layer(auth_middleware)"]
    M2 --> M3[".layer(idempotency_middleware)"]
    M3 --> BS["Router.with_state(state)"]
    BS --> R(["返回最终 Router"])
```

**图表来源**
- [lib.rs:24-275](file://crates/qms-api/src/lib.rs#L24-L275)

**本节来源**
- [lib.rs:24-275](file://crates/qms-api/src/lib.rs#L24-L275)

### api 路由器端点清单（按业务域分组）
下表汇总了内层 `api` 路由器上的全部 `Route` 挂载，按业务域分组列出路径前缀、HTTP 方法与处理器模块。所有路由均位于 `/api/v1` 之下（由外层 `nest` 补齐前缀）。

| 业务域 | 路径 | HTTP 方法 | 处理器 |
| --- | --- | --- | --- |
| 平台 / 认证 | `/auth/login` | POST | `platform::login_handler` |
| 平台 / 认证 | `/auth/me` | GET | `platform::me` |
| 平台 / 合同 | `/contracts/objects/{name}` | GET | `platform::object_contract` |
| 平台 / 文档 | `/documents` | GET | `platform::list_documents` |
| 平台 / 文档 | `/documents/{id}` | GET | `platform::document_detail` |
| 数据源记录 | `/source-records` | POST, GET | `source::create_source_record` / `source::list_source_records` |
| 数据源记录 | `/source-records/{id}` | GET | `source::source_record_detail` |
| 数据源记录 | `/source-records/{id}/corrections` | POST | `source::create_correction` |
| 数据源记录 | `/source-records/{id}/deletions` | POST | `source::create_deletion` |
| 数据源记录 | `/source-ingest-failures` | GET | `source::list_ingest_failures` |
| 数据源记录 | `/source-ingest-failures/{id}/replay` | POST | `source::replay_ingest_failure` |
| 同步运行 | `/sync-runs` | POST, GET | `sync::declare_sync_run` / `sync::list_sync_runs` |
| 同步运行 | `/sync-runs/{id}` | GET | `sync::sync_run_detail` |
| 同步运行 | `/sync-runs/{id}/explanations` | POST | `sync::record_explanation` |
| 数据源新鲜度 | `/source-freshness` | GET | `sync::list_source_freshness` |
| 数据源新鲜度 | `/source-freshness/{source_system}` | PUT | `sync::set_freshness_policy` |
| 数据源责任 | `/source-responsibilities` | GET | `responsibility::list_source_responsibilities` |
| 数据源责任 | `/source-responsibilities/{source_system}` | PUT | `responsibility::set_source_responsibility` |
| 数据源合同 | `/source-contracts` | GET | `contract::list_source_contracts` |
| 数据源合同 | `/source-contracts/{source_system}` | PUT | `contract::set_source_contract` |
| 数据源合同 | `/source-contracts/{source_system}/readiness` | GET | `contract::contract_readiness` |
| 数据源拦截 | `/source-interception/{source_system}` | GET, PUT | `interception::get_source_interception` / `interception::set_source_interception` |
| 交付包 | `/delivery/package` | GET | `delivery::delivery_package` |
| 事件 | `/events` | GET | `events::list_events` |
| 事件 | `/events/drafts` | POST | `events::create_draft` |
| 事件 | `/events/from-source` | POST | `events::create_from_source` |
| 事件 | `/events/{id}` | GET, PATCH | `events::event_detail` / `events::revise_event` |
| 事件 | `/events/{id}/transition` | POST | `events::transition_event` |
| 事件 | `/events/{id}/esign` | POST | `events::esign_event` |
| 事件 | `/events/{id}/ai-generation` | GET | `events::event_ai_generation` |
| 资格块 | `/qualification/blocks` | GET | `qualification::my_blocks` |
| 围堵动作 | `/containment-actions` | POST, GET | `quality::create_containment` / `quality::list_containment` |
| 围堵动作 | `/containment-actions/{id}/source-ack` | POST | `quality::source_ack` |
| 围堵动作 | `/containment-actions/{id}/manual-fallback` | POST | `quality::manual_fallback` |
| CAPA | `/capas` | POST | `quality::create_capa` |
| CAPA | `/capas/{id}/effectiveness` | POST | `quality::capa_effectiveness` |
| 召回 | `/recalls` | POST, GET | `quality::create_recall` / `quality::list_recalls` |
| 召回 | `/recalls/{id}/quantities` | POST | `quality::recall_quantities` |
| 召回 | `/recalls/{id}/statutory` | POST | `quality::record_statutory` |
| 委派 | `/delegations` | POST, GET | `delegations::create_delegation` / `delegations::list_delegations` |
| 委派 | `/delegations/{id}/revoke` | POST | `delegations::revoke_delegation` |
| 对象 | `/objects` | GET | `objects::list_contracts` |
| 对象 | `/objects/{object_type}/records` | POST, GET | `objects::create_record` / `objects::list_records` |
| 对象 | `/objects/{object_type}/records/{id}` | GET, PATCH | `objects::record_detail` / `objects::revise_record` |
| 对象 | `/objects/{object_type}/records/{id}/transition` | POST | `objects::transition_record` |
| 对象 | `/objects/{object_type}/records/{id}/esign` | POST | `objects::esign_record` |
| 审计 | `/audit` | GET | `audit::list_audit` |
| 审计 | `/audit/verify` | GET | `audit::verify_audit` |
| 自动 OQ | `/auto-oq/run` | GET | `audit::auto_oq` |
| 附件 | `/attachments` | POST, GET | `attachments::capture_attachment` / `attachments::list_attachments` |
| 附件 | `/attachments/{id}` | GET | `attachments::attachment_detail` |
| 附件 | `/attachments/{id}/content` | GET | `attachments::attachment_content` |
| 导出 | `/exports` | GET | `exports::export_records` |
| Outbox | `/outbox` | GET | `outbox::list_outbox` |
| Outbox | `/outbox/{id}/replay` | POST | `outbox::replay_outbox` |
| Outbox | `/outbox/{id}/delivery-attempt` | POST | `outbox::delivery_attempt` |
| 留存 | `/retention/rules` | POST, GET | `retention::create_rule` / `retention::list_rules` |
| 留存 | `/retention/objects/{object_type}/{object_id}` | GET | `retention::evaluate_object_endpoint` |
| 留存 | `/retention/holds` | POST | `retention::place_hold` |
| 留存 | `/retention/holds/{id}/release` | POST | `retention::release_hold` |
| 留存 | `/retention/disposals` | POST | `retention::approve_disposal` |
| 验收 | `/acceptance/rounds` | POST | `acceptance::record_round` |
| 验收 | `/acceptance/gates` | GET | `acceptance::list_gates` |
| 验收 | `/acceptance/gates/{gate}` | GET | `acceptance::gate_detail` |
| 验收 | `/acceptance/gates/{gate}/close` | POST | `acceptance::close_gate` |
| 验收 | `/acceptance/gates/{gate}/sign-off` | POST | `acceptance::sign_off` |
| 验收 | `/acceptance/gates/{gate}/defects/{defect_ref}/resolve` | POST | `acceptance::resolve_defect` |
| 验收 | `/acceptance/gates/{gate}/defects/{defect_ref}/waive` | POST | `acceptance::waive_defect_endpoint` |
| 验收 | `/acceptance/baselines` | POST, GET | `acceptance::record_baseline` / `acceptance::list_baselines` |
| 谱系 | `/genealogy/lots` | POST | `genealogy::register_lot` |
| 谱系 | `/genealogy/edges` | POST | `genealogy::record_edge` |
| 谱系 | `/genealogy/trace-back` | GET | `genealogy::trace_back_endpoint` |
| 谱系 | `/genealogy/trace-forward` | GET | `genealogy::trace_forward_endpoint` |
| 合同制造 | `/contract-manufacturing/agreements` | POST, GET | `contract_manufacturing::create_agreement` / `contract_manufacturing::list_agreements` |
| 合同制造 | `/contract-manufacturing/agreements/{id}` | GET | `contract_manufacturing::agreement_detail` |
| 合同制造 | `/contract-manufacturing/agreements/{id}/confirmations` | POST | `contract_manufacturing::confirm_agreement` |
| 合同制造 | `/contract-manufacturing/agreements/{id}/evidence` | POST | `contract_manufacturing::record_evidence` |
| 合同制造 | `/contract-manufacturing/agreements/{id}/report-obligations` | POST | `contract_manufacturing::create_report_obligation` |
| 合同制造 | `/contract-manufacturing/report-obligations` | GET | `contract_manufacturing::list_report_obligations` |
| 合同制造 | `/contract-manufacturing/report-obligations/{id}/submit` | POST | `contract_manufacturing::submit_report` |
| OpenAPI | `/openapi.json` | GET | `openapi_document` |
| 主体 / 站点范围 | `/actors/{id}/site-scope` | POST | `actors::set_site_scope` |

以上每一条均以 `Router::new()` 的 `.route(path, method(handler))` 形式挂载，部分路由在同一行用 `post(...).get(...)` 同时注册多个方法。

**本节来源**
- [lib.rs:24-275](file://crates/qms-api/src/lib.rs#L24-L275)
- [routes/mod.rs:1-40](file://crates/qms-api/src/routes/mod.rs#L1-L40)

### `with_state(state.clone())` 的作用与必要性
`api` 路由器内部使用了 `.with_state(state.clone())`。原因在于：Axum 的 `Route` 在匹配后会尝试从请求上下文提取 `State<T>`（例如 handler 签名中的 `State(state): State<AppState>`）。由于 `api` 是被 `nest` 嵌入的子树，它需要自己的 `State` 来源才能被正确消费；而 `state` 是 `AppState`，`AppState` 内部对 `config` 使用 `Arc<AppConfig>`，因此 clone 代价极低且线程安全，可以放心传递给每个嵌套路由。

需要注意的是，`clone()` 不是为了让每个 handler 拿到独立副本——真正可变的状态仍然由 `PgPool` 和 `Arc<AppConfig>` 共享引用。

**本节来源**
- [lib.rs:24-275](file://crates/qms-api/src/lib.rs#L24-L275)
- [state.rs:1-31](file://crates/qms-api/src/state.rs#L1-L31)
- [platform.rs:20-40](file://crates/qms-api/src/routes/platform.rs#L20-L40)

### 外层 `with_state` 在中间件链之后再次绑定 state 的必要性
`build_router` 在外层 Router 上还有一次 `.with_state(state)` 调用，它位于所有 `.layer(...)` 之后。Axum 的规则是：如果某一层 middleware 需要 `State<T>`，它必须能够从“当前 Router 节点”上取出；而最外层的 `Layered` 类型本身并不自动继承内层 Router 的状态。所以即使 `api` 已经有自己的 `state`，只要外层有 `from_fn_with_state` 形式的中间件（例如 `request_id_middleware` 之外的 `auth_middleware` 与 `idempotency_middleware`），就必须在外层重新绑定 `state`，否则编译期报错或运行时 panic。

**本节来源**
- [lib.rs:24-275](file://crates/qms-api/src/lib.rs#L24-L275)
- [middleware.rs:1-80](file://crates/qms-api/src/middleware.rs#L1-L80)

### 中间件链顺序说明
外层 Router 的中间件按**先声明者更外层**的顺序生效，顺序为：`request_id_middleware` → `auth_middleware` → `idempotency_middleware`。`request_id_middleware` 在最外层，负责注入 `x-request-id` 并把非标准错误封装成平台的错误信封；`auth_middleware` 随后解析令牌并填充 `AuthContext`；`idempotency_middleware` 最后对幂等请求做指纹匹配。这个顺序保证鉴权和幂等都能访问到已写入的请求扩展。

**本节来源**
- [lib.rs:24-275](file://crates/qms-api/src/lib.rs#L24-L275)
- [middleware.rs:1-120](file://crates/qms-api/src/middleware.rs#L1-L120)

### 新增一个 API 端点的完整步骤
假设要为已有模块新增一个只读分页列表端点，请按以下五步进行：

1. **定义路由函数（handler）**：在对应的 `routes/<domain>.rs` 中实现异步 handler，函数签名使用 `axum::extract::{Path, Query, State}`、`axum::Json` 等提取器，返回 `ApiResult<impl IntoResponse>`。handler 内部通过 `State(state)` 取得连接池与配置，通过 `ReqCtx` 取得鉴权上下文。
2. **放入对应 routes 模块**：保持模块职责单一（如 `routes/acceptance.rs`、`routes/objects.rs`），新 handler 放在同一模块，必要时增加同名 `use` 引入内核类型与 `crate::db` 中的数据库辅助。
3. **在 `routes/mod.rs` 中确认 import**：该文件的模块声明已通过 `pub mod <domain>;` 暴露，如需新增 module 则需在此处添加 `pub mod new_domain;`。
4. **在 `lib.rs` 中挂载到正确路径**：在 `let api = Router::new()...` 链式中新增一行 `.route("/your/path", get(new_domain::your_handler))`，注意路径必须相对于 `/api/v1` 书写。若同一个路径需要多个方法，可写成 `.route("/your/path", post(h1).get(h2))`。
5. **验证编译与服务**：运行 `cargo check` / `cargo build` 确保无状态未绑定（`State`）相关的编译错误；启动服务后通过 curl 或前端客户端调用来确认路径正确、鉴权通过。

```mermaid
flowchart TD
    A["编写 handler<br/>routes/<domain>.rs"] --> B["确认 routes/mod.rs<br/>已 pub mod"]
    B --> C{"是否需要新的 domain<br/>module？"}
    C -->|是| D["在 routes/mod.rs 添加<br/>pub mod <domain>;"]
    C -->|否| E["跳过"]
    D --> F["在 lib.rs 中<br/>.route('/path', get(handler))"]
    E --> F
    F --> G["cargo check/build"]
    G --> H{"编译通过？"}
    H -->|否| I["修复：State 未绑定 / 路径不匹配 / 方法不支持"]
    H -->|是| J["启动服务并验证"]
```

**图表来源**
- [lib.rs:24-275](file://crates/qms-api/src/lib.rs#L24-L275)
- [routes/mod.rs:1-40](file://crates/qms-api/src/routes/mod.rs#L1-L40)
- [acceptance.rs:1-30](file://crates/qms-api/src/routes/acceptance.rs#L1-L30)

**本节来源**
- [lib.rs:24-275](file://crates/qms-api/src/lib.rs#L24-L275)
- [routes/mod.rs:1-40](file://crates/qms-api/src/routes/mod.rs#L1-L40)
- [acceptance.rs:1-30](file://crates/qms-api/src/routes/acceptance.rs#L1-L30)

### 关键数据结构与交互时序
下面用一个代表性流程说明请求进入后的处理链路：鉴权中间件读取请求扩展中的 `AuthContext`，`ReqCtx::FromRequestParts` 基于扩展集合构造请求上下文，handler 再通过 `State` 获取数据库连接。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Router as "Router 外层"
    participant MW1 as "request_id_middleware"
    participant MW2 as "auth_middleware"
    participant MW3 as "idempotency_middleware"
    participant Route as "Route 匹配"
    participant Handler as "Handler (State)"
    participant DB as "数据库"

    Client->>Router: 发起 HTTP 请求
    Router->>MW1: request_id_middleware
    MW1->>MW1: 生成 RequestId 并写入扩展
    MW1->>MW2: 继续处理
    MW2->>MW2: 解析令牌 & 填充 AuthContext
    MW2->>MW3: 继续处理
    MW3->>Route: 继续处理
    Route->>Handler: 解出 Path/Query/State
    Handler->>DB: 使用 state.pool() 查询
    DB-->>Handler: 结果集
    Handler-->>Client: Json(Response)
```

**图表来源**
- [middleware.rs:1-120](file://crates/qms-api/src/middleware.rs#L1-L120)
- [routes/mod.rs:55-100](file://crates/qms-api/src/routes/mod.rs#L55-L100)
- [platform.rs:20-45](file://crates/qms-api/src/routes/platform.rs#L20-L45)

**本节来源**
- [middleware.rs:1-120](file://crates/qms-api/src/middleware.rs#L1-L120)
- [routes/mod.rs:55-100](file://crates/qms-api/src/routes/mod.rs#L55-L100)
- [platform.rs:20-45](file://crates/qms-api/src/routes/platform.rs#L20-L45)

## 依赖关系分析
`lib.rs` 与外部模块的依赖关系如下：`lib.rs` 导入 `axum::routing::{get, post, put}` 与 `axum::Router`，导入 `crate::state::AppState`，并在 `build_router` 内部 `use routes::{...}` 一次性批量导入各路由模块；`routes` 模块通过 `mod.rs` 汇总后再向业务模块反向提供 `ReqCtx`、`parse_body`、`req_str`、`AuthorizeExt` 等公共工具与类型。

```mermaid
graph LR
    L["lib.rs<br/>build_router"] --> G["axum::routing::get/post/put"]
    L --> R["axum::Router"]
    L --> S["state::AppState"]
    L --> RM["routes/mod.rs"]
    RM --> PM["platform.rs"]
    RM --> OM["objects.rs"]
    RM --> AM["acceptance.rs"]
    RM --> OT["其余 modules"]
    PM --> S
    OM --> S
    AM --> S
```

**图表来源**
- [lib.rs:1-30](file://crates/qms-api/src/lib.rs#L1-L30)
- [routes/mod.rs:1-40](file://crates/qms-api/src/routes/mod.rs#L1-L40)
- [state.rs:1-31](file://crates/qms-api/src/state.rs#L1-L31)

**本节来源**
- [lib.rs:1-30](file://crates/qms-api/src/lib.rs#L1-L30)
- [routes/mod.rs:1-40](file://crates/qms-api/src/routes/mod.rs#L1-L40)

## 性能考量
- **状态克隆成本极低**：`AppState` 内部的 `config` 为 `Arc<AppConfig>`，`pool` 为连接池引用型结构体，`Clone` 仅复制指针，不会创建额外连接。
- **Body 限制策略**：`/attachments` 的路由显式关闭了默认 body 大小限制，注释指出外层中间件已将上限设为 8 MiB，默认 2 MiB 会拒绝 base64 证据负载。此设计避免了在 handler 层重复解析大体积附件。
- **中间件开销最小化**：`request_id_middleware` 仅在错误响应时才会反序列化和修补错误信封，成功路径直接透传。
- **路由匹配效率**：内层 `api` 路由器通过链式 `.route` 建立扁平化的路由表，嵌套深度仅一级，匹配开销可控。

[本节不涉及具体源码逐行分析]

## 故障排查指南

### 路由 404
**症状**：请求返回 404。
**排查方向**：
- **路径未挂载前缀 `/api/v1`**：所有业务路由都位于内层 `api` 路由器，必须以外层 `/api/v1` 为前缀访问，例如 `/api/v1/events`，而不是 `/events`。根级 `/health` 不走该前缀。
- **路径拼写不一致**：路由参数名在 `Route` 定义中与 handler 的 `Path` 提取器命名必须一致（例如 `{id}` 与 `struct { id }`），不一致会导致匹配失败或参数解析错误。
- **多方法挂载顺序问题**：同一个路径若既注册了 `GET` 又注册了 `POST`，应写在同一行（`.get(...).post(...)`），避免两个 `.route` 覆盖导致意外行为。
- **遗漏挂载**：新增 handler 忘记在 `lib.rs` 的 `let api = Router::new()...` 链中添加 `.route(...)`，则永远不会被匹配。

### 路径参数解析失败
**症状**：路径包含 `{id}`、`{object_type}` 等段时报错或始终返回参数缺失。
**排查方向**：
- **命名不一致**：`Route` 中的占位符名称必须与 handler 的 `Path` struct 字段名一致（例如路径 `/objects/{object_type}/records` 对应 `struct Params { object_type: String }`）。若出现 `{id}` 与 `{object_type}` 混用，需在两处严格对齐。
- **类型转换失败**：`Path` 字段类型必须支持 `FromStr`（如 `Uuid`、`i64`、`String`）。若后端期望 UUID 却收到空值，优先检查调用方传入的路径段是否正确编码。

### 多个 HTTP 方法挂载顺序
**症状**：同一路径只响应了其中一个方法，另一个报 405。
**排查方向**：检查是否在两个相邻的 `.route` 里写了同一字符串路径（前者会被后者覆盖）。正确做法是把同一路径的多种方法集中在一个 `.route(path, get(h1).post(h2))` 中，或利用嵌套 `Router` 按模块组织。

### 状态未绑定导致 panic
**症状**：启动后请求某些接口立即 panic，或编译期报 `no State was found`。
**排查方向**：
- **内层嵌套 Router 缺少 `with_state`**：`api` 必须以 `.with_state(state.clone())` 结尾，否则其中的 `State<AppState>` 提取失败。
- **外层 Router 未在中间件之后绑定 state**：最外层必须有 `.with_state(state)`，否则 `from_fn_with_state` 形式的中间件无法获取 `State`。
- **中间件与 handler 使用的 T 不一致**：`from_fn_with_state(T, f)` 中的泛型必须与 `with_state(T)` 传入的类型相同（此处均为 `AppState`）。

```mermaid
flowchart TD
    S(["请求 404 / 参数异常 / panic"]) --> J{"404？"}
    J -->|是| P["检查是否缺少 '/api/v1' 前缀"]
    P --> P2["检查路径拼写与前缀匹配"]
    P2 --> P3["检查是否遗漏 .route 挂载"]
    J -->|否| Q{"路径参数错误？"}
    Q -->|是| C["核对 {id} 与 Path struct 字段名一致"]
    C --> C2["核对类型 FromStr 是否可用"]
    Q -->|否| R{"panic / 未绑定 State？"}
    R -->|是| E["为 api 加 .with_state(state.clone())"]
    E --> E2["为外层 Router 加 .with_state(state)"]
    E2 --> E3["校验 from_fn_with_state 泛型"]
    R -->|否| T["提交最小复现用例并回滚变更"]
```

**图表来源**
- [lib.rs:24-275](file://crates/qms-api/src/lib.rs#L24-L275)
- [routes/mod.rs:55-100](file://crates/qms-api/src/routes/mod.rs#L55-L100)

**本节来源**
- [lib.rs:24-275](file://crates/qms-api/src/lib.rs#L24-L275)
- [routes/mod.rs:55-100](file://crates/qms-api/src/routes/mod.rs#L55-L100)

## 结论
`build_router` 是 `qms-api` 的唯一路由装配入口，它以“内层 `api` 路由器 + 外层 `Router` + 三层中间件”的方式清晰隔离了业务路由与非功能性横切逻辑。理解其双层构造与两次 `with_state` 语义，是新增端点、排查 404 与参数解析错误的关键。按照“定义 handler → 放入 routes 模块 → routes/mod.rs 汇总 → lib.rs 挂载 → 编译验证”的标准流程，可以安全地扩展业务面而不破坏现有契约。

[本节不涉及具体源码逐行分析]