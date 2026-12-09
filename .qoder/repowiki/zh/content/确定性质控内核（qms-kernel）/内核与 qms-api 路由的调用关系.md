# 内核与 qms-api 路由的调用关系

<cite>
**本文引用的文件**
- [main.rs](file://crates/qms-api/src/main.rs)
- [lib.rs](file://crates/qms-api/src/lib.rs)
- [middleware.rs](file://crates/qms-api/src/middleware.rs)
- [auth.rs](file://crates/qms-api/src/auth.rs)
- [db.rs](file://crates/qms-api/src/db.rs)
- [error.rs](file://crates/qms-api/src/error.rs)
- [routes/mod.rs](file://crates/qms-api/src/routes/mod.rs)
- [routes/events.rs](file://crates/qms-api/src/routes/events.rs)
- [routes/objects.rs](file://crates/qms-api/src/routes/objects.rs)
- [routes/retention.rs](file://crates/qms-api/src/routes/retention.rs)
- [routes/acceptance.rs](file://crates/qms-api/src/routes/acceptance.rs)
- [routes/outbox.rs](file://crates/qms-api/src/routes/outbox.rs)
- [outbox_worker.rs](file://crates/qms-api/src/outbox_worker.rs)
- [kernel_lib.rs](file://crates/qms-kernel/src/lib.rs)
- [kernel_closure.rs](file://crates/qms-kernel/src/closure.rs)
- [kernel_objects.rs](file://crates/qms-kernel/src/objects.rs)
- [kernel_recall.rs](file://crates/qms-kernel/src/recall.rs)
- [kernel_idempotency.rs](file://crates/qms-kernel/src/idempotency.rs)
</cite>

## 目录

1. [介绍](#介绍)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考虑](#性能考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 介绍

OMNI-QMS 通过两个独立 Rust crate 实现职责分离：

| 层级 | crate | 主要责任 |
|---|---|---|
| HTTP 接入层 | `qms-api` | 解析请求体、加载 `AuthContext`、建立租户事务、鉴权、调用纯函数内核、用 SQLx 持久化、追加审计链、投递 Outbox 或返回平台错误信封 |
| 业务规则层 | `qms-kernel` | 定义“能否执行”和“执行后状态如何变化”，不发起 I/O，便于测试与复用 |

`qms-kernel` 的模块声明表明它是纯函数集合，涵盖事件闭环、FSM、Gate、引用、对象工作流、保留策略、召回数量平衡、收件箱投递等。API 层的文档注释则明确要求：每个租户范围请求开启一个事务，只从已认证的服务端上下文锁定 `tenant_id`，把身份来源限制在服务器侧实现中。

这种分工决定了对接契约：

1. 控制器不应自行判断业务合法性，而应组装参数并调用内核函数。
2. 控制器不应直接写业务记录而不进入 `begin_tenant` 事务。
3. 内核返回的业务拒绝必须转换为平台错误信封，或在成功路径上被持久化。
4. 审计记录不是副作用日志，而是可链式校验的主数据，必须由控制器在事务内写入。
5. `tenant_id` 与 `actor` 由 API 层确定；内核函数仅接收它们作为参数，不从 HTTP 头获取。

## 项目结构

API 主进程读取配置、创建数据库连接池，再把连接池放进 `AppState`，随后构建 Axum Router 并启动 TCP 监听。Router 注册全部 `/api/v1/*` 路由；中间件按外层到内层顺序处理请求 ID、认证、调用保护与幂等性；最后进入具体路由处理器。

```mermaid
graph TB
    Main["qms-api 主进程"]
    Config["应用配置"]
    Pool["SQLx PgPool"]
    State["AppState"]
    Router["Axum Router"]
    Middleware["请求 ID 与认证中间件"]
    Routes["业务路由模块"]
    Kernel["qms-kernel 纯函数"]
    DB[("PostgreSQL")]
    Source["源系统外部接口"]

    Main --> Config
    Main --> Pool
    Pool --> State
    State --> Router
    Router --> Middleware
    Middleware --> Routes
    Routes --> Kernel
    Routes --> Pool
    Routes --> DB
    Kernel --> DB
```

图表来源
- [main.rs:18-48](file://crates/qms-api/src/main.rs#L18-L48)
- [lib.rs:24-50](file://crates/qms-api/src/lib.rs#L24-L50)

**章节来源**
- [main.rs:1-48](file://crates/qms-api/src/main.rs#L1-L48)
- [lib.rs:1-50](file://crates/qms-api/src/lib.rs#L1-L50)

## 核心组件

### 请求与鉴权上下文

`AuthContext` 携带请求所需的业务身份。它包括执行者、租户、可选会话 ID、身份来源以及站点范围。站点范围为空表示该执行者可访问整个租户。

`resolve_token` 优先匹配固定 Agent token，再匹配来源系统 token，然后回退到人登录会话。所有分支都经过 RLS 隔离查询固定 Actor，并保证 `tenant_id` 与 `actor.id` 属于同一租户。任何头部都不被信任，`x-tenant-id` 和 `x-actor-id` 会被显式拒绝。

`ReqCtx` 把 `AuthContext`、请求 ID 和 Act-As 委派统一成路由提取器。控制器通常只使用它的 `tenant_id()`、`actor_id()`、`actor_kind()` 以及 `authorize(...)` 辅助方法，不再直接操作 `extensions`。

**章节来源**
- [auth.rs:20-60](file://crates/qms-api/src/auth.rs#L20-L60)
- [auth.rs:100-200](file://crates/qms-api/src/auth.rs#L100-L200)
- [routes/mod.rs:35-85](file://crates/qms-api/src/routes/mod.rs#L35-L85)
- [middleware.rs:100-200](file://crates/qms-api/src/middleware.rs#L100-L200)

### 租户事务与审计链

`begin_tenant` 打开事务并通过 `set_config` 设置 `app.tenant_id` 和 `app.allowed_sites`。这些运行时配置最终由 PostgreSQL 行级安全策略消费。因此，不在事务中调用的查询无法获得正确的租户上下文。

`append_audit` 在同一事务内使用 advisory lock 串行写入一条审计记录，并从最近一条记录计算前哈希。这条链是 append-only 的数据，不是可选日志；若持久化失败，整个命令不能标记为成功。

`cloudevent` 和 `insert_outbox` 用于把业务变更序列化为 CloudEvents 并写入事务内的出站队列。Outbox 提交后，后台 Worker 才能安全消费。

**章节来源**
- [db.rs:1-90](file://crates/qms-api/src/db.rs#L1-L90)
- [db.rs:90-234](file://crates/qms-api/src/db.rs#L90-L234)

### 平台错误信封

`ApiError` 是唯一被中间件识别的错误类型。它的 `into_response` 渲染 `{code, message, details}`，而外层 `request_id_middleware` 在客户端或服务端错误时补充 `request_id`。

`sqlx::Error` 被自动转换成 `NOT_FOUND`、`DATABASE_ERROR` 或其他内部错误。`Sqlstate`、约束名等诊断信息放在 `details` 中，而非错误消息正文，以避免暴露底层存储细节。

**章节来源**
- [error.rs:1-121](file://crates/qms-api/src/error.rs#L1-L121)

## 架构总览

下面展示一次完整命令的典型时序。它以事件变更为示例，但模式适用于对象变更、保留评估、召回提交和验收回合。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant API as "qms-api 路由控制器"
    participant Auth as "鉴权上下文"
    participant Tx as "租户事务"
    participant Kernel as "qms-kernel 纯函数"
    participant Store as "PostgreSQL"
    participant Outbox as "出站队列"

    Client->>API: "POST /events/{id}/transition"
    API->>Auth: "从扩展加载 ReqCtx"
    Auth-->>API: "tenant_id、actor、授权上下文"
    API->>Tx: "begin_tenant(tenant_id)"
    Tx->>Store: "SET app.tenant_id"
    API->>Kernel: "check_transition(事件旧状态、动作、证据快照)"
    Kernel-->>API: "新状态或拒绝原因"
    API->>Store: "UPDATE 事件为新状态"
    API->>Tx: "append_audit(动作、类别、负载)"
    API->>Outbox: "insert_outbox(CloudEvent)"
    Tx->>Store: "COMMIT"
    Store-->>Client: "OK"
    Note over Kernel,Store: "返回值决定持久化结果"
```

图表来源
- [routes/events.rs:24-55](file://crates/qms-api/src/routes/events.rs#L24-L55)
- [routes/mod.rs:86-160](file://crates/qms-api/src/routes/mod.rs#L86-L160)
- [routes/mod.rs:161-250](file://crates/qms-api/src/routes/mod.rs#L161-L250)
- [db.rs:40-90](file://crates/qms-api/src/db.rs#L40-L90)

## 详细组件分析

### 调用约定

每条变更路由遵循同一骨架：

1. 由 Axios/Rust 模型反序列化请求体。
2. 通过 `ReqCtx` 取得 `tenant_id` 与 `actor`。
3. 可选字段走 API 层验证，例如 JSON 格式、必填键、UUID 值。
4. 调用 `begin_tenant` 建立事务。
5. 从事务加载当前状态或最新快照。
6. 调用内核函数判定“能做什么”和“可能变成什么”。
7. 用 SQLx 写入新状态。
8. 在同一个事务里追加审计记录。
9. 根据策略投递 CloudEvent。
10. 提交事务并返回结构化响应。
11. 任一步抛出 `ApiError`。

这一顺序的关键点是：**内核没有权限，也没有 I/O**。它只回答决策问题；API 负责事务边界、身份绑定、错误映射和持久化。

**章节来源**
- [routes/mod.rs:86-160](file://crates/qms-api/src/routes/mod.rs#L86-L160)
- [db.rs:40-90](file://crates/qms-api/src/db.rs#L40-L90)
- [routes/objects.rs:25-50](file://crates/qms-api/src/routes/objects.rs#L25-L50)

### 职责边界对照表

| 事项 | `qms-kernel` | `qms-api` |
|---|---|---|
| “能否执行” | 提供 Gate、Transition、Retention、Closure、Recall Balance 规则 | 决定是否在 HTTP 层面接受请求 |
| “做了之后是什么” | 返回目标状态、闭包评估、保留决定、数量差异 | 用 SQLx 落盘并生成响应视图 |
| `tenant_id` | 以参数形式传入，不做身份推导 | 从 `AuthContext` 抽取，禁止来自调用方头部 |
| `actor` | 接收执行者标识，用于签名和 Gate 校验 | 完成 token 解析并填充 `ReqCtx` |
| 事务 | 无 I/O，不可感知 | 用 `begin_tenant` 开始，包裹所有读写的原子边界 |
| 审计 | 负责记录数据的 SM3 构造 | 调用 `append_audit`，并把拒绝与安全检查也入链 |
| Outbox | 提供投递结果和重试判定 | 在命令成功后插入 `PENDING` 事件 |
| 错误 | 返回业务拒绝、指纹错误或领域错误 | 渲染为 `{code, message, details, request_id}` |

这个对照表说明：不要把状态判断写成裸 SQL；也不要让内核承担身份注入或事务提交。

### 关键路由到内核函数的映射

```mermaid
flowchart LR
    Events["/events"] --> KernelEvents["事件 FSM、证据、闭包"]
    Objects["/objects"] --> KernelObjects["对象合同与事务工作流"]
    Retention["/retention"] --> KernelRetention["保留评估"]
    Recalls["/recalls"] --> KernelRecall["召回数量平衡"]
    Acceptance["/acceptance"] --> KernelAcceptance["五道验收门"]
    Outbox["/outbox"] --> KernelOutbox["投递状态、重试预算"]
```

#### 事件路由

事件控制类是典型模板：

- `load_event` 按 `tenant_id` + `id` 加载当前质量事件。
- `linked_evidence` 收集相关来源版本及其版本号和载荷哈希。
- 路由处理器把这些数据和事件当前状态交给内核。
- `qms-kernel` 中的 FSM 负责校验状态机转换、动作是否允许以及证据条件。
- 闭包模块则综合测试要求、证据新鲜度、管控措施、CAPA 和来源同步健康度，决定关闭或释放仍受阻的原因。
- 路由在收到新状态后更新记录、写入审计链，并生成 CloudEvent。

`MAX_EVIDENCE_AGE_SECONDS` 定义证据过期的边界；`ClosureInput` 把测试、证据、管控、CAPA 和来源同步情况一次性传入闭包评估。

**章节来源**
- [routes/events.rs:24-55](file://crates/qms-api/src/routes/events.rs#L24-L55)
- [routes/events.rs:55-140](file://crates/qms-api/src/routes/events.rs#L55-L140)
- [kernel_closure.rs:1-150](file://crates/qms-kernel/src/closure.rs#L1-L150)

#### 对象路由

对象层明确自身边界：对象注册表和状态转移由 `qms-kernel::objects` 维护，请求体只能携带记录数据，不能覆盖协议。

- `workflow_error` 把工作流领域的拒绝分类为找不到对象、缺失必填字段、需签名或 Gate 拒绝。
- `ownership` 区分 QMS 自有与来源自有记录，从而决定审计类别。
- `require_contract` 是注册的白名单入口，不在登记列表的对象不会成为工作流对象。
- `payload_from_body` 剥离保留密钥，避免把 `dry_run`、`reason` 等业务信封误认为记录属性。
- `record_json` 只展示实际存在的列，不泄露内部存储布局。

**章节来源**
- [routes/objects.rs:25-90](file://crates/qms-api/src/routes/objects.rs#L25-L90)
- [routes/objects.rs:90-200](file://crates/qms-api/src/routes/objects.rs#L90-L200)
- [kernel_objects.rs:1-80](file://crates/qms-kernel/src/objects.rs#L1-L80)

#### 保留路由

保留评估不允许调用方伪造缩短保留期的字段。路由的 `load_facts` 必须从真实存储派生：

- 从 `object_records` 或 `source_record_versions` 取出记录和发生时间。
- 单独查询法律扣留和研究调查状态。
- 把 `record_category`、产品参考、实体参考、记录时间和货架期端点组合成 `RecordFacts`。
- 调用内核 `evaluate`，把返回的 `RetentionDecision` 序列化为 `retained_until`、`disposable` 以及阻碍项。

**章节来源**
- [routes/retention.rs:1-60](file://crates/qms-api/src/routes/retention.rs#L1-L60)
- [routes/retention.rs:60-240](file://crates/qms-api/src/routes/retention.rs#L60-L240)

#### 召回路由

召回涉及的数量平衡规则在 `qms-kernel::recall` 中定义。受影响总量必须是库存占用、待处置回收、已处置、受控运输未回收五个互斥类别的和；任何差值都必须有命名解释。

API 层需要确保：

- 批次引用、数量、单位和类别由载荷输入，再由内核检查合法性和互斥性。
- 总数不平衡时不得提交。
- 法定回收记录与普通数量分配分属不同通道，但共享同一账户一致性原则。

**章节来源**
- [kernel_recall.rs:1-80](file://crates/qms-kernel/src/recall.rs#L1-L80)

#### 验收路由

验收模块的文档强调：判决必须从已存记录重新计算，不能静默变绿；风险较高的缺口不能被豁免；技术证据不能替代 go-live 所需的七方批准。

路由实现了五类常量对象，并定义阻断项的结构：

- 缺少版本、环境、样本、责任人、证据
- 预期、实际或未解释的差异
- 未关闭缺陷和高风险缺陷
- 缺少签批项
- 需要复测的失败轮次

`approve_disposal`、`place_hold`、`release_hold`、`record_round`、`list_gates` 分别对应验收流程的注册、持有、释放、记录和查询能力。

**章节来源**
- [routes/acceptance.rs:1-40](file://crates/qms-api/src/routes/acceptance.rs#L1-L40)
- [routes/acceptance.rs:40-120](file://crates/qms-api/src/routes/acceptance.rs#L40-L120)

#### Outbox 路由

Outbox 路由只做可见性和人工重放。成功投递的决定由 `qms-kernel::outbox` 表达：

- 已交付的消息不能再尝试。
- 死信需要先人工重放。
- 过期命令不能复活，必须重新下发。
- 最大尝试次数必须是正数。

`replay_outbox` 先进行 `AuthorizeExt` 授权，再读取当前出站记录。若已发布或过期，则立即回滚事务；否则将尝试次数归零或递增，并把状态重置为 `PENDING`，随后追加审计日志。

**章节来源**
- [routes/outbox.rs:1-80](file://crates/qms-api/src/routes/outbox.rs#L1-L80)
- [routes/outbox.rs:80-190](file://crates/qms-api/src/routes/outbox.rs#L80-L190)

### 鉴权注入时机

`tenant_id` 与 `actor` 的确定发生在请求进入业务路由之前：

```mermaid
flowchart TD
    Start["HTTP 请求"] --> PathCheck{"是否为公开路径"}
    PathCheck -->|"是"| Continue["继续下游处理"]
    PathCheck -->|"否"| ReadHeader["读取 Authorization Bearer 令牌"]
    ReadHeader --> ResolveToken["resolve_token"]
    ResolveToken --> RejectBad{"令牌无效"}
    RejectBad -->|"是"| Unauthorized["UNAUTHENTICATED"]
    RejectBad -->|"否"| TrustCheck{"是否存在 x-tenant-id<br/>或 x-actor-id 头部"}
    TrustCheck -->|"存在"| SecurityAudit["拒绝并追加安全审计"]
    TrustCheck -->|"不存在"| ExtendRequest["注入 AuthContext 与请求 ID"]
    ExtendRequest --> Delegation{"是否携带 Act-As 引用"}
    Delegation -->|"是"| LoadDelegation["按 tenant_id 加载委派"]
    Delegation -->|"否"| Route["进入业务路由"]
```

图表来源
- [middleware.rs:100-220](file://crates/qms-api/src/middleware.rs#L100-L220)
- [auth.rs:160-240](file://crates/qms-api/src/auth.rs#L160-L240)

关键点如下：

| 注入时机 | 具体内容 |
|---|---|
| 公开路径放行 | `/health` 和 `/api/v1/auth/login` 不经过身份验证 |
| 令牌解析 | 固定 Agent token、来源系统 token、人登录会话依次匹配 |
| 租户锁定 | 固定 Actor 查询与站点范围读取均使用租户事务 |
| 头部白名单 | `x-tenant-id` 和 `x-actor-id` 一律拒绝 |
| 委托解析 | `DELEGATION_HEADER` 必须是 UUID，并按 `tenant_id` 加载 |
| 路由可用 | `ReqCtx` 可从请求提取器获取 |

内核只做两件事：使用传入的 `Actor` 与 `Gate` 校验动作，并记录委派元数据；它不知道 HTTP 头，也不重建请求上下文。

**章节来源**
- [middleware.rs:1-120](file://crates/qms-api/src/middleware.rs#L1-L120)
- [middleware.rs:120-220](file://crates/qms-api/src/middleware.rs#L120-L220)
- [routes/mod.rs:161-250](file://crates/qms-api/src/routes/mod.rs#L161-L250)

### 错误传播链路

内核错误不会直接落到 HTTP 层。正确链路如下：

```mermaid
flowchart TD
    Kernel["内核返回错误"] --> Category{"错误类别"}
    Category -->|"工作流未知对象"| NotFound["OBJECT_UNKNOWN → NOT_FOUND"]
    Category -->|"缺少必填字段"| Unprocessable["VALIDATION_FAILED → 422"]
    Category -->|"需签名"| Precondition["SIGNATURE_REQUIRED → 412"]
    Category -->|"Gate 拒绝"| Denial["denial_error"]
    Database["SQLx 错误"] --> SqlState["RowNotFound"]
    SqlState --> NotFound2["NOT_FOUND"]
    Database --> DbError["其他数据库错误 → DATABASE_ERROR"]
    ApiError["ApiError"] --> Envelope["{code, message, details}"]
    Envelope --> RequestId["request_id_middleware 补充 request_id"]
```

图表来源
- [routes/objects.rs:36-55](file://crates/qms-api/src/routes/objects.rs#L36-L55)
- [routes/mod.rs:105-120](file://crates/qms-api/src/routes/mod.rs#L105-L120)
- [error.rs:80-121](file://crates/qms-api/src/error.rs#L80-L121)
- [middleware.rs:60-100](file://crates/qms-api/src/middleware.rs#L60-L100)

需要注意三个容易出错的环节：

1. **Gate 拒绝不一定等于未认证。** `Denial::Unauthenticated` 返回 401，其余拒绝通常返回 403，但拒绝本身会触发安全审计。
2. **业务拒绝不等同于数据库异常。** 内核的业务错误应该显式映射到 `ApiError`，而不是让 `DbError` 掩盖语义。
3. **非信封响应会被中间件补全。** 如果路由提前返回普通 JSON 且状态码处于错误区间，外层也会强制套上 `code`、`message`、`details` 和 `request_id`，但最好始终返回 `ApiError`，以便 `details` 可被单元测试精确断言。

**章节来源**
- [error.rs:1-121](file://crates/qms-api/src/error.rs#L1-L121)
- [routes/mod.rs:100-210](file://crates/qms-api/src/routes/mod.rs#L100-L210)

### 常见对接问题

#### 在路由中误把 SQL 查询当作状态判断

路由可以读数据库，但业务状态机必须以内核为准。例如事件的状态迁移、对象的初始态与转移、验收门的版本与关闭条件、保留规则的适用对象类型都应交给 `qms-kernel`。SQL 查询用于加载事实快照，不能跳过内核做“看起来能通过”的判断。

正确做法是：

- 用事务查旧状态。
- 把旧状态、载荷、证据和相关事实传给内核。
- 按内核返回的新状态执行更新。
- 把拒绝原样转化为平台错误。

#### 未开启事务导致审计链不完整

审计链中的每条记录都要引用前一记录的 `prev_hash`。若在事务外写入审计记录，会出现以下风险：

- 多租户并发可能读到错误的上一哈希基线。
- 业务记录提交而审计记录回滚，出现数据不一致。
- 对同租户审计表没有 advisory lock 保护的独立事务可能造成哈希分歧。

正确做法是让 `append_audit` 在 `begin_tenant` 打开的同一个事务内执行，并在提交后再向调用方返回成功。

#### 幂等键与内核指纹混淆

`qms-kernel::idempotency::fingerprint` 不仅包含请求体，还包含 HTTP 方法和路径。这意味着同一幂等键两次提交相同路径与载荷会得到相同指纹，但如果载荷不同，则会算出不同的指纹并被检测到。

常见误解包括：

| 误解 | 正确含义 |
|---|---|
| “只要 idempotency key 一样就算幂等” | 只有方法、路径和载荷都相同时才是同一指纹 |
| “幂等指纹等于内核状态指纹” | 幂等指纹用于识别重复 HTTP 调用，内核指纹用于识别同一业务动作 |
| “重放旧请求总能命中缓存” | 旧载荷变化会生成新指纹，必须被拒绝 |
| “幂等键可跨用户或租户重用” | 幂等键必须在正确的作用域内绑定 |

对接时应确保：

1. 幂等键由上层调用栈唯一生成。
2. 指纹计算方法与 `fingerprint` 保持一致。
3. 幂等判定与业务状态机都在同一事务范围内。
4. 重试时不要仅依赖后端成功，必须用幂等键防止重复落地。

**章节来源**
- [kernel_idempotency.rs:1-18](file://crates/qms-kernel/src/idempotency.rs#L1-L18)
- [routes/mod.rs:250-280](file://crates/qms-api/src/routes/mod.rs#L250-L280)

### 出站投递链路

Outbox worker 不承担所有权逻辑：发送成功不代表来源系统完成了隔离审查。控制命令只能通过业务 API 送达，绝不能直接写源数据库。

```mermaid
flowchart TD
    Command["命令成功进入事务"] --> Insert["insert_outbox(PENDING)"]
    Insert --> Commit["提交事务"]
    Commit --> Lease["worker 按 lease 抢占消息"]
    Lease --> Send["向配置的唯一 endpoint 发送明文 HTTP 请求"]
    Send --> Success{"发送是否成功"}
    Success -->|"是"| RecordAttempt["记录投递结果"]
    RecordAttempt --> Publish["标记已发布"]
    Success -->|"否"| Backoff["等待下次重试"]
    Backoff --> Budget{"剩余尝试次数"}
    Budget -->|"还有"| Reclaim["下一次循环再次抢占"]
    Budget -->|"耗尽"| DeadLetter["进入死信"]
    DeadLetter --> Replay["仅人类可通过 /outbox/:id/replay 重放"]
```

图表来源
- [outbox_worker.rs:1-70](file://crates/qms-api/src/outbox_worker.rs#L1-L70)
- [outbox_worker.rs:140-240](file://crates/qms-api/src/outbox_worker.rs#L140-L240)
- [routes/outbox.rs:80-190](file://crates/qms-api/src/routes/outbox.rs#L80-L190)
- [db.rs:150-200](file://crates/qms-api/src/db.rs#L150-L200)

Worker 的 `Endpoint::from_url` 要求明文 HTTP，并通过内核 `assert_business_api_channel` 阻止直连源数据库。TLS 终结必须由前置代理完成。

**章节来源**
- [outbox_worker.rs:1-120](file://crates/qms-api/src/outbox_worker.rs#L1-L120)
- [routes/outbox.rs:1-190](file://crates/qms-api/src/routes/outbox.rs#L1-L190)

## 依赖关系分析

```mermaid
graph TB
    ApiMain["qms-api main"]
    Lib["qms-api lib"]
    Mid["qms-api middleware"]
    Auth["qms-api auth"]
    Routes["qms-api routes"]
    Db["qms-api db"]
    Error["qms-api error"]
    Kernel["qms-kernel"]

    ApiMain --> Lib
    Lib --> Mid
    Lib --> Routes
    Routes --> Auth
    Routes --> Db
    Routes --> Error
    Routes --> Kernel
    Db --> Kernel
    Mid --> Kernel
    Auth --> Kernel
```

图表来源
- [main.rs:18-48](file://crates/qms-api/src/main.rs#L18-L48)
- [lib.rs:8-30](file://crates/qms-api/src/lib.rs#L8-L30)
- [kernel_lib.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)

从编译依赖看，`qms-kernel` 不反向依赖 `qms-api`。这是保持内核纯函数、易于单元测试的基础。API 层可以大量引用内核枚举、错误类型和工作流契约，但内核不需要知道 HTTP、Axum 或 SQLx。

需要注意的间接耦合：

- 审计哈希算法由 `qms_kernel::audit` 提供，API 只负责写入。
- `qms_kernel::canonical` 提供 `sm3_hex`，既用于审计链，也用于幂等指纹和密码哈希。
- 请求上下文虽然由 `qms-api` 维护，但其 `Actor`、`Gate`、`IdentityKind` 定义在内核，使授权判定保持稳定。
- 错误映射集中在 `routes/mod.rs` 的 `denial_error` 和对象工作流的 `workflow_error`，避免分散到每个处理器。

## 性能考虑

- `PgPoolOptions` 默认最多 10 个连接，并带 10 秒获取超时。路由层应保持单次命令的事务时间短，避免长事务持有连接。
- 事件证据汇总可能涉及多条来源版本查询，应把必要字段合并成只读视图或使用分批查询，避免在一个响应中拉取过大载荷。
- 审计写入使用同一事务内 advisory lock，这保证了链串行，但也意味着高并发下写入会排队。审计表应按租户归档或定期归档，避免单租户链无限增长。
- Outbox 批量抓取通过 `batch_size` 控制，建议结合租户规模与网络延迟调整，避免一次抢占过多长耗时消息。
- 前端附件上传禁用了 Axum 默认 2 MiB 主体限制，外层已用 8 MiB 上限兜底。路由处理器仍需验证二进制大小与内容类型，防止存储膨胀。

## 故障排查指南

| 现象 | 首要核查位置 | 解决思路 |
|---|---|---|
| 所有请求报 `CALLER_CONTROLLED_IDENTITY_REJECTED` | `middleware::auth_middleware` | 检查客户端是否传入了 `x-tenant-id` 或 `x-actor-id` 头部 |
| 审计链后续记录哈希校验失败 | `db::append_audit` | 确认写入始终在同一租户事务内，并且没有绕过 ORM 插入审计表 |
| 事件关闭显示仍受阻 | `routes/events` 的事件快照与 `kernel_closure` | 检查证据是否过期、测试是否为缺失或未复核、CAPA 是否有效、来源同步是否已对齐 |
| 对象创建返回 `OBJECT_UNKNOWN` | `routes/objects::require_contract` | 检查对象名称是否登记在 `qms-kernel::objects::OBJECT_NAMES` 及 `ObjectContract` 中 |
| 保留评估总返回不可删除 | `routes/retention::load_facts` | 检查是否真的存在法律扣留、调查扣留或记录分类为空 |
| 验收门总是失败 | `routes/acceptance` | 核对版本、环境、样本、责任人、预期值、实际值和所需签批 |
| 退出码 1 且输出 `qms-api: {error}` | `main::run` | 查看配置、数据库 URL、环境变量与连接池初始化 |
| 调试数据库错误详情 | `error::From<sqlx::Error>` | 关注 `details.sqlstate` 和 `details.constraint`，不要打印原始 `db.message` |
| Outbox 消息一直挂起 | `outbox_worker` 与 `routes/outbox` | 查看 `status`、`attempts`、`dead_lettered_at`、`expired_at` 与 `next_attempt_at` |

**章节来源**
- [middleware.rs:100-220](file://crates/qms-api/src/middleware.rs#L100-L220)
- [db.rs:90-200](file://crates/qms-api/src/db.rs#L90-L200)
- [error.rs:80-121](file://crates/qms-api/src/error.rs#L80-L121)
- [routes/outbox.rs:1-120](file://crates/qms-api/src/routes/outbox.rs#L1-L120)

## 结论

`qms-api` 与 `qms-kernel` 的边界可以用一句话概括：

- 内核负责“能不能做”和“做完之后变成什么”。
- API 负责“谁做的”“在哪里做”“如何用事务把状态、审计链和出站事件一起提交”。

只要遵循这个分工，就能稳定满足以下目标：

1. 所有业务决策在内核中以纯函数表达，可独立测试。
2. 身份只从服务端解析，绝不信任调用方头部。
3. 业务更改、审计记录和 Outbox 事件处于同一事务。
4. 业务错误统一映射到 `{code, message, details, request_id}`。
5. 幂等指纹包含方法、路径和载荷，不被简单重复的请求键误导。
6. 外部命令只走明文 HTTP 业务通道，不落库、不越权、不死锁。

对接评审时，可以把本次文档的六项主题作为检查清单：调用约定、职责边界、路由映射、鉴权注入、错误传播和常见陷阱。任何一个遗漏都可能带来状态不一致、审计断链或鉴权绕过的严重问题。