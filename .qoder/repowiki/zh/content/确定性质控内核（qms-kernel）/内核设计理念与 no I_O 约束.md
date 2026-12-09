# 内核设计理念与 no I/O 约束

<cite>
**本文档引用的文件**
- [lib.rs](file://crates/qms-kernel/src/lib.rs)
- [Cargo.toml](file://crates/qms-kernel/Cargo.toml)
- [traits.rs](file://crates/qms-kernel/src/traits.rs)
- [command.rs](file://crates/qms-kernel/src/command.rs)
- [schema.rs](file://crates/qms-kernel/src/schema.rs)
- [idempotency.rs](file://crates/qms-kernel/src/idempotency.rs)
- [auth.rs](file://crates/qms-api/src/auth.rs)
- [lib.rs](file://crates/qms-api/src/lib.rs)
- [acceptance.rs](file://crates/qms-kernel/tests/acceptance.rs)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能与设计权衡](#性能与设计权衡)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 引言

qms-kernel 是 OMNI-QMS 的业务规则层。它不实现 HTTP、数据库查询、网络请求或随机数生成，而是把所有可复用的领域决策表达为「给定当前状态与输入参数，输出新状态或错误」的纯函数。这个选择的核心价值在于：业务规则可以被穷举测试、可以在 API 端和独立验证器中复用，也可以被 Auto-OQ 证据检查调用，而不必重启数据库或注入运行时。

本章节重点说明四项设计原则。第一，内核只暴露确定性函数；第二，依赖边界被刻意限制在 `serde`、`chrono`、`uuid`、`sm3` 等基础库；第三，持久化、鉴权与中间件完全属于 qms-api；第四，同一份内核可同时服务 API、CLI 与验证器。最后给出一个最小调用路径，并列出常见误区。

**本节来源**
- [lib.rs:1-8](file://crates/qms-kernel/src/lib.rs#L1-L8)

## 项目结构

qms-kernel 以 crate 形式提供二进制名称 `qms_kernel`，并通过顶层 `lib.rs` 统一导出模块。每个主要业务能力对应一个源文件，例如命令、审核、保留期、召回、资格确认、溯源、事件、审计、签名等。公共能力集中在 `canonical`、`schema`、`command`、`idempotency` 和 `traits` 中，由 `lib.rs` 明确声明公开接口。

```mermaid
graph TB
    kernel_lib["内核 lib.rs<br/>公开模块重导出"]
    domain_modules["领域模块<br/>命令、审核、对象工作流等"]
    canonical["规范化与 SM3 摘要"]
    schema_validator["小型 JSON Schema 校验器"]
    trait_schema["Trait 定义与负载校验"]
    idempotency["幂等指纹"]

    kernel_lib --> domain_modules
    kernel_lib --> canonical
    kernel_lib --> schema_validator
    kernel_lib --> trait_schema
    kernel_lib --> idempotency
```

**图表来源**
- [lib.rs:10-45](file://crates/qms-kernel/src/lib.rs#L10-L45)
- [Cargo.toml:13-22](file://crates/qms-kernel/Cargo.toml#L13-L22)

**本节来源**
- [lib.rs:10-45](file://crates/qms-kernel/src/lib.rs#L10-L45)
- [Cargo.toml:1-22](file://crates/qms-kernel/Cargo.toml#L1-L22)

## 核心组件

### 纯函数范式

内核中的业务规则以输入状态加参数的函数形式存在。命令验证函数接收已构造好的命令对象、已有命令 ID 集合以及时间，返回错误或空结果；命令是否仍可投递由截止时间函数决定；目标版本前置条件通过版本比较函数完成。所有这些都无需任何外部句柄。

典型职责划分如下。

| 职责 | 所属层 | 是否允许 I/O | 示例函数族 |
|---|---|---:|---|
| 业务规则判断 | qms-kernel | 否 | 命令验证、版本校验、截止时间检查 |
| Schema 校验 | qms-kernel | 否 | Schema 编译与实例校验 |
| Trait 定义与负载校验 | qms-kernel | 否 | Trait 查找与负载验证 |
| 认证与角色解析 | qms-api | 是 | Token 解析、Actor 加载 |
| 事务与 SQL | qms-api | 是 | 租户事务、审核写入、数据读写 |
| HTTP 路由与中间件 | qms-api | 是 | Router 组装、ID 限流、认证中间件 |
| 幂等指纹 | qms-kernel | 否 | 方法、路径、请求体字节组合后求摘要 |

这种划分使同一份业务规则能够同时被 HTTP 请求、管理命令、离线验证器和自动化测试直接调用。

**本节来源**
- [command.rs:1-30](file://crates/qms-kernel/src/command.rs#L1-L30)
- [idempotency.rs:1-18](file://crates/qms-kernel/src/idempotency.rs#L1-L18)

### no I/O / no_std-like 依赖边界

qms-kernel 的 `[dependencies]` 只有 `serde`、`serde_json`、`uuid`、`chrono`、`sm3`。这意味着：

1. 内核不持有连接池、HTTP 客户端、存储客户端或日志框架。
2. 时间可以来自调用方传入的 `DateTime<Utc>`，而不是读取系统时钟。
3. 唯一性可以使用 `uuid::Uuid`，但不需要全局随机种子或异步调度。
4. 所有失败以返回值或错误枚举表示，便于测试断言具体分支。
5. 对 JSON Schema 的支持是一个受限子集，禁止关键字会触发编译前语义之外的显式错误，使模型变更更容易审查。

该限制的直接好处是可以穷举状态空间。命令字段为空、重复、过期、授权类型未知、截止时间早于当前时间等路径都可以用固定参数覆盖。

**本节来源**
- [Cargo.toml:13-22](file://crates/qms-kernel/Cargo.toml#L13-L22)
- [schema.rs:1-35](file://crates/qms-kernel/src/schema.rs#L1-L35)

### 设计取舍：内核只做业务正确性

内核把「这件事对不对」的职责与「怎样取得身份、怎样写库、怎样落盘」的职责分开。

| 关注点 | qms-kernel | qms-api |
|---|---|---|
| 身份来源 | 不关心 | 从会话或配置化 agent/source token 解析 |
| 鉴权结果 | 接受确定的 `Actor`、`Gate`、`IdentityKind` | 负责解密 token、查 actor、计算 site scope |
| 持久化 | 不访问数据库 | 使用 SQLx 打开事务并提交变更 |
| 中间件 | 不涉及 | 处理请求 ID、认证、幂等、路由顺序 |
| 测试范围 | 确定函数与数据结构 | 接受测试、并发、RLS 隔离、端到端流程 |
| CLI 复用 | 可直接导入 | 不负责终端交互 |

这样拆分后，qms-api 中的认证逻辑、租户上下文、行级安全、事务边界仍然完整，但 qms-kernel 的判定不再随部署形态变化。qms-admin 或独立验证器只需构造旧状态、调用 kernel 函数，并把返回的新状态交给自己的存储层。

**本节来源**
- [auth.rs:1-30](file://crates/qms-api/src/auth.rs#L1-L30)
- [lib.rs:1-8](file://crates/qms-api/src/lib.rs#L1-L8)
- [command.rs:1-30](file://crates/qms-kernel/src/command.rs#L1-L30)

### lib.rs 的公开 re-export 结构

`lib.rs` 首先以文档注释明确 crate 契约：无 I/O、每条规则都是纯函数、可用于单元与 Auto-OQ 证据运行。随后用 `pub mod` 列出全部可见模块，最后在模块粒度之上重新导出三个通用能力：`canonicalize`、`digest_value`、`sm3_hex` 以及 `CanonicalError`。

该分层方式带来两个效果：

1. 领域模块保持内部结构自由，只有顶层模块和少数共享能力进入公共 API。
2. 使用者不需要知道规范化发生在哪个子文件，只需要导入 `qms_kernel::canonical::{...}`。

```mermaid
flowchart TD
    TopLib["qms-kernel lib.rs"]
    PubModules["pub mod 领域模块"]
    SharedExports["shared 共享类型与能力"]
    Users["API / CLI / 验证器"]

    TopLib --> PubModules
    TopLib --> SharedExports
    PubModules --> Users
    SharedExports --> Users
```

**图表来源**
- [lib.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)

**本节来源**
- [lib.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)

### 多端复用方式

同一份内核可以被三类使用者消费。

```mermaid
graph LR
    ApiLayer["qms-api<br/>认证、事务、SQL、中间件"]
    Kernel["qms-kernel<br/>确定性领域函数"]
    Cli["qms-admin CLI"]
    Validator["独立验证器"]
    Database["SQLx / PostgreSQL"]

    ApiLayer --> Kernel
    Cli --> Kernel
    Validator --> Kernel
    ApiLayer --> Database
```

**图表来源**
- [lib.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)
- [auth.rs:1-30](file://crates/qms-api/src/auth.rs#L1-L30)

API 层承担认证、token 解析、租户与 actor 载入以及 SQL 操作；内核只拿到已经解析完成的身份对象和业务输入。CLI 或验证器可以直接构造同样的输入，从而走相同的校验路径。

**本节来源**
- [lib.rs:20-45](file://crates/qms-api/src/lib.rs#L20-L45)
- [auth.rs:1-30](file://crates/qms-api/src/auth.rs#L1-L30)

## 架构总览

下图展示内核在内外的整体位置。API 负责网络、认证、租户隔离与事务；内核负责契约、门禁、状态机、审计链、保留期、召回、交付、同步、事件等规则的确定性执行。

```mermaid
graph TB
    Request["HTTP 请求"]
    Middleware["Axum 中间件"]
    Routes["routes 路由层"]
    Auth["auth 层<br/>token 到 Actor"]
    ApiDb["qms-api<br/>SQLx 与租户事务"]
    Kernel["qms-kernel<br/>确定性函数"]
    Persistence["PostgreSQL"]

    Request --> Middleware
    Middleware --> Routes
    Routes --> Auth
    Auth --> ApiDb
    ApiDb --> Kernel
    Kernel --> ApiDb
    ApiDb --> Persistence
```

**图表来源**
- [lib.rs:1-20](file://crates/qms-api/src/lib.rs#L1-L20)
- [lib.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)

## 详细组件分析

### 命令与控制指令验证

控制命令携带唯一命令 ID、目标来源系统、目标引用、目标版本号、授权依据和截止时间。内核不发送命令，也不检查来源系统数据库；它只保证命令本身满足平台侧安全前提，包括不能为空、不能重复、必须指定版本、必须是已知授权类型、截止时间不能已经过去。

命令验证分为发布时校验与投递时校验。发布阶段检查命令完整性、去重、目标和授权字段；投递阶段再单独检查截止时间。这样可以区分“请求无效”和“命令已过期”两类原因。

```mermaid
flowchart TD
    Start(["收到 ControlCommand"])
    Id["校验命令 ID 非空"]
    Duplicate{"命令 ID 是否重复"}
    Target["校验目标系统与目标引用"]
    Version["校验目标版本存在"]
    AuthKind["校验授权类型"]
    DeadlinePast{"截止时间为过去"}
    ValidateResult["返回成功或命令错误"]
    Deliver["投递阶段检查截止时间"]
    Expired{"已过期"}

    Start --> Id --> Duplicate --> Target --> Version --> AuthKind --> DeadlinePast --> ValidateResult
    ValidateResult --> Deliver --> Expired
```

**图表来源**
- [command.rs:30-200](file://crates/qms-kernel/src/command.rs#L30-L200)

命令错误通过带稳定 `code` 的错误枚举表达，便于 API 将其映射为稳定的 HTTP 或审计消息。

**本节来源**
- [command.rs:1-200](file://crates/qms-kernel/src/command.rs#L1-L200)

### JSON Schema 子集校验器

schema 模块实现了一个刻意做小的 JSON Schema 编译器。它只允许白名单关键字，不允许 `pattern`、`not`、`if/then/else`、`multipleOf` 等未支持结构。任何不受支持的关键词都会作为编译错误暴露出来，而不是静默忽略。

这一设计服务于“Fail closed”原则：如果模式声明不可精确验证，内核不会假装通过。

| 维度 | 策略 |
|---|---|
| 关键字 | 白名单支持 |
| 未知类型 | 编译时显式错误 |
| 验证结果 | 空列表成功，否则返回多个 `ValidationIssue` |
| 支持格式 | uuid、date-time、date |
| 引用 | 仅支持 `$defs` 与局部 `$ref` |

**本节来源**
- [schema.rs:1-80](file://crates/qms-kernel/src/schema.rs#L1-L80)
- [schema.rs:80-180](file://crates/qms-kernel/src/schema.rs#L80-L180)

### Trait 定义与负载校验

traits 模块把每个 Trait 的名称、版本、语义、审计要求、索引预算与作用域登记成静态定义。载荷校验先根据名称查找定义，再编译其 schema，最后验证负载。

它返回 `TraitError`，其中包含“未发现 Trait”和“payload 不符合 schema”两种情况。这使得上层既能报注册错误，也能打印具体的路径与问题。

```mermaid
classDiagram
    class TraitDefinition {
        +string name
        +string version
        +string semantics
        +string audit
        +string index_budget
        +string scope
        +schema() Value
    }

    class TraitError {
        <<enum>>
        +Invalid
        +UnknownTrait
        +code() string
        +message() string
    }

    class ValidationIssue {
        +string path
        +string message
    }

    TraitError --> ValidationIssue : "Invalid 分支携带"
```

**图表来源**
- [traits.rs:10-90](file://crates/qms-kernel/src/traits.rs#L10-L90)
- [traits.rs:90-165](file://crates/qms-kernel/src/traits.rs#L90-L165)

**本节来源**
- [traits.rs:1-165](file://crates/qms-kernel/src/traits.rs#L1-L165)

### 幂等指纹

幂等模块将 HTTP 方法、请求路径与原始请求体字节合并，用换行分隔后求 sm3 摘要。由于直接使用原报文字节，不同请求体会产生不同指纹，相同键+不同体的请求能被检测出来。

这里不引入 tokio、rand 或全局缓存。指纹是纯函数，可由 API 层用于幂等键计算，也可由 CLI 或验证器按同样算法复现。

**本节来源**
- [idempotency.rs:1-18](file://crates/qms-kernel/src/idempotency.rs#L1-L18)
- [lib.rs:41-45](file://crates/qms-kernel/src/lib.rs#L41-L45)

### 认证与鉴权归属

qms-api 的认证模块负责解析人类登录会话、agent token 与 source token。它会读取配置中的固定 token、加载固定 actor、校验 actor 是否活跃、类型是否符合预期，并最终生成服务端 `AuthContext`。`AuthContext` 再向下传给业务路由和内核。

这一点非常重要：内核看到的 `Actor`、`Gate`、`IdentityKind` 是由 API 层确认后的值。内核不负责密钥比对、代理环境判断或演示令牌放行。

```mermaid
sequenceDiagram
    participant Client as "客户端或服务系统"
    participant Router as "qms-api 路由"
    participant Auth as "认证层"
    participant DB as "PostgreSQL"
    participant Kernel as "qms-kernel"

    Client->>Router: "带 token 的请求"
    Router->>Auth: "解析请求身份"
    Auth->>DB: "加载固定 actor 与租户上下文"
    DB-->>Auth: "actor 记录"
    Auth-->>Router: "AuthContext"
    Router->>Kernel: "传入确定的 Actor 与业务参数"
    Kernel-->>Router: "状态转换结果或错误"
```

**图表来源**
- [auth.rs:1-30](file://crates/qms-api/src/auth.rs#L1-L30)
- [auth.rs:110-200](file://crates/qms-api/src/auth.rs#L110-L200)
- [lib.rs:20-45](file://crates/qms-api/src/lib.rs#L20-L45)

**本节来源**
- [auth.rs:1-200](file://crates/qms-api/src/auth.rs#L1-L200)

### 最小调用示例：从现有状态调用 kernel 得到新状态

内核的典型调用方式是三步。

1. 由 API 层解析身份，获得 `Actor`、`tenant_id`、`site_scope` 等确定值。
2. 从数据库加载当前领域对象的状态。
3. 将该状态、参数和 `now` 时间交给某个 kernel 函数，获得新状态或错误。

对于命令场景，这三步可概括为：

- 调用命令验证函数，传入命令、历史命令 ID 与当前时间。
- 若失败，则终止并返回错误代码。
- 若成功，则由 qms-api 决定是否持久化，并在投递时再次调用投递或截止时间检查。

对于幂等指纹场景：

- 上游准备方法名、路径与原请求体字节。
- 调用 `fingerprint` 得到摘要字符串。
- API 层将该摘要作为幂等键，配合数据库事务完成去重。

这些步骤都不需要内核本身创建连接、创建线程或使用随机数。因此它们同样适用于 qms-admin CLI 和独立验证器。

**本节来源**
- [command.rs:150-200](file://crates/qms-kernel/src/command.rs#L150-L200)
- [idempotency.rs:8-18](file://crates/qms-kernel/src/idempotency.rs#L8-L18)

## 依赖关系分析

qms-kernel 的依赖是有意保持扁平的。领域模块之间可能存在调用关系，但它们共同依赖的只有序列化、时间、UUID 与 SM3 摘要。没有 web 框架、没有数据库驱动、没有调度器。

```mermaid
graph TB
    Command["command.rs"]
    Schema["schema.rs"]
    Traits["traits.rs"]
    Canonical["canonical.rs"]
    Sm3["sm3 依赖"]

    Command --> Canonical
    Traits --> Schema
    Schema --> Sm3
    Traits --> Canonical
```

**图表来源**
- [command.rs:1-20](file://crates/qms-kernel/src/command.rs#L1-L20)
- [schema.rs:1-20](file://crates/qms-kernel/src/schema.rs#L1-L20)
- [traits.rs:1-20](file://crates/qms-kernel/src/traits.rs#L1-L20)
- [Cargo.toml:13-22](file://crates/qms-kernel/Cargo.toml#L13-L22)

qms-api 依赖 qms-kernel，而 qms-kernel 不反向依赖 qms-api。这是单向的约束，防止内核出现隐式 I/O。

**本节来源**
- [Cargo.toml:13-22](file://crates/qms-kernel/Cargo.toml#L13-L22)
- [Cargo.toml:1-22](file://crates/qms-kernel/Cargo.toml#L1-L22)

## 性能与设计权衡

内核不做 I/O，因此没有网络往返、锁竞争或超时等待。这对性能有三方面好处。

1. 命令验证、Schema 校验、Trait 负载校验、幂等指纹都可以并行或串行快速执行。
2. 单元测试不需要准备测试数据库、内存池或随机种子，运行更稳定。
3. CLI 与独立验证器可以通过批处理方式反复调用同一组函数，避免跨进程开销。

代价也很清晰：内核不知道对象最终如何保存，也不知道调用者是谁。这必须由 qms-api 补足。因此，qms-kernel 不适合承担审计落地、SQL 一致性、幂等锁、重试、背压、超时与告警等运行时职责。把这些放在 API 层，可以让内核始终保持可预测行为。

另一个值得注意的性能点是 schema 子集设计。禁用 `pattern`、`not`、`if/then/else` 降低了匹配复杂度，也减少了攻击面：无法通过任意正则表达式制造难以分析的验证路径。虽然这可能影响某些复杂模式的表达能力，但在合规质量系统中，明确且可读的模式通常比复杂模式更重要。

## 故障排查指南

排查内核相关问题时，应优先检查以下方向。

| 症状 | 优先检查项 |
|---|---|
| 命令立即失败 | 命令 ID 是否为空、是否存在重复、目标或版本是否缺失 |
| 授权失败 | `AuthorizationBasis.kind` 是否在已知授权类型集合中 |
| 命令投递失败 | 截止时间是否早于当前时间 |
| Trait 载荷被拒绝 | Trait 名称是否已注册，负载是否符合已编译 schema |
| Schema 编译失败 | 模式是否使用了未被支持的关键字 |
| 幂等键不稳定 | 方法、路径、请求体字节是否与生产者保持一致 |
| 验收门仍未通过 | 证据是否缺少期望或实际值，差异是否有解释与负责人 |

常见错误的定位思路如下。

```mermaid
flowchart TD
    Error(["收到业务规则错误"])
    Which{"错误是否来自动态请求"}
    CommandPath["检查命令字段、版本与截止时间"]
    SchemaPath["检查 schema 关键字与负载结构"]
    TraitPath["检查 Trait 名称与负载字段"]
    FingerprintPath["检查方法、路径与请求体字节"]
    ApiPath["检查认证上下文、租户与 actor"]
    TestState["用固定状态重放 kernel 函数"]

    Error --> Which
    Which -->|否| CommandPath --> TestState
    Which -->|是| CommandPath --> TestState
    CommandPath --> SchemaPath
    SchemaPath --> TraitPath
    TraitPath --> FingerprintPath
    FingerprintPath --> ApiPath
```

**图表来源**
- [command.rs:70-180](file://crates/qms-kernel/src/command.rs#L70-L180)
- [schema.rs:1-80](file://crates/qms-kernel/src/schema.rs#L1-L80)
- [traits.rs:100-165](file://crates/qms-kernel/src/traits.rs#L100-L165)
- [idempotency.rs:8-18](file://crates/qms-kernel/src/idempotency.rs#L8-L18)

内核的错误类型大多提供稳定的 `code` 与可读 `message`。API 层应透传这些标识，以便运维和合规审计能够按编码归因。验收测试中的门禁结果、阻断原因与责任人信息也应原样上报。

**本节来源**
- [acceptance.rs:1-200](file://crates/qms-kernel/tests/acceptance.rs#L1-L200)

## 结论

qms-kernel 的设计理念可以概括为一句话：**业务规则是纯函数，I/O 责任归 API。**

纯函数范式的收益不只是可测试。它明确了职责边界，避免了命令执行中出现未预期时间、随机性和隐式连接，让 CLI、API、Auto-OQ 证据检查和独立验证器共享同一套确定性规则。no I/O 约束进一步保护了这一边界：依赖清单就是 API 契约的一部分，任何新增 I/O 都必须先在 qms-api 中论证。

持久化交由 SQLx，鉴权交由 agent/token 解析与 server-side actor，中间件交由 Axum 路由栈；内核只做契约、门禁、状态机和审计相关的数据合理性判断。只要坚持这条界线，qms-kernel 就能长期作为可信的业务规则核心被重复使用和严格审计。

## 附录：常见误区

- 在 kernel 中直接读写数据库。内核不应持有 `PgPool` 或其他持久化句柄。
- 在 kernel 中引入 tokio runtime。确定性函数可以同步调用，避免隐藏生命周期和取消语义。
- 在 kernel 中使用 `rand` 生成业务 ID 或随机值。唯一性可交给调用方或 UUID，但不应把随机性与业务判定耦合。
- 让 kernel 自己判断“谁发起了请求”。身份应由 API 层解析后再作为参数传入。
- 把幂等判断放在 kernel 缓存中。哈希计算可以是纯函数，但幂等锁应位于事务层。
- 通过扩展 schema 关键字增加难以验证的逻辑。白名单设计是为了可审计，而非功能堆砌。
- 让 acceptance gate 失败时自动变绿。验收门禁需要证据、解释、负责人与后续验证轮次。

**本节来源**
- [lib.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)
- [Cargo.toml:13-22](file://crates/qms-kernel/Cargo.toml#L13-L22)
- [schema.rs:1-35](file://crates/qms-kernel/src/schema.rs#L1-L35)
- [command.rs:60-200](file://crates/qms-kernel/src/command.rs#L60-L200)
- [traits.rs:1-165](file://crates/qms-kernel/src/traits.rs#L1-L165)
- [acceptance.rs:1-200](file://crates/qms-kernel/tests/acceptance.rs#L1-L200)