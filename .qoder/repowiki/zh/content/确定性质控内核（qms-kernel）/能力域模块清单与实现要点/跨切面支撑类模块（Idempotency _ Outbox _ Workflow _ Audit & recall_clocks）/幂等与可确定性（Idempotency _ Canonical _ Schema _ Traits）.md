# 幂等与可确定性（Idempotency / Canonical / Schema / Traits）

<cite>
**本文档引用的文件**
- [idempotency.rs](file://crates/qms-kernel/src/idempotency.rs)
- [canonical.rs](file://crates/qms-kernel/src/canonical.rs)
- [schema.rs](file://crates/qms-kernel/src/schema.rs)
- [traits.rs](file://crates/qms-kernel/src/traits.rs)
- [objects.rs](file://crates/qms-kernel/src/objects.rs)
- [lib.rs](file://crates/qms-kernel/src/lib.rs)
- [workflow.rs](file://crates/qms-kernel/src/workflow.rs)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构与模块边界](#项目结构与模块边界)
3. [核心组件总览](#核心组件总览)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 引言

本专题文档聚焦于 `qms-kernel`  crate 中四个构成“幂等性与确定性基石”的模块：

- **idempotency**（[idempotency.rs](file://crates/qms-kernel/src/idempotency.rs)）——为 HTTP 请求计算指纹，把“HTTP 方法 + 路径 + 原始 body 字节”绑定到 Idempotency-Key，使同一个幂等键携带不同载荷可以被检测出来，从而防止幂等键被重复执行。
- **canonical**（[canonical.rs](file://crates/qms-kernel/src/canonical.rs)）——提供确定性 JSON 规范化和 SM3 摘要入口；它是跨 Rust 进程与 PostgreSQL JSONB 往返保持哈希一致的唯一保证。
- **schema**（[schema.rs](file://crates/qms-kernel/src/schema.rs)）——一个刻意最小化、fail-closed 的 JSON Schema 子集校验器，所有受支持关键字均通过编译期白名单，未支持的构造直接导致编译错误。
- **traits**（[traits.rs](file://crates/qms-kernel/src/traits.rs)）——版本化 Trait payload 的注册表与校验入口，暴露给上层领域模块使用，但不持有 I/O。

此外，**对象工作流的单真相源**位于 [objects.rs](file://crates/qms-kernel/src/objects.rs)，它定义 `ObjectContract`、`WorkflowStatus` 以及查询函数 `registry()` 与 `contract(name)`，并被 [workflow.rs](file://crates/qms-kernel/src/workflow.rs) 消费。

这四个模块共同构成了内核层无 I/O 约束下的确定性契约：任何涉及审计链、对象 payload 或控制命令的路径都必须经过同一份 canonicalization，才能在整个服务间保持一致的不可变校验结果。

## 项目结构与模块边界

`qms-kernel` crate 是一个“不含任何 I/O”的核心 crate，其 `lib.rs` 声明了全部公共子模块并仅重新导出 `canonical` 中的四个符号。这体现了明确的层级约定：**内核层不引用 API 层，更不持有数据库、网络、文件系统依赖**。

```mermaid
graph TB
    subgraph "API 层 (qms-api)"
        ROUTES["HTTP Routes"]
        AUTH["Auth / Middleware"]
    end

    subgraph "内核层 (qms-kernel) — 无 I/O"
        CORE["业务规则模块<br/>objects / workflow / fsm / gate / signature / audit / source"]
        FOUNDATION["确定性基石模块"]
        FOUNDATION --> CANON["canonical: canonicalize / digest_value / sm3_hex"]
        FOUNDATION --> IDEM["idempotency: fingerprint"]
        FOUNDATION --> SCHEMA["schema: Schema / compile / validate"]
        FOUNDATION --> TRAITS["traits: trait_definition / validate_trait_payload"]
    end

    subgraph "持久化层"
        SQL["PostgreSQL JSONB"]
        MIGRATION["迁移脚本集合"]
    end

    ROUTES --> CORE
    CORE --> FOUNDATION
    CORE --> SQL
    MIGRATION --> SQL
```

**图示来源**
- [lib.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)
- [canonical.rs:1-10](file://crates/qms-kernel/src/canonical.rs#L1-L10)

### 模块职责对照表

| 模块 | 公共符号 | 主要职责 | 是否含 I/O |
| --- | --- | --- | --- |
| `idempotency` | `fingerprint(method, path, body) -> String` | 用 `\n` 拼接方法/路径/body 后调用 SM3 得到幂等指纹 | 否 |
| `canonical` | `canonicalize`, `digest_value`, `sm3_hex`, `to_hex`, `CanonicalError` | 确定性 JSON 规范化 + SM3 摘要 | 否 |
| `schema` | `Schema`, `SchemaError`, `ValidationIssue`, `compile`, `validate` | fail-closed JSON Schema 子集校验 | 否 |
| `traits` | `TRAIT_NAMES`, `TraitDefinition`, `trait_definition`, `validate_trait_payload`, `TraitError` | Trait payload 的版本化注册与校验 | 否 |
| `objects` | `ObjectContract`, `WorkflowStatus`, `registry()`, `contract(name)` | 14 个逻辑对象的单真相源 | 否 |

**本节来源**
- [lib.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)

## 核心组件总览

### idempotency：请求指纹管道

`fingerprint` 是幂等性的入口。它的语义是：将 HTTP 方法、路径与原始 body 字节序列按固定顺序 `\n` 连接，再对拼接后的字节数组调用 `sm3_hex`。返回值是一个小写十六进制字符串（SM3 输出）。由于 SM3 是确定性的且 body 以“精确字节”参与计算，任何载荷微调都会产生完全不同的指纹，从而让重复使用同一 Idempotency-Key 但携带不同 payload 的请求被拒绝。

关键特性：
- 缓冲容量预先按 `method.len() + path.len() + body.len() + 2` 分配，避免中间扩容。
- 两个 `\n` 作为分隔符，保证 method/path/body 三者的边界清晰。
- 返回类型为 `String`，由调用方决定缓存语义（例如存入出队或幂等记录表）。

### canonical：JSON 规范化与哈希入口

`canonicalize(value)` 递归地对 `serde_json::Value` 做确定性渲染：
- 对象键按字典序（byte-wise）排序。
- 浮点数主动拒绝，因为 JSONB 不保留浮点的精确文本表示，静默往返差异会破坏一切依赖它的摘要。
- 整数统一按十进制渲染，空值统一为字面量 `null`，布尔值统一为 `true`/`false`。
- 数组与对象内部不使用任何无意义空白。

`digest_value(value)` 是便捷入口：先规范化再 SM3，直接返回小写十六进制摘要。`sm3_hex(bytes)` 是对底层 SM3 摘要的直接封装。

错误类型 `CanonicalError` 只有两个分支：
- `FloatNotSupported { path }` —— 遇到浮点数。
- `UnsupportedNumber { path }` —— 无法确定性渲染的数字（非 i64/u64 的非 float 分支）。

### schema：fail-closed 的 JSON Schema 校验器

`Schema` 结构体包装原始 schema 文档。`compile(value)` 在编译阶段就扫描所有关键字，一旦发现不受支持的构造就立即返回 `SchemaError`，而不是在运行时静默忽略。受支持的关键字包括 `type`、`required`、`properties`、`additionalProperties`、`items`、`minItems`、`maxItems`、`enum`、`const`、`minimum`、`maximum`、`exclusiveMinimum`、`exclusiveMaximum`、`minLength`、`maxLength`、`format`（uuid/date-time/date）、`$defs` 与本地 `$ref`、`oneOf`、`anyOf`、`allOf`。

`validate(value)` 返回 `Vec<ValidationIssue>`，每个 issue 包含定位路径和人类可读消息。

### traits：版本化的 Trait payload 注册表

`TRAIT_NAMES` 列出当前构建支持的所有 Trait 名称。每个 Trait 由 `TraitDefinition` 描述：
- `name` / `version` / `semantics` / `audit` / `index_budget` / `scope`
- `schema`：一个返回 schema 值的闭包

`trait_definition(name)` 按名查找；`validate_trait_payload(name, payload)` 先查定义、再编译 schema、最后校验 payload，失败时抛出 `TraitError`。

### objects：对象工作流单真相源

`ObjectContract` 声明单个逻辑对象的契约：
- `name` / `version` / `description` / `source_systems`
- `states` / `initial_state` / `transitions`
- `required_fields` / `traits` / `workflow_status`
- `schema`：生成该对象的属性 schema 的闭包

`WorkflowStatus` 表明某对象在当前后端 slice 中是 `Implemented` 还是仅 `RegisteredOnly`。`registry()` 返回完整的 14 项寄存器，`contract(name)` 按名返回 `Option<&'static ObjectContract>`。

**本节来源**
- [idempotency.rs:1-18](file://crates/qms-kernel/src/idempotency.rs#L1-L18)
- [canonical.rs:1-142](file://crates/qms-kernel/src/canonical.rs#L1-L142)
- [schema.rs:1-524](file://crates/qms-kernel/src/schema.rs#L1-L524)
- [traits.rs:1-165](file://crates/qms-kernel/src/traits.rs#L1-L165)
- [objects.rs:1-423](file://crates/qms-kernel/src/objects.rs#L1-L423)

## 架构总览

下图展示从 API 路由到内核确定性函数的完整调用链路，以及各模块之间的依赖方向。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Routes as "API Routes"
    participant Core as "Kernel 业务函数"
    participant Canon as "canonical"
    participant Idem as "idempotency"

    Client->>Routes: "PUT /api/quality-events/{id}" + Body
    Routes->>Core: "进入业务处理(鉴权/校验)"
    Core->>Canon: "canonicalize(payload)"
    Canon-->>Core: "确定性 JSON 字符串"
    Core->>Canon: "digest_value(payload)"
    Canon-->>Core: "SM3 摘要"
    Core->>Idem: "fingerprint(method, path, raw_body)"
    Idem->>Canon: "sm3_hex(\"\n\" 拼接的 bytes)"
    Canon-->>Idem: "幂等指纹字符串"
    Idem-->>Core: "幂等指纹"
    Core-->>Routes: "返回结果或幂等冲突"
    Routes-->>Client: "成功 / 409 重复"
```

**图示来源**
- [idempotency.rs:9-18](file://crates/qms-kernel/src/idempotency.rs#L9-L18)
- [canonical.rs:70-76](file://crates/qms-kernel/src/canonical.rs#L70-L76)
- [canonical.rs:79-81](file://crates/qms-kernel/src/canonical.rs#L79-L81)

### 依赖方向图

```mermaid
graph LR
    subgraph "API 层"
        APIMOD["qms-api routes"]
    end

    subgraph "内核核心"
        WF["workflow.rs"]
        FSM["fsm.rs"]
        SIG["signature.rs"]
        AUDIT["audit.rs"]
        OBJ["objects.rs"]
        GATE["gate.rs"]
    end

    subgraph "确定性基石"
        CANON["canonical.rs"]
        IDEM["idempotency.rs"]
        SCH["schema.rs"]
        TRT["traits.rs"]
    end

    APIMOD --> WF
    WF --> OBJ
    WF --> GATE
    WF --> SIG
    FSM --> WF
    AUDIT --> WF
    TRT --> SCH
    IDEM --> CANON
    WF --> SCH
    WF --> TRT
    WF --> CANON
    WF --> IDEM
    CANON -.x.->|"禁止反向引用"| WF
```

**图示来源**
- [lib.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)
- [idempotency.rs:1-18](file://crates/qms-kernel/src/idempotency.rs#L1-L18)
- [workflow.rs:1-160](file://crates/qms-kernel/src/workflow.rs#L1-L160)
- [traits.rs:1-165](file://crates/qms-kernel/src/traits.rs#L1-L165)

## 详细组件分析

### idempotency 组件

`fingerprint(method, path, body)` 的输入是三个引用：HTTP 方法字符串、请求路径字符串、原始 body 字节切片；输出是长度为 64 的小写十六进制字符串。

实现要点：
- 预分配 buffer 大小，减少一次分配开销。
- 依次写入 method 字节、`\n`、path 字节、`\n`、body 字节，然后整体送入 `sm3_hex`。
- 由于 `sm3_hex` 基于 `sm3` crate 的 `Digest` trait，输出是标准 SM3。

#### 幂等指纹算法流程

```mermaid
flowchart TD
    Start(["fingerprint(method, path, body)"]) --> Alloc["分配 buffer<br/>容量 = method + path + body + 2"]
    Alloc --> WriteMethod["写入 method 字节"]
    WriteMethod --> NL1["写入 '\\n' 分隔符"]
    NL1 --> WritePath["写入 path 字节"]
    WritePath --> NL2["写入 '\\n' 分隔符"]
    NL2 --> WriteBody["写入 body 原始字节"]
    WriteBody --> Hash["调用 sm3_hex(buffer)"]
    Hash --> Return(["返回 64 位小写十六进制字符串"])
```

**图示来源**
- [idempotency.rs:9-18](file://crates/qms-kernel/src/idempotency.rs#L9-L18)
- [canonical.rs:58-63](file://crates/qms-kernel/src/canonical.rs#L58-L63)

**本节来源**
- [idempotency.rs:1-18](file://crates/qms-kernel/src/idempotency.rs#L1-L18)
- [canonical.rs:58-63](file://crates/qms-kernel/src/canonical.rs#L58-L63)

### canonical 组件

#### 公开 API 签名与语义

| 函数 | 签名 | 输入 | 输出 | 错误 |
| --- | --- | --- | --- | --- |
| `canonicalize` | `fn canonicalize(value: &Value) -> Result<String, CanonicalError>` | `serde_json::Value` 引用 | 确定性 JSON 字符串 | `CanonicalError` |
| `digest_value` | `fn digest_value(value: &Value) -> Result<String, CanonicalError>` | `serde_json::Value` 引用 | SM3 小写十六进制摘要 | `CanonicalError` |
| `sm3_hex` | `fn sm3_hex(bytes: &[u8]) -> String` | 任意字节切片 | 64 字符小写十六进制 | 无 |
| `to_hex` | `fn to_hex(bytes: &[u8]) -> String` | 任意字节切片 | 小写十六进制字符串 | 无 |

#### 规范化算法流程图

```mermaid
flowchart TD
    Start(["canonicalize(value)"]) --> Root["$ → write_canonical(...)"]
    Root --> Match{"value 类型?"}
    Match -->|Null| OutNull["输出 'null'"]
    Match -->|Bool(true)| OutTrue["输出 'true'"]
    Match -->|Bool(false)| OutFalse["输出 'false'"]
    Match -->|Number| NumCheck{"数字类型判断"}
    NumCheck -->|i64/u64| OutInt["输出 to_string()"]
    NumCheck -->|f64| ErrFloat["返回 FloatNotSupported"]
    NumCheck -->|其他| ErrNum["返回 UnsupportedNumber"]
    Match -->|String| OutStr["输出 JSON stringified"]
    Match -->|Array| ArrLoop["遍历元素<br/>输出 '[' , 逐项, 分隔逗号, 输出 ']'"]
    Match -->|Object| ObjSort{"取出所有 key 并 sort()<br/>逐项输出 key:value"}
    OutNull --> End(["OK 字符串"])
    OutTrue --> End
    OutFalse --> End
    OutInt --> End
    OutStr --> End
    ArrLoop --> End
    ObjSort --> End
    ErrFloat --> EndErr(["Err CanonicalError"])
    ErrNum --> EndErr
```

**图示来源**
- [canonical.rs:33-76](file://crates/qms-kernel/src/canonical.rs#L33-L76)
- [canonical.rs:79-118](file://crates/qms-kernel/src/canonical.rs#L79-L118)

#### 为何必须共享同一份 canonicalization

审计链、对象 payload 与控制命令这三类数据在系统内存在多条复制路径：Rust 进程内内存表示、PostgreSQL JSONB 序列化、跨服务事件总线。如果每条路径各自实现一套“去空格 + 排字段”的规则，只要有任何一处与另一处不一致，摘要就会随时间漂移，导致历史审计不可验证。因此唯一的解法是**所有路径共用 `canonical.rs`**：
- `canonicalize` 负责确定性渲染（排序、整型、空值统一、拒绝浮点）。
- `digest_value` 负责“渲染即摘要”的一站式入口。
- `sm3_hex` 提供底层摘要能力。

测试用例进一步固化行为：SM3 匹配已发布的测试向量、对象键按 `b`/`a` → `a`,`b` 排序、浮点值返回错误。

**本节来源**
- [canonical.rs:1-142](file://crates/qms-kernel/src/canonical.rs#L1-L142)

### schema 组件

#### 核心数据结构

| 类型/函数 | 角色 |
| --- | --- |
| `SchemaError` | schema 编译失败时携带 `path` 与 `message` |
| `ValidationIssue` | 单次校验失败时携带 `path` 与 `message` |
| `Schema` | 保存已编译的根 schema 文档 |
| `Schema::compile(value)` | 扫描全部关键字，拒绝不支持构造，失败则闭合（fail-closed） |
| `Schema::root()` | 取回原始 schema 文档 |
| `Schema::validate(value)` | 返回 `Ok(())` 或 `Err(Vec<ValidationIssue>)` |

#### 关键字白名单机制

模块内部维护 `SUPPORTED_KEYWORDS` 与 `ANNOTATION_KEYWORDS` 两张列表；`is_supported_keyword` 判断关键字是否在允许范围内。未被显式加入的 `pattern`、`not`、`if/then/else`、`multipleOf` 会在 `compile` 阶段报错。这种“显式白名单”设计保证：**无法被完全验证的 schema 绝不能被静默接受**。

#### 校验覆盖范围

`validate_node` 递归处理 `allOf`/`anyOf`/`oneOf` 组合、`$ref` 局部引用、`type` 与枚举类型匹配、`enum`/`const`、字符串长度、数值区间、`minItems`/`maxItems`、数组元素、对象 `required`/`properties`/`additionalProperties`（`false` 表示不允许未知字段），以及 `format`（uuid/date-time/date）等。

**本节来源**
- [schema.rs:1-524](file://crates/qms-kernel/src/schema.rs#L1-L524)

### traits 组件

#### Trait 注册表结构

| 字段 | 含义 |
| --- | --- |
| `name` | 全限定 Trait 名称 |
| `version` | 语义化版本 |
| `semantics` | 人类可读的业务语义 |
| `audit` | 审计义务说明（如何被快照留存） |
| `index_budget` | 索引预算与维度说明 |
| `scope` | 业务域（如 `food`） |
| `schema` | 返回 schema 值的闭包 |

#### 公共函数

| 函数 | 输入 | 输出 | 错误 |
| --- | --- | --- | --- |
| `trait_definition` | `&str` 名称 | `Option<&'static TraitDefinition>` | 无 |
| `validate_trait_payload` | `&str` 名称 + `&Value` payload | `Result<(), TraitError>` | `TraitError` |

`TraitError` 的两个分支：
- `Invalid { trait_name, issues }` —— payload 未通过 schema 校验，错误码 `TRAIT_PAYLOAD_INVALID`。
- `UnknownTrait { trait_name }` —— 未注册的 Trait，错误码 `TRAIT_NOT_FOUND`。

当前注册了两个 Trait：`food.temperature_excursion` 与 `food.inspection_result`，均为 `1.0.0`，作用域均为 `food`。

**本节来源**
- [traits.rs:1-165](file://crates/qms-kernel/src/traits.rs#L1-L165)

### 对象工作流单真相源（objects）

#### `ObjectContract` 字段语义

| 字段 | 类型 | 语义 |
| --- | --- | --- |
| `name` | `&'static str` | 逻辑对象名称 |
| `version` | `&'static str` | 版本号 |
| `description` | `&'static str` | 描述 |
| `source_systems` | `&'static [&'static str]` | 允许的来源系统枚举 |
| `states` | `&'static [&'static str]` | 允许的状态集合 |
| `initial_state` | `&'static str` | 初始状态 |
| `transitions` | `&'static [(&'static str, &'static str)]` | 允许的 (from, to) 转换对 |
| `required_fields` | `&'static [&'static str]` | 创建时必须存在的字段 |
| `traits` | `&'static [&'static str]` | 关联的 Trait 名称列表 |
| `workflow_status` | `WorkflowStatus` | 是否已实现工作流 |
| `schema` | `fn() -> Value` | 生成属性 schema 的闭包 |

`WorkflowStatus` 仅有 `Implemented` 与 `RegisteredOnly` 两个值，分别映射为 `"IMPLEMENTED"` 与 `"REGISTERED_ONLY"`。

#### 注册表访问函数

```mermaid
classDiagram
    class ObjectContract {
        +string name
        +string version
        +string description
        +array source_systems
        +array states
        +string initial_state
        +tuple transitions
        +array required_fields
        +array traits
        +WorkflowStatus workflow_status
        +schema_fn()
    }

    class WorkflowStatus {
        <<enumeration>>
        IMPLEMENTED
        REGISTERED_ONLY
        +as_str() string
    }

    class RegistryFunctions {
        +registry() ObjectContract[]
        +contract(name) ObjectContract
    }

    ObjectContract --> WorkflowStatus : "拥有"
    RegistryFunctions --> ObjectContract : "返回静态切片"
```

**图示来源**
- [objects.rs:11-39](file://crates/qms-kernel/src/objects.rs#L11-L39)
- [objects.rs:416-423](file://crates/qms-kernel/src/objects.rs#L416-L423)

注册表目前包含 14 个对象（`QualityEvent`、`ContainmentAction`、`ProblemSolving`、`RecallCase`、`ChangeControl`、`ControlledDocument`、`TrainingRecord`、`RiskItem`、`InspectionSpec`、`AuditCase`、`ComplianceParty`、`ProductReference`、`LotGenealogy`、`EvidenceSnapshot`），其中除少数标注为 `RegisteredOnly` 外均为 `Implemented`。

**本节来源**
- [objects.rs:1-423](file://crates/qms-kernel/src/objects.rs#L1-L423)

### 典型调用路径

从 API 路由到内核确定性函数的端到端调用链如下：

```mermaid
sequenceDiagram
    participant C as "客户端"
    participant R as "API Routes"
    participant W as "workflow 业务函数"
    participant O as "objects.contract"
    participant S as "schema.validate"
    participant T as "traits.validate_trait_payload"
    participant CA as "canonical.digest_value"
    participant FD as "idempotency.fingerprint"

    C->>R: "HTTP 请求 (method + path + body)"
    R->>W: "调用业务处理"
    W->>O: "contract(name)"
    O-->>W: "ObjectContract"
    W->>S: "compile(schema).validate(payload)"
    S-->>W: "Ok 或 ValidationIssues"
    W->>T: "validate_trait_payload(trait, payload)"
    T-->>W: "Ok 或 TraitError"
    W->>CA: "digest_value(payload)"
    CA-->>W: "SM3 摘要"
    W->>FD: "fingerprint(method, path, body)"
    FD->>CA: "sm3_hex(\"\n\" 拼接 bytes)"
    CA-->>FD: "幂等指纹"
    FD-->>W: "幂等指纹"
    W-->>R: "结果或错误"
    R-->>C: "响应"
```

**图示来源**
- [workflow.rs:134-160](file://crates/qms-kernel/src/workflow.rs#L134-L160)
- [objects.rs:416-423](file://crates/qms-kernel/src/objects.rs#L416-L423)
- [idempotency.rs:9-18](file://crates/qms-kernel/src/idempotency.rs#L9-L18)
- [canonical.rs:70-81](file://crates/qms-kernel/src/canonical.rs#L70-L81)

## 依赖关系分析

### 模块依赖矩阵

| 模块 | 依赖 |
| --- | --- |
| `idempotency` | `canonical::sm3_hex` |
| `canonical` | 无（仅 serde_json、sm3） |
| `schema` | chrono、serde_json、uuid |
| `traits` | `schema::Schema`、`schema::ValidationIssue`、serde_json |
| `objects` | serde_json |
| `workflow` | `objects`、`gate`、`signature` |

### 循环依赖约定

**核心约定：`canonical` 不得引用上层模块。** 这是整个依赖树的锚点。`canonical.rs` 只依赖外部 crate（`serde_json`、`sm3`），不引用 `qms-kernel` 内的任何业务模块。这保证了：
- API 层、业务层、基础设施层都可以安全地依赖 `canonical`，而不引发环。
- 幂等指纹始终建立在“最底层的确定性基础”之上。
- `idempotency` 对 `canonical` 的单向依赖，使得指纹的计算逻辑永不反转。

此外，`canonical` 与 `schema` 的职责分工明确：`canonical` 关注**二进制级别的确定输出**（哈希），`schema` 关注**结构级别的结构合法性**（类型/必填/枚举/格式）。两者互补但不重叠。

**本节来源**
- [lib.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)
- [canonical.rs:1-142](file://crates/qms-kernel/src/canonical.rs#L1-L142)
- [traits.rs:1-10](file://crates/qms-kernel/src/traits.rs#L1-L10)
- [idempotency.rs:1-8](file://crates/qms-kernel/src/idempotency.rs#L1-L8)

## 性能考量

- **缓冲区预分配**：`fingerprint` 一次性按 total length + 2 分配 `Vec`，避免多次增长。
- **`to_hex` 的常量表**：直接使用 16 字节的查找表完成逐 nibble 编码，比 `format!` 快得多。
- **`sm3_hex` 单次分配**：`Sm3` 的 `finalize()` 直接产出字节切片，没有多余的中间副本。
- **`canonicalize` 的字符串累积**：采用单 `String` 追加方式，避免在数组/对象嵌套上反复拷贝 JSON。
- **对象键排序**：`write_canonical` 中对对象 key 排序，代价是额外的一次排序开销；由于对象键数量通常远小于节点总数，这是可接受的权衡。
- **静态注册表**：`TRAIT_NAMES`、`DEFINITIONS`、`REGISTRY`、`OBJECT_NAMES` 全部为 `&'static` 数据，零分配查找。

总体结论：**这些模块在设计上属于纯 CPU 操作，没有系统调用、网络 IO 或锁竞争**，适合作为热路径上的轻量级辅助库。

## 故障排查指南

### 常见问题与对应错误类型

| 现象 | 可能原因 | 相关错误类型 |
| --- | --- | --- |
| 幂等指纹相同但实际业务不应视为重复 | Idempotency-Key 覆盖了不同 payload | 无专用错误，需在存储层比对指纹后返回幂等冲突 |
| 摘要不稳定、两次运行不同 | payload 含有浮点数 | `CanonicalError::FloatNotSupported { path }` |
| 非整数数字被拒绝 | 使用了无法十进制确定性渲染的数 | `CanonicalError::UnsupportedNumber { path }` |
| schema 校验失败 | 字段缺失、类型不符、超出长度/区间 | `Vec<ValidationIssue>` |
| schema 编译失败 | 使用了不支持的关键字 | `SchemaError { path, message }` |
| Trait payload 非法 | 未通过 schema 校验 | `TraitError::Invalid { trait_name, issues }` |
| Trait 未注册 | 名称不在 `TRAIT_NAMES` 中 | `TraitError::UnknownTrait { trait_name }` |
| 对象未知 | 对象名不在 `OBJECT_NAMES` | `WorkflowError::UnknownObject { name }` |
| 对象未实现工作流 | `workflow_status` 非 `Implemented` | `WorkflowError::ObjectWorkflowNotImplemented { name }` |
| 非法状态跳转 | `(from, to)` 不在 `transitions` | `WorkflowError::IllegalTransition { object, from, to }` |
| 缺少必填字段 | `required_fields` 未命中 | `WorkflowError::RequiredFieldsMissing { object, fields }` |
| 守卫条件不满足 | 业务 guard 未成立 | `WorkflowError::GuardFailed { code, message }` |
| 权限校验失败 | Gate 拒绝 | `WorkflowError::Gate(Denial)` |

### 调试建议

1. **先断言 canonical 稳定性**：对同一 payload 多次调用 `digest_value` 应得到一致结果；若不一致，检查输入中是否存在浮点。
2. **先验 schema 再算摘要**：`canonicalize` 与 `schema.validate` 应分步调用，便于区分“结构问题”与“格式问题”。
3. **打印 `path` 字段**：`CanonicalError`、`SchemaError`、`ValidationIssue` 都带 `path`，可直接定位出错位置。
4. **核对 `workflow_status`**：调用 `lookup` 前确认对象处于 `Implemented`，否则会得到 `OBJECT_WORKFLOW_NOT_IMPLEMENTED`。

**本节来源**
- [canonical.rs:10-31](file://crates/qms-kernel/src/canonical.rs#L10-L31)
- [schema.rs:23-40](file://crates/qms-kernel/src/schema.rs#L23-L40)
- [traits.rs:33-60](file://crates/qms-kernel/src/traits.rs#L33-L60)
- [workflow.rs:82-133](file://crates/qms-kernel/src/workflow.rs#L82-L133)

## 结论

这四个模块共同构成了 `qms-kernel` 的确定性基石：

- **`canonical`** 提供跨语言、跨进程、跨存储介质一致的 JSON 确定性表示与 SM3 摘要，是整个体系的信任根。
- **`idempotency`** 把 HTTP 语义与方法/路径/原始字节绑定起来，确保幂等键不会被“换皮复用”。
- **`schema`** 用 fail-closed 的白名单机制，保证 schema 必须被完全理解才能生效。
- **`traits`** 把版本化、可审计、带索引预算的负载描述收敛到单一注册表，并委托给 `schema` 校验。
- **`objects`** 提供对象工作的单真相源，把状态机、转换、必填字段与关联 Trait 集中声明。

依赖方向清晰严格：`canonical` 位于底部且不引用上层，形成一条自下而上的树状结构，天然避免了循环依赖。所有涉及审计链、对象 payload 与控制命令的处理路径都应贯穿这一套 canonicalization 管线，从而获得跨服务的不可变校验一致性。