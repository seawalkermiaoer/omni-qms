# 确定性质控内核（qms-kernel）

<cite>
**本文引用的文件**   
- [Cargo.toml](file://crates/qms-kernel/Cargo.toml)
- [lib.rs](file://crates/qms-kernel/src/lib.rs)
- [canonical.rs](file://crates/qms-kernel/src/canonical.rs)
- [audit.rs](file://crates/qms-kernel/src/audit.rs)
- [fsm.rs](file://crates/qms-kernel/src/fsm.rs)
- [gate.rs](file://crates/qms-kernel/src/gate.rs)
- [schema.rs](file://crates/qms-kernel/src/schema.rs)
- [signature.rs](file://crates/qms-kernel/src/signature.rs)
- [command.rs](file://crates/qms-kernel/src/command.rs)
- [citation.rs](file://crates/qms-kernel/src/citation.rs)
- [change_identification.rs](file://crates/qms-kernel/src/change_identification.rs)
- [traits.rs](file://crates/qms-kernel/src/traits.rs)
- [rules.rs](file://crates/qms-kernel/src/rules.rs)
- [fsm_and_gates.rs](file://crates/qms-kernel/tests/fsm_and_gates.rs)
- [Cargo.toml](file://crates/qms-api/Cargo.toml)
- [lib.rs](file://crates/qms-api/src/lib.rs)
- [mod.rs](file://crates/qms-api/src/routes/mod.rs)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心设计：无 I/O 与纯函数范式](#核心设计无-io-与纯函数范式)
4. [领域模块清单](#领域模块清单)
5. [基础设施模块](#基础设施模块)
6. [校验与哈希](#校验与哈希)
7. [内核测试策略](#内核测试策略)
8. [与 qms-api 路由的调用关系](#与-qms-api-路由的调用关系)
9. [依赖分析](#依赖分析)
10. [性能与确定性特征](#性能与确定性特征)
11. [故障排查](#故障排查)
12. [结论](#结论)

## 简介

qms-kernel 是 OMNI-QMS 的质量控制确定性内核。它被明确定义为“无 Web、无数据库”能力：不引入 HTTP、网络、文件系统或数据库驱动，只依赖序列化、UUID、时间以及 SM3 算法。这种设计使所有质量判断、状态转移、签名语义、授权门控和审计链计算都可作为纯函数进行穷举单元测试。

HTTP 服务层 qms-api 通过 `qms-kernel` 路径依赖使用这些纯函数，把认证上下文、事务、行级安全、Outbox 和数据库存储作为边界层保留在 API crate 内。内核只做“这个请求是否允许”“这次状态迁移是否合法”“这条审计记录是否与前一条一致”，并把结果以确定的错误类型返回。

内核库名称为 `qms_kernel`，并通过 `lib.rs` 将所有模块标记为公开；同时导出 `canonicalize`、`digest_value`、`sm3_hex` 及 `CanonicalError`，供 API 层构造确定性的对象摘要和审计数据。

**章节来源**

- [lib.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)
- [Cargo.toml:1-22](file://crates/qms-kernel/Cargo.toml#L1-L22)

## 项目结构

qms-kernel 采用 Rust workspace crate 形式组织，crate 根由 `Cargo.toml` 指定，源码位于 `src`，集成测试位于 `tests`。库目标名 `qms_kernel` 暴露给同仓库的 `qms-api` 与所有其他消费者。

```mermaid
graph TB
    QmsApi["API 进程<br/>qms-api"] --> Router["Axum 路由"]
    QmsKernel["确定性质控内核<br/>qms-kernel"] --> Gate["授权门"]
    QmsKernel --> Fsm["事件状态机"]
    QmsKernel --> Audit["SM3 审计链"]
    QmsKernel --> Schema["JSON Schema 子集验证器"]
    QmsKernel --> Canonical["规范化与 SM3 摘要"]
    QmsKernel --> Workflows["工作流注册表"]
    QmsKernel --> Domain["领域策略模块"]
    Router --> Gate
    Router --> Fsm
    Router --> Audit
    Router --> Workflows
    Gate --> Canonical
    Fsm --> Gate
```

**图示来源**

- [Cargo.toml:1-44](file://crates/qms-api/Cargo.toml#L1-L44)
- [lib.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)
- [gate.rs:1-20](file://crates/qms-kernel/src/gate.rs#L1-L20)
- [fsm.rs:1-20](file://crates/qms-kernel/src/fsm.rs#L1-L20)

当前仓库同时包含 `apps/web`、`crates/qms-api`、`crates/qms-kernel` 三个主要代码区：前端负责演示和人工交互界面，qms-api 负责 HTTP 接口与安全边界，qms-kernel 提供不可再分的质控决策逻辑。migrations 目录描述 SQL 层数据契约，scripts 目录提供示例数据和测试脚本。

**章节来源**

- [Cargo.toml:1-22](file://crates/qms-kernel/Cargo.toml#L1-L22)
- [lib.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)

## 核心设计：无 I/O 与纯函数范式

内核文档注释把它的目的表述得很清楚：任何关于动作是否授权、状态能否变化、证据是否新鲜、召回数量是否平衡、审计链是否完整的问题，都应实现为纯函数，以便单位测试可以穷举，并可被 API 和自动 OQ 证据运行复用。

### 为何可被穷举测试

纯函数的输入完全显式。例如状态机需要当前状态、目标状态、Actor 和 `TransitionContext`，而不是从线程本地变量或全局状态读取。门模型需要 Actor、Action 及可选的预授权上下文。变更识别需要源版本号、负载哈希与声明的变更策略。这些函数的输出都是确定性的枚举或布尔结果。

这意味着：

1. 不需要真实数据库即可获得高覆盖率测试。
2. 同一个用例可以在 API 端到端测试、内核单元層和前端的确定性侧重复执行。
3. “LLM 不得停止设备”“LLM 不得声称隔离成功”这类策略不是运行时技巧，而是静态可断言的规则。

### no_std 倾向与 no I/O 取舍

内核 Cargo.toml 未启用标准库以外的特性扩展，也没有任何 web 或数据库依赖。其生产依赖包括序列化、JSON、UUID、时间、以及 `sm3`。dev-dependencies 仅用于 JSON 测试。

这样做的取舍如下。

| 取舍 | 收益 | 成本 |
|---|---|---|
| 不包含 Web 框架 | API crate 可在不携带内核网络栈的情况下复用内核 | 无法在内核直接编写 HTTP 测试 |
| 不包含数据库 | 内核可在任何运行时中复测 | 查询必须交给 API crate |
| 禁止浮点数进入规范格式 | 避免 PostgreSQL JSONB 往返造成的无声差异破坏摘要 | 上游数字类型需要以整数或字符串表达 |
| 只暴露确定性错误类型 | API 可映射到稳定错误码 | 内核不持有具体业务错误视图 |
| 用 SM3 做租户级连续审计 | 同一份规范 JSON 产生相同哈希，便于比对 | 不能替代外部锚点的抗篡改保证 |

### 失败即闭的设计

内核多处体现 fail-closed：

- `schema.rs` 中的 JSON Schema 验证器对未支持的关键词直接报错，而不是跳过。
- `citation.rs` 要求至少存在一个可解析且适用范围内的引用；缺少引用不会静默放行。
- `command.rs` 拒绝过期截止时间、未知授权类型和目标版本不匹配的命令。
- `signatrue.rs` 不允许非人类签发者构造电子签名。
- `gate.rs` 对 Agent、System、Human 和 G0–G3 门分别判断，默认拒绝。

这种风格让 API 层只需翻译错误，而不是猜测规则。

**章节来源**

- [lib.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)
- [Cargo.toml:1-22](file://crates/qms-kernel/Cargo.toml#L1-L22)
- [schema.rs:1-120](file://crates/qms-kernel/src/schema.rs#L1-L120)
- [citation.rs:1-60](file://crates/qms-kernel/src/citation.rs#L1-L60)
- [command.rs:1-120](file://crates/qms-kernel/src/command.rs#L1-L120)
- [signature.rs:1-68](file://crates/qms-kernel/src/signature.rs#L1-L68)
- [gate.rs:1-20](file://crates/qms-kernel/src/gate.rs#L1-L20)

## 领域模块清单

qms-kernel 将质控领域拆成可独立验证的小模块。每个模块负责一类业务决策，并以结构化错误或枚举表达拒绝原因。

| 模块 | 职责 | 关键输出或限制 |
|---|---|---|
| acceptance | 验收轮次、验收门与平台可观测的验收面 | 验收轮、验收门、拒收判定 |
| capa | CAPA 计划生命周期与有效性评审数据 | CAPA 状态、有效性结果 |
| containment | 隔离命令、确认与回退 | 隔离状态、超时与回执 |
| recall | 召回范围、数量、法定报告 | 召回统计、超期与不足 |
| recalls_clocks | 召回时钟 | 法定倒计时与到期 |
| retention | 保留规则、保存期、释放与处置审批 | 评估结果、处置审批 |
| source | 源头事实录入、更正与删除 | 变更身份、审计条目 |
| sync | 同步任务、一致性解释 | 同步批次、不一致说明 |
| contract | 源头数据合同 | 合同、准备度 |
| contract_manufacturing | 委托制造相关约束 | 制造方绑定 |
| responsibility | 源头责任划分 | 系统到系统的责任映射 |
| interception | 源头拦截 | 按源头配置阻断 |
| objects | 通用对象合同与注册表 | 对象类型、初始状态、转换规则 |
| genealogy | 批次谱系 | 父批、产物、数量、版本 |
| delivery | Outbox 投递包 | 消息集合、投递元数据 |
| qualification | 资质发现与阻塞 | 阻塞规则、自我解决限制 |
| audit | SM3 审计链 | 记录、起始摘要、校验结果 |
| ai_evidence | AI 生成证据入口 | 生成参数、上限 |
| attachment | 附件捕获与访问 | 附件元信息 |
| evidence | 证据引用、引用快照与新陈性 | 引用、新鲜度 |
| idempotency | 幂等范围 | 去重键 |
| outbox | Outbox 记录 | 发送队列项 |
| outbox_worker | Outbox Worker 协议 | 投递与重试 |
| workflow | 通用工作流契约 | 创建、转态、所有权、签名含义 |

其中 `workflow` 和 `objects` 为跨对象抽象：对象注册表声明某个对象类型的初始状态、所需字段、状态、转换和签名要求，而不耦合某个具体业务流程。`acceptance`、`capa`、`containment`、`recall` 等则是面向质量问题生命周期的专用领域。

**章节来源**

- [lib.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)

## 基础设施模块

基础设施模块回答的是“如何建模身份、状态机、模式、契约、签名与变更”。它们被几乎所有领域模块依赖。

### FSM 与门模型

`gate.rs` 定义四档授权门：

- G0：受控读。
- G1：Agent 只能创建 AI_DRAFTED 记录。
- G2：仅限预授权、有界、确定的动作；Agent 不得停机或宣称隔离成功。
- G3：高风险签批必须由人完成，Agent 或 System 签署关闭一律拒绝并需安全审计。

`Actor` 是服务端主体：含 ID、租户、身份类型、展示名、角色、最高门、允许的源头系统和站点范围。`Denial` 把所有拒绝原因统一结构化，便于 API 层转换为状态码与错误码。

`fsm.rs` 定义 `QualityEvent` 的状态：AI 草稿、开放、隔离中、调查、CAPA 进行中、有效性评审、已关闭、已取消。每条可达转换由 `Rule` 显式声明：

```mermaid
flowchart TD
    Start["当前状态"] --> Find["查找允许的目标状态与动作"]
    Find --> Found{"找到规则?"}
    Found -->|否| Illegal["非法状态转换"]
    Found -->|是| Gate["检查授权门"]
    Gate --> GateOk{"授权通过?"}
    GateOk -->|否| Deny["返回门拒绝"]
    GateOk --> Guard["检查守卫条件"]
    Guard --> GuardOk{"守卫通过?"}
    GuardOk -->|否| GuardFail["守卫失败"]
    GuardOk --> Transition["状态可迁移"]
```

`check_transition` 先查表确定 `from → to` 是否允许，再做 `authorize`。若门被拒绝，会被包装进 `FsmError::Gate`，因此即使守卫通过也不能绕过 Agent 权限。守卫部分覆盖无守卫、未完成隔离、CAPA 有效性未记录、关闭就绪等情形。关闭还要求没有闭锁块、存在人类签名、CAPA 有效、有效性评审已记录。

```mermaid
classDiagram
    class Gate {
        +G0
        +G1
        +G2
        +G3
        +as_str()
        +parse(value)
    }

    class IdentityKind {
        +Human
        +Agent
        +System
        +as_str()
    }

    class Action {
        +Read
        +CreateAiDraft
        +WriteRecord
        +Sign
        +CloseRecord
        +StartRecall
        +ManagePartyBinding
        +as_str()
    }

    class Actor {
        +id
        +tenant_id
        +kind
        +display_name
        +roles
        +max_gate
        +allowed_source_systems
    }

    class Denial {
        +Unauthenticated
        +InsufficientGate
        +AgentNotPermitted
        +AgentHighRiskRejected
        +SystemNotPermitted
        +DelegationExpired
        +DelegationRevoked
    }

    class Preauthorization {
        +object_type
        +action
        +max_quantity
        +expires_at
        +site_scope
    }

    class BoundedRequest {
        +object_type
        +action
        +quantity
        +site_id
        +requested_at
    }

    class Delegation {
        +id
        +delegator
        +delegate_actor_id
        +actions
        +object_types
        +expires_at
        +revoked
    }

    Gate --> IdentityKind : "约束"
    Gate --> Action : "授权"
    Actor --> Gate : "拥有 max_gate"
    Denial --> Gate : "拒绝原因含期望门"
    Preauthorization --> Action : "限定动作"
    BoundedRequest --> Preauthorization : "对照执行"
    Delegation --> Action : "临时授权动作集"
```

**图示来源**

- [gate.rs:1-200](file://crates/qms-kernel/src/gate.rs#L1-L200)

`events.rs` 路由通过 `routes::authorize_action` 调用 `authorize_delegated`，然后把 `qms_kernel::qualification::blocks_approval` 的结果附加到 API 响应或安全审计日志中。

### schema：编译型 JSON Schema 子集验证器

`schema.rs` 实现了一个刻意很小的 JSON Schema 验证子集。它支持 `type`、`required`、`properties`、`items`、`enum`、`const`、范围约束、长度约束、`uuid`/`date-time`/`date` 格式、`$defs`、`$ref`、`oneOf`、`anyOf`、`allOf` 等关键字。

不支持的关键字——包括 `pattern`、`not`、`if/then/else`、`multipleOf`——在编译期表现为受控拒绝，而不是静默跳过。这避免了“看起来合法的 Schema”在运行时产生隐蔽行为。

`SchemaError` 带 path，`ValidationIssue` 也带 path，形成从 `$` 到叶子节点的可追踪报告。Trait、对象记录和证据都经过这个验证器，从而让 `food.temperature_excursion`、`food.inspection_result` 等 Payload 有可回归的结构契约。

### command：控制命令骨架

`command.rs` 规定控制命令必须携带唯一 ID、目标源头系统、目标引用、目标版本、授权基础和截止时间。`ControlCommand` 是命令的外送表示，`CommandError` 列出空 ID、重复 ID、缺失目标、缺失版本、未知授权类型、过去截止时间、过期、目标版本不匹配、直写源数据库等错误。

`AUTHORIZATION_KINDS` 固定为 `G3_SIGNATURE`、`POLICY`、`DELEGATION`、`HUMAN_DECISION` 四种。校验函数 `validate_command` 在命令发出时执行，`assert_deliverable` 和 `deadline_allows_delivery` 在执行阶段重新校验，`check_target_version` 确保目标未被后续更新冲掉。

### signature：人类专属签名语义

`signature.rs` 定义五种签名含义：审阅、批准、关闭、放行、有效性。`Signature` 只接受人类签发者；其工厂方法强制填入 `SIGNER_KIND_HUMAN`，因此无论调用点来自路由还是测试，都无法伪造 Agent 或 System 签名的 `SigningMeaning`。

### citation：Agent 引用的可解析性检查

`citation.rs` 维护一份 15 种 `RefType`，包括质量事件、隔离、问题求解、召回、变更、文档、培训、风险、检验规范、审计、合规方、产品参考、批次谱系、证据快照和源头记录版本。

`CitationIndex` 由 API 层根据当前租户填充后传入内核。索引按租户、类型、ID 和版本精确查找，再判断适用时间范围和适用性标志。引用解析存在不等于引用内容正确，常量 `CITATION_NOT_PROOF_NOTE` 明确表达这一约束：引用必要但不充分，人工审查者仍对 AI_DRAFTED 内容负责。

### change_identification：无版本源头的事实标识

当源头系统不递增版本时，平台不应虚构版本。`ChangeScheme` 只有两个取值：`SourceVersion` 与 `PayloadDigest`。

`identify_change` 的行为是：

1. 若存在非空白版本，使用源头版本。
2. 若不存在版本，但合同声明 `PAYLOAD_DIGEST`，使用负载哈希。
3. 否则返回 `VERSION_REQUIRED`。
4. 使用负载哈希但未提供任何哈希，返回 `DIGEST_REQUIRED`。

空字符串被视作“无版本”，而不是伪装版本。这一假设直接支撑审计链与幂等范围的稳定性。

### rules：确定性规则注册表

`rules.rs` 把每条规则声明为 ID、描述、可读条件、可用源头系统及求值函数。内置规则涉及异常检验、缺检、温度超限、职责漏做、职责迟到、证书过期、授权撤销、岗位不匹配、超限、数据间隔、校准过期、仪表失效等。

关键点在于：

- LLM 不参与规则选择。
- 未知 ID 被拒绝。
- 时间比较失败时返回 false，不推断过期。
- 数值越界判断需要最小值、最大值和测量值全部存在。
- 每条规则都能针对给定 JSON 重复求值。

### traits：可演进的 Trait 载荷

`traits.rs` 把 Trait 名称、版本、语义、审计义务、索引预算和 scope 集中登记，并为每个 Trait 持有 schema 构造器。`validate_trait_payload` 先用 `rule::Schema::compile` 编译，再验证负载，最终把 `ValidationIssue` 列表包装为 `TraitError`。当前登记了食品冷链温度漂移与单次检测结果两类，scope 均为 food。

### closure、idempotency、outbox 与 workflow

`closure` 模块收集隔离、检验、证据、CAPA 和闭锁块，给出 `ClosureInput`、`ClosureAssessment` 和 `ClosureBlocker`；`idempotency` 维护幂等作用域键，防止同源事件在事务中重复生效；`outbox` 与 `outbox_worker` 共同承担跨源投递的消息骨架；`workflow` 把通用对象的创建、转态、所有权、链接记录和签名要求串起来，再由 `objects` 暴露给 API。

**章节来源**

- [gate.rs:1-200](file://crates/qms-kernel/src/gate.rs#L1-L200)
- [fsm.rs:1-200](file://crates/qms-kernel/src/fsm.rs#L1-L200)
- [fsm.rs:200-279](file://crates/qms-kernel/src/fsm.rs#L200-L279)
- [schema.rs:1-200](file://crates/qms-kernel/src/schema.rs#L1-L200)
- [command.rs:1-200](file://crates/qms-kernel/src/command.rs#L1-L200)
- [signature.rs:1-68](file://crates/qms-kernel/src/signature.rs#L1-L68)
- [citation.rs:1-200](file://crates/qms-kernel/src/citation.rs#L1-L200)
- [change_identification.rs:1-104](file://crates/qms-kernel/src/change_identification.rs#L1-L104)
- [rules.rs:1-200](file://crates/qms-kernel/src/rules.rs#L1-L200)
- [traits.rs:1-165](file://crates/qms-kernel/src/traits.rs#L1-L165)

## 校验与哈希

### canonicalize：顺序稳定的规范 JSON

`canonical.rs` 的核心目标是让 Rust 内的 JSON 与 PostgreSQL JSONB 往返结果保持一致。它要求：

1. 对象键按字节序排序。
2. 不输出无意义空白。
3. 遇到浮点数立即拒绝。
4. 整数和无损小数按确定方式写入。
5. 数组和对象递归规范。

`write_canonical` 遍历 `Value` 树，为每个分支累积路径，例如 `$.b[1].name`。对象键被拷贝后排序再序列化；字符串与键使用 JSON 双引号序列化；数组元素间插入逗号。返回值是紧凑的规范字符串，而不是格式化后的可读 JSON。

`FloatNotSupported` 与 `UnsupportedNumber` 的错误信息都包含路径，便于上层定位导致摘要不稳定之处。

### digest_value 与对象审计

`digest_value` 先把 `serde_json::Value` 规范化为字符串，再用 `sm3_hex` 计算摘要。该摘要可用于对象版本指纹、审计 payload 指纹、负载变更检测和 Outbox 持久化前的一致性断言。

`api::routes::events` 和 `api::routes::objects` 都在导入并使用 `digest_value`。这意味着 API 层的记录修订和审计记录会基于内核的规范输出计算哈希，而不是任意序列化结果。

### sm3_hex 与工作向量

`sm3_hex` 直接调用 `sm3` crate，并返回长度为 64 的低写十六进制。内置测试使用已知测试向量验证“abc”的 SM3 结果，确保算法行为不受平台或编译器影响。这是审计链能在不同构建之间比对的前提。

### 审计链关联

`audit.rs` 的每条审计记录包含 `prev_hash` 和 `record_hash`。`AuditRecord::new` 会把微秒级时间戳截断为纳秒以下精度，以避免 PostgreSQL `timestamptz` 往返改变原始毫秒之后的时间位。

`canonical_form` 把除 `record_hash` 之外的字段序列化为规范 JSON。`recompute_hash` 把 `prev_hash` 与规范表单拼接后再求 SM3。因此，只要记录字段顺序、时间精度、payload 结构或 `prev_hash` 被修改，`record_hash` 都会变化。

`verify_chain` 从租户的 `genesis_hash` 开始，逐项校验：

1. `seq` 必须从 1 单调递增。
2. `prev_hash` 必须等于上一条记录的 `record_hash`。
3. 重新计算的 `record_hash` 必须等于存储值。
4. 如果某条记录规范化失败，也会中断并报告 `broken_at_seq`。

```mermaid
flowchart TD
    Start["加载租户审计记录"] --> Genesis["计算租户起始摘要"]
    Genesis --> SeqCheck{"seq 是否符合期望?"}
    SeqCheck -->|否| BreakSeq["记录损坏位置"]
    SeqCheck -->|是| PrevHash{"prev_hash 是否匹配前一条?"}
    PrevHash -->|否| HashMismatch["prev_hash 不匹配"]
    PrevHash -->|是| Recompute["重新计算 record_hash"]
    Recompute --> StoredEqual{"是否与存储值相等?"}
    StoredEqual -->|否| ContentBroken["record_hash 与内容不符"]
    StoredEqual -->|是| Advance["推进到下一条"]
    Advance --> More{"还有记录?"}
    More -->|是| SeqCheck
    More -->|否| Valid["整链有效"]
```

**图示来源**

- [audit.rs:1-182](file://crates/qms-kernel/src/audit.rs#L1-L182)

**章节来源**

- [canonical.rs:1-142](file://crates/qms-kernel/src/canonical.rs#L1-L142)
- [audit.rs:1-182](file://crates/qms-kernel/src/audit.rs#L1-L182)

## 内核测试策略

qms-kernel 的测试集中在 `tests` 目录，重点围绕门控策略、状态机、命令、变更识别、引用、属性与审计链。

### 穷举门控

`tests/fsm_and_gates.rs` 展示了 G0 到 G3 的最小完备断言：

- G0 读对人类、Agent、Source System 三身份均放行。
- Agent 可创建 AI 草稿，但不能写正式记录。
- Source System 不能创建 AI 草稿。
- Agent 不得发出隔离命令，也不得确认隔离回执。
- G2 的有界动作需匹配对象类型、动作、数量上限、站点范围和时间窗口；超出任一维度应拒绝。
- Agent 在任何情况下不得运行高风险有界动作。
- G3 的所有高风险动作对 Agent 返回高拒绝并需安全审计；Source System 同样被拒绝。
- Human 在对应门级别可执行隔离命令。

这种“身份 × 动作 × 门 × 约束”的组合，正是纯函数范式的最大价值所在：不需要启动服务器即可覆盖大量危险路径。

### 穷举状态机与门控联动

`fsm.rs` 中的 `RULES` 是一个静态数组，每条记录声明 `from`、`to`、`guard`、`action`。`find_rule` 做严格匹配，找不到即视为非法转换。测试可以用相同数据结构构造 `TransitionContext`，覆盖：

- 所有 `None` 守卫的路径。
- 未完成隔离却进入调查的拒绝。
- CAPA 未关联时的有效性评审拒绝。
- 有效 CAPA 缺失时的关闭拒绝。
- 闭锁块导致的关闭拒绝。
- 缺少人类签名时的关闭拒绝。
- 有效性评审不是 `Some(false)` 前的逆向回流限制。
- Gate 拒绝优先于守卫通过。

### 审计链穷举

`tests/audit_chain.rs` 类测试可使用 `genesis_hash` 创建链首，然后依次构造 `prev_hash`，最后用 `verify_chain` 断言整链有效。若要覆盖异常路径，可打乱 seq、替换中间记录的 `record_hash`、注入非法 payload 或故意中断 `prev_hash`，观察 `ChainVerification.broken_at_seq`。

### 变更识别穷举

`tests/change_identification.rs` 可覆盖四种组合：

| 输入 | 声明策略 | 预期 |
|---|---|---|
| 非空版本 | 不声明 | 使用源头版本 |
| 空版本 | SOURCE_VERSION | `VERSION_REQUIRED` |
| 空版本 | PAYLOAD_DIGEST | 使用负载哈希 |
| 空版本 | PAYLOAD_DIGEST | 缺少哈希时返回 `DIGEST_REQUIRED` |

### Schema 与 Trait 穷举

由于 `schema.rs` 对未支持关键字编译期拒绝，新增无效 Schema 会阻止构建，而不是运行时报错。`traits.rs` 则可通过 `validate_trait_payload` 穷举合法 payload、额外属性、必填字段、枚举值和负数时长。

**章节来源**

- [fsm_and_gates.rs:1-200](file://crates/qms-kernel/tests/fsm_and_gates.rs#L1-L200)
- [fsm.rs:1-279](file://crates/qms-kernel/src/fsm.rs#L1-L279)
- [audit.rs:1-182](file://crates/qms-kernel/src/audit.rs#L1-L182)
- [change_identification.rs:1-104](file://crates/qms-kernel/src/change_identification.rs#L1-L104)
- [schema.rs:1-200](file://crates/qms-kernel/src/schema.rs#L1-L200)
- [traits.rs:1-165](file://crates/qms-kernel/src/traits.rs#L1-L165)

## 与 qms-api 路由的调用关系

qms-api 是唯一把 qms-kernel 接入 HTTP 的载体。它通过 `Cargo.toml` 的 `path = "../qms-kernel"` 引入内核，并在 `build_router` 中注册所有路由。

```mermaid
sequenceDiagram
    participant Client as "HTTP 客户端"
    participant Router as "Axum 路由"
    participant Ctx as "ReqCtx"
    participant Kernel as "qms_kernel"
    participant Db as "PostgreSQL"

    Client->>Router: POST /objects/{type}/records/{id}/transition
    Router->>Ctx: 解析鉴权上下文
    Ctx-->>Router: Actor、租户、请求 ID
    Router->>Kernel: gate::authorize_delegated(Action, Delegatation)
    Kernel-->>Router: Gate 或 Denial
    Router->>Kernel: workflow::check_transition(Contract)
    Kernel-->>Router: 合法性或 WorkflowError
    Router->>Db: 打开租户事务
    Router->>Db: 写对象记录、修订、审计、Outbox
    Router-->>Client: 成功或错误
```

**图示来源**

- [lib.rs:40-200](file://crates/qms-api/src/lib.rs#L40-L200)
- [mod.rs:120-200](file://crates/qms-api/src/routes/mod.rs#L120-L200)
- [fsm.rs:200-279](file://crates/qms-kernel/src/fsm.rs#L200-L279)
- [gate.rs:1-200](file://crates/qms-kernel/src/gate.rs#L1-L200)

### 路由与内核的职责边界

| 层次 | qms-api 职责 | qms-kernel 职责 |
|---|---|---|
| 身份 | 从服务端认证上下文提取 Actor，不从请求头派生身份 | 提供 `Actor`、`IdentityKind`、`Gate` |
| 授权 | 调用 `authorize_delegated` 并映射为 HTTP 错误 | 计算实际门、返回 `Denial` |
| 状态 | 加载/保存对象与事件记录 | 计算转换、守卫、所有权、签名含义 |
| 校验 | 解析 body、uuid、citations | 提供 schema、trait、citation、rules |
| 哈希 | 在落库前计算摘要 | 提供 `canonicalize`、`digest_value`、`sm3_hex` |
| 审计 | 开启事务、追加审计记录 | 提供 `AuditRecord` 与 `verify_chain` |
| Outbox | 入队、重试、回放 | 提供 `outbox`、`outbox_worker`、`delivery` |
| 外部 IO | 连接 PostgreSQL、Redis、文件系统 | 不感知 I/O |

### 典型调用链

以对象记录转态为例：

1. 路由解析对象类型、记录 ID 和转态请求。
2. `require_contract` 查找对象注册表，确认该对象受内核契约保护。
3. `workflow::create_action`、`transition_action`、`signing_meaning` 确定需要的 Action 和签名。
4. `gate::authorize` 或 `authorize_delegated` 完成门控。
5. `workflow::check_transition` 验证初始状态、所需字段、守卫和闭锁。
6. 路由把结果写回 `object_records` 与 `object_record_revisions`。
7. 使用 `digest_value` 生成负载摘要，并追加审计条目。
8. 必要时通过 Outbox 通知下游源头系统。

再以质量事件过渡为例，`events::transition_event` 导入 `qms_kernel::fsm::check_transition`、`closure::assess_closure`、`citation::validate_citations`、`rules`、`signature`、`canonical::digest_value` 与 `sm3_hex`。它证明 API 层更像组合器，真正的策略在 kernel。

**章节来源**

- [Cargo.toml:1-44](file://crates/qms-api/Cargo.toml#L1-L44)
- [lib.rs:40-200](file://crates/qms-api/src/lib.rs#L40-L200)
- [mod.rs:1-200](file://crates/qms-api/src/routes/mod.rs#L1-L200)
- [events.rs:1-240](file://crates/qms-api/src/routes/events.rs#L1-L240)
- [objects.rs:1-300](file://crates/qms-api/src/routes/objects.rs#L1-L300)

## 依赖分析

qms-kernel 的外部依赖极少，因此它是整个仓库中最稳定的技术层。qms-api 直接依赖 qms-kernel；web 应用只消费 HTTP，不直接依赖内核。

```mermaid
graph TB
    Subgraph_api["qms-api"]
    Subgraph_kernel["qms-kernel"]
    Subgraph_web["apps/web"]

    ApiMain["qms_api lib"] --> KernelLib["qms_kernel lib"]
    ApiRoutes["Axum 路由"] --> KernelLib
    KernelLib --> Canonical["canonical"]
    KernelLib --> Gate["gate"]
    KernelLib --> Fsm["fsm"]
    KernelLib --> Audit["audit"]
    KernelLib --> Schema["schema"]
    KernelLib --> Rules["rules"]
    KernelLib --> Traits["traits"]
    KernelLib --> Signature["signature"]
    KernelLib --> Citation["citation"]
    KernelLib --> ChangeId["change_identification"]
    KernelLib --> DomainMod["acceptance / capа / containment / recall ..."]

    Subgraph_api --> KernelLib
    ApiMain --> Axum["axum"]
    ApiMain --> Sqlx["sqlx"]
    ApiMain --> Sm3["sm3"]
    ApiMain --> Chrono["chrono"]
    ApiMain --> Uuid["uuid"]
    ApiMain --> Serde["serde / serde_json"]

    WebApp["Web 前端"] --> ApiMain
```

**图示来源**

- [Cargo.toml:1-22](file://crates/qms-kernel/Cargo.toml#L1-L22)
- [Cargo.toml:1-44](file://crates/qms-api/Cargo.toml#L1-L44)
- [lib.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)

qms-kernel 对 `qms-api` 无反向依赖。API crate 可自由引入 Tokio、SQLx、Base64、URL、Argon2、thiserror 等运行时和工具库。反过来，kernel 若引入这些依赖，就会破坏“纯函数、无 I/O、可被 Auto-OQ 证据运行独立复用”的设计目标。

模块内部也存在明确的单向依赖：

- `audit` → `canonical`
- `fsm` → `gate`、`closure`
- `traits` → `schema`
- `command` → chrono、serde
- `citation` → chrono、uuid、serde
- `change_identification` → 无外部业务依赖
- `rules` → serde_json、chrono
- `schema` → chrono、uuid、serde_json

没有明显的循环导入；`fsm` 与 `gate` 虽在同一 crate 内密切合作，但 `gate` 并不依赖 `fsm`。

**章节来源**

- [Cargo.toml:1-22](file://crates/qms-kernel/Cargo.toml#L1-L22)
- [Cargo.toml:1-44](file://crates/qms-api/Cargo.toml#L1-L44)
- [fsm.rs:1-20](file://crates/qms-kernel/src/fsm.rs#L1-L20)
- [schema.rs:1-20](file://crates/qms-kernel/src/schema.rs#L1-L20)
- [canonical.rs:1-20](file://crates/qms-kernel/src/canonical.rs#L1-L20)

## 性能与确定性特征

### 性能特点

内核本身不做网络等待、磁盘寻道或锁竞争，因此时间复杂度主要由输入规模决定：

| 组件 | 主要复杂因素 |
|---|---|
| `canonicalize` | 随 JSON 节点数量线性增长，对象按键排序带来近似 O(k log k)，k 为键数 |
| `digest_value` | 一次规范化加上一次 SM3 流式计算 |
| `verify_chain` | 按记录数线性扫描，中途损坏即提前返回 |
| `Rules` | 按注册规则数顺序求值 |
| `CitationIndex` | 按引用列表线性搜索 |
| `Schema.validate` | 随实例与 schema 大小线性增长 |

SM3 是流式哈希算法，适合处理可能较大的 JSON 负载。`canonicalize` 预分配输出字符串容量可减少部分扩容，但整体仍是一次完整遍历。

### 确定性保障

1. 键按字节序排序。
2. 整数不转浮点后序列化。
3. 审计时间截断到微秒，避免数据库往返误差。
4. 时间以 RFC 3339 微秒输出，保证再次规范化不变。
5. `prev_hash` 成为记录内容的一部分，后续修改自然破坏哈希。
6. 规则和 schema 使用受控关键字与静态 ID。
7. `Gate`、`Action`、`RefType`、`EventState`、`SigningMeaning` 均有 `as_str` 与 `parse`，便于与 JSONB、DB 和二进制 wire 格式双向核对。

### 不适合放在 kernel 的部分

以下职责留在 qms-api：

- HTTP 路由注册与路径解析。
- SQL 事务、RLS 租户上下文和连接池管理。
- 用户密码、会话、OAuth、Cookie。
- Redis、文件系统与 Object Storage。
- Outbox 重试、延迟调度与投递失败处理。
- OpenAPI 文档和分页参数。
- 多语言 i18n。

**章节来源**

- [canonical.rs:1-142](file://crates/qms-kernel/src/canonical.rs#L1-L142)
- [audit.rs:1-182](file://crates/qms-kernel/src/audit.rs#L1-L182)
- [rules.rs:1-200](file://crates/qms-kernel/src/rules.rs#L1-L200)
- [citation.rs:1-200](file://crates/qms-kernel/src/citation.rs#L1-L200)
- [schema.rs:1-200](file://crates/qms-kernel/src/schema.rs#L1-L200)

## 故障排查

### 状态转换突然失败

先确认四层：

1. `from → to` 是否在 `fsm::RULES` 中显式存在。
2. `actor.max_gate` 是否满足规则的 `Action` 所需门。
3. 守卫是否因待完成隔离、未记录 CAPA 有效性、闭锁块或缺少人类签名而失败。
4. 是否需要有效性评审结果恰好为 `false` 才允许退回调查。

错误码通常来自 `FsmError::message`，可直接打印或映射为 API 层冲突错误。

### G3 签名被关闭

Agent 或 System 尝试 Sign、CloseRecord、Release、StartRecall、ApproveEffectiveness 时，`gate::authorize` 返回高拒绝。若 API 层使用了 `routes::authorize_action`，还会追加安全审计。排查时应确认：

- 调用者为 Human。
- `max_gate` 达到 G3。
- 签名对象版本与 `Signature.object_version` 一致。
- 对象载荷已通过 `digest_value` 规范化。
- 人类审核者具备有效的资质状态，未被 `qualification::blocks_approval` 阻断。

### 审计链校验失败

`ChainVerification` 会报告检查总数、首个损坏位置和原因。常见原因：

- `prev_hash` 与上一记录不一致，意味着记录被手动修改或删除中间片段。
- `record_hash` 与内容不一致，表示负载、字段顺序或时间精度发生变化。
- `seq` 不连续，表示批量导出时未按升序排序，或数据库记录丢失。
- `canonicalize` 失败，通常是 payload 中出现不可规范化的数字或 JSON 被污染。

修复步骤是重新生成完整的按 `seq` 升序的记录集合，并用 `verify_chain` 从头到尾校验，不要只检查最后一条摘要。

### 控制命令被拒绝

`CommandError` 的 code 与 message 已区分发布期和使用期的失败：

- 发布时：缺少 command_id、重复、缺少目标、缺少目标版本、授权基础为空、授权类型未知、截止时间为过去。
- 投递时：过期。
- 回执时：目标版本不匹配或试图直写源头数据库。

`target_version` 的作用是让源头系统在资源已被刷新后安全拒绝陈旧命令，而不是悄悄修改错误目标。

### 来源记录变更身份失败

`ChangeError::VersionRequired` 表明源头未传版本，但数据合同未声明 `PAYLOAD_DIGEST`。此时应回到 `contract` 配置层决定是否采用负载哈希，而不是让平台自行编造版本。`VersionNotApplicable`、`OutOfScope`、`NotFound` 则在 `citation` 检查中进一步细分。

### 引用不生效

引用检查只保证存在、属当前租户、版本可用且在适用范围内。若 `CitationCheck.resolved` 小于 `count`，应查看 `not found` 或 `version not applicable` 的具体类型与 ID。记住 `CITATION_NOT_PROOF_NOTE`：引用正确不代表 AI 结论正确，仍需人工复核。

### 属性校验失败

`TraitError::Invalid` 携带 `issues`，每项 `ValidationIssue` 都有 path。排查时从 `$` 沿 path 逐步缩小 JSON 字段。若编译期报 schema 错误，通常是因为引入了未在 `SUPPORTED_KEYWORDS` 中的关键字。

**章节来源**

- [fsm.rs:200-279](file://crates/qms-kernel/src/fsm.rs#L200-L279)
- [gate.rs:1-200](file://crates/qms-kernel/src/gate.rs#L1-L200)
- [audit.rs:1-182](file://crates/qms-kernel/src/audit.rs#L1-L182)
- [command.rs:1-200](file://crates/qms-kernel/src/command.rs#L1-L200)
- [change_identification.rs:1-104](file://crates/qms-kernel/src/change_identification.rs#L1-L104)
- [citation.rs:1-200](file://crates/qms-kernel/src/citation.rs#L1-L200)
- [traits.rs:1-165](file://crates/qms-kernel/src/traits.rs#L1-L165)

## 结论

qms-kernel 的价值不在“实现了多少个 API”，而在“把质量控制变成一组可穷举、可追溯、不依赖运行时的确定性函数”。它把最容易被口头规则稀释的部分——门限、状态、授权、签名、引用、规则、审计链——写成静态可验证的结构。

`canonicalize`、`digest_value`、`sm3_hex` 构成了数据不变性的基础：Rust 一侧的 JSON、PostgreSQL JSONB 中的 payload、审计链中的 `prev_hash` 和审计记录本身共享同一规范化路径。一旦某个环节改变了键顺序、数字表示或时间精度，`verify_chain` 就会中断并报告位置，而不是让“看起来正常的历史”继续可信。

qms-api 承担所有 I/O 和运行时耦合，把身份、事务、RLS、Outbox、存储、缓存和 HTTP 封装起来，再把 `qms_kernel` 的结果翻译给用户。这种分层使得质量策略可以被 API 集成测试、内核测试和未来的 Auto-OQ 证据工具共用，而不必重启数据库或挂载真实网络。

未来扩展示意方向也应保持同样的边界：新领域先登记新的 `ObjectContract` 或 `Rule`、新增带 version 的 Trait、增加带路径的 `ValidationIssue`，而不是往 `main` 或路由里散落 if 条件。只有如此，qms-kernel 才能持续充当“确定性质量决策的唯一真相”。