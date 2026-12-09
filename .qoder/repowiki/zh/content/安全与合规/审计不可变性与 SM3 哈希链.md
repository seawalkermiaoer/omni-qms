# 审计不可变性与 SM3 哈希链

<cite>
**本文引用的文件**
- [qms-kernel/src/audit.rs](file://crates/qms-kernel/src/audit.rs)
- [qms-kernel/src/canonical.rs](file://crates/qms-kernel/src/canonical.rs)
- [migrations/20261205000001_platform_core.sql](file://migrations/20261205000001_platform_core.sql)
- [migrations/20261205000003_object_records.sql](file://migrations/20261205000003_object_records.sql)
- [migrations/20261205000012_attachments.sql](file://migrations/20261205000012_attachments.sql)
- [scripts/demo-sm3.mjs](file://scripts/demo-sm3.mjs)
- [crates/qms-api/src/routes/audit.rs](file://crates/qms-api/src/routes/audit.rs)
- [apps/web/src/features/audit/AuditVerifyPanel.tsx](file://apps/web/src/features/audit/AuditVerifyPanel.tsx)
- [apps/web/src/shared/types.ts](file://apps/web/src/shared/types.ts)
- [crates/qms-kernel/tests/audit_chain.rs](file://crates/qms-kernel/tests/audit_chain.rs)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [关键组件详解](#关键组件详解)
6. [依赖关系分析](#依赖关系分析)
7. [性能与实现特性](#性能与实现特性)
8. [故障排查指南](#故障排查指南)
9. [合规要求映射](#合规要求映射)
10. [结论](#结论)

## 简介

OMNI-QMS 使用 SM3 构建租户级审计哈希链，把已记录的源事实和平台操作链接为一个不可随意改动的序列。这条链的关键价值是：任何对已记录审计条目的无同步变更都会被检测到；但它本身不证明“原始数据一定真实”，也不具备抵御特权角色重写整条链的能力，除非链被额外锚定到数据库之外。

本专题聚焦六个主题：

| 主题 | 要回答的问题 |
|---|---|
| 追加写触发器 | `qms_append_only()` 如何阻止更新和删除审计表，为什么这对法规审计很重要 |
| 确定性规范化 | `canonicalize` 如何生成稳定文本键、空白与数字格式 |
| 浮点数拒绝 | 为什么必须拒绝 `jsonb` 浮点，以及它如何防止哈希链断裂 |
| SM3 输出规范 | 64 位十六进制、小写、与 Rust `to_hex` 的关系 |
| 数据库存储形态 | 审计记录、内容哈希、负载哈希与版本化对象的关联方式 |
| 前端验证与自动校验 | `AuditVerifyPanel` 的行为及其与 Auto-OQ 的联动 |

## 项目结构

审计不可变性横跨数据库迁移、Rust 内核、API 路由和前端子模块：

```mermaid
graph TB
    PG["PostgreSQL<br/>审计与不可变表"] --> API["qms-api<br/>审计路由"]
    API --> Kernel["qms-kernel<br/>审计与规范化"]
    Kernel --> Canonical["canonical.rs<br/>SM3 与键排序"]
    Kernel --> Chain["audit.rs<br/>哈希链验证"]
    Front["web 前端<br/>AuditVerifyPanel"] --> API
    Test["内核测试<br/>audit_chain.rs"] --> Chain
    Demo["demo-sm3.mjs<br/>JS 参考向量"] --> Canonical
```

**图示来源**
- [qms-kernel/src/audit.rs:1-20](file://crates/qms-kernel/src/audit.rs#L1-L20)
- [qms-kernel/src/canonical.rs:1-10](file://crates/qms-kernel/src/canonical.rs#L1-L10)
- [crates/qms-api/src/routes/audit.rs:1-20](file://crates/qms-api/src/routes/audit.rs#L1-L20)
- [scripts/demo-sm3.mjs:1-10](file://scripts/demo-sm3.mjs#L1-L10)

**本节来源**
- [qms-kernel/src/audit.rs:1-25](file://crates/qms-kernel/src/audit.rs#L1-L25)
- [qms-kernel/src/canonical.rs:1-25](file://crates/qms-kernel/src/canonical.rs#L1-L25)
- [crates/qms-api/src/routes/audit.rs:1-20](file://crates/qms-api/src/routes/audit.rs#L1-L20)

## 核心组件

系统围绕四条相互约束的防线组织：

| 层级 | 责任 |
|---|---|
| PostgreSQL 函数与触发器 | 在数据库层面阻止对审计、证据、签名、事件修订等表的 UPDATE 与 DELETE |
| Rust 规范化模块 | 将 JSON 对象转成字节序稳定的规范化文本 |
| Rust 审计模块 | 以 SM3 计算哈希值，并按顺序检查 `prev_hash` 与 `record_hash` |
| API 与前端界面 | 提供审计导出、链完整性检查和断链展示 |

审计记录的结构由内核定义；数据库中对应列则用于持久化链指针、载荷指纹和元数据。

**本节来源**
- [qms-kernel/src/audit.rs:27-90](file://crates/qms-kernel/src/audit.rs#L27-L90)
- [migrations/20261205000001_platform_core.sql:331-351](file://migrations/20261205000001_platform_core.sql#L331-L351)

## 架构总览

下面的序列图展示前端发起校验时，服务端如何加载完整链并逐条验证：

```mermaid
sequenceDiagram
    participant UI as "前端 AuditVerifyPanel"
    participant Client as "客户端 API 封装"
    participant Route as "后端 /audit/verify"
    participant Store as "audit_records 表"
    participant Kernel as "verify_chain"
    participant Canonical as "canonicalize + sm3_hex"

    UI->>Client: 用户点击“验证审计链”
    Client->>Route: GET /api/v1/audit/verify
    Route->>Store: 按 tenant_id 加载审计记录
    Store-->>Route: 排序后的行集合
    Route->>Kernel: 传入租户标识与记录列表
    Kernel->>Kernel: 计算预期 prev_hash
    Kernel->>Canonical: 规范化审计记录
    Canonical-->>Kernel: 确定性的 JSON 文本
    Kernel->>Kernel: SM3(prev_hash + canonical)
    Kernel-->>Route: 有效性、检查数、断链位置
    Route-->>Client: valid、checked、broken_at_seq、reason、limitation
    Client-->>UI: 渲染通过或中断状态
```

**图示来源**
- [crates/qms-api/src/routes/audit.rs:80-115](file://crates/qms-api/src/routes/audit.rs#L80-L115)
- [qms-kernel/src/audit.rs:143-182](file://crates/qms-kernel/src/audit.rs#L143-L182)

## 关键组件详解

### 追加写触发器与法规合规防线

数据库层定义了名为 `qms_append_only()` 的触发器函数。当对受保护表执行 UPDATE 或 DELETE 时，它会立即抛出错误码 `42501`，消息形式为“表 X 是只追加：Y 不允许”。触发器覆盖以下类型的数据：

| 表 | 用途 |
|---|---|
| `audit_records` | SM3 审计链 |
| `source_record_versions` | 源记录不可变版本 |
| `evidence_snapshots` | 证据快照 |
| `signatures` | 电子签名凭证 |
| `event_revisions` | 质量事件修订 |
| `containment_acks` | 围堵确认 |
| `recall_quantity_snapshots` | 召回数量快照 |

这种设计的合规价值在于：审计追踪通常要求“记录后不可修改”。触发器把这一业务规则从应用代码下沉到数据库引擎。即使应用程序逻辑存在缺陷、外部脚本直接连接数据库，或直接授权给运维账号，UPDATE 与 DELETE 仍会在提交前失败。

需要注意边界条件：

1. 触发器阻止的是更新与删除，并不阻止后续 INSERT 插入伪造或重复编号记录。
2. 如果攻击者持有拥有超级权限、可绕过行级安全与触发器的账户，并且能够重写整条链，仅靠数据库触发器不足以完全证明来源真实性。
3. 因此审计记录声明自己只能检测“已记录内容的未同步变更”，不能替代对外部锚点的证明。

```mermaid
flowchart TD
    Start["UPDATE 或 DELETE 请求进入"] --> CheckTable{"目标表是否在审计防护名单中"}
    CheckTable -->|否| Allow["允许常规 DML"]
    CheckTable -->|是| Raise["抛出 SQLSTATE 42501"]
    Raise --> Abort["事务中止并返回 table is append-only"]
    Allow --> End["完成写入或删除"]
    Abort --> End
```

**图示来源**
- [migrations/20261205000001_platform_core.sql:30-43](file://migrations/20261205000001_platform_core.sql#L30-L43)
- [migrations/20261205000001_platform_core.sql:353-383](file://migrations/20261205000001_platform_core.sql#L353-L383)

**本节来源**
- [migrations/20261205000001_platform_core.sql:30-43](file://migrations/20261205000001_platform_core.sql#L30-L43)
- [migrations/20261205000001_platform_core.sql:353-383](file://migrations/20261205000001_platform_core.sql#L353-L383)

### 确定性规范化规则

`canonicalize` 不是普通的 JSON 序列化。它的目标是让同一份逻辑数据在 Rust 进程和 `jsonb` 往返之间产生相同字节流，从而保证哈希可复现。

具体规则如下：

| 输入 | 规范化行为 |
|---|---|
| JSON 对象 | 按键名按 UTF-8 字节升序排列 |
| 对象键 | 用标准 JSON 字符串编码，禁止无关空白 |
| 布尔值 | 固定输出 `true` 或 `false` |
| 空值 | 输出 `null` |
| 整数 | 正常文本表示 |
| 浮点数 | 直接返回 `FloatNotSupported` |
| 非 `i64`/`u64` 的数字 | 返回 `UnsupportedNumber` |

键排序采用 `sort()`，时间复杂度约为 O(k log k)，k 是字段数量；数组保持原顺序。这个约定非常关键：如果下次序列化时键顺序变化，或者浮点文本发生隐式转换，整条链都会断裂。

**本节来源**
- [qms-kernel/src/canonical.rs:1-35](file://crates/qms-kernel/src/canonical.rs#L1-L35)
- [qms-kernel/src/canonical.rs:62-119](file://crates/qms-kernel/src/canonical.rs#L62-L119)
- [qms-kernel/src/canonical.rs:124-142](file://crates/qms-kernel/src/canonical.rs#L124-L142)

### 为什么拒绝浮点数

`jsonb` 不会保存浮点数的“原始写法”。同一个数值可能被存储为不同形式的十进制或指数表达，而 `canonicalize` 必须在所有运行时都产生完全相同的文本。一旦哈希依赖这段文本，静默往返差异就会破坏后续所有记录。

因此模块采取显式拒绝策略：

| 异常路径 | 含义 |
|---|---|
| `FloatNotSupported` | 发现浮点数字面量 |
| `UnsupportedNumber` | 数字既不是 `i64` 也不是 `u64` |

两个错误均携带路径信息，便于定位是哪一段 payload 包含浮点数。测试中明确验证了含浮点的对象会被拒绝，这是保障哈希链长期可复现的一道硬性规则。

**本节来源**
- [qms-kernel/src/canonical.rs:1-10](file://crates/qms-kernel/src/canonical.rs#L1-L10)
- [qms-kernel/src/canonical.rs:36-61](file://crates/qms-kernel/src/canonical.rs#L36-L61)
- [qms-kernel/src/canonical.rs:112-118](file://crates/qms-kernel/src/canonical.rs#L112-L118)

### SM3 输出长度与大小写约定

Rust 侧的 SM3 输出规范如下：

| 名称 | 输出形式 | 字符数 | 大小写 |
|---|---|---|---|
| `sm3_hex(bytes)` | 完整 SM3 摘要 | 64 | 小写 |
| `digest_value(value)` | 规范化 JSON 再求 SM3 | 64 | 小写 |
| `to_hex(bytes)` | 内部十六进制编码器 | 可变 | 小写 |
| JS 参考实现 `sm3Hex('abc')` | 自测向量 | 64 | 小写 |

Rust 中的 `to_hex` 是自定义编码器，使用固定的 `0123456789abcdef` 查找表。`sm3_hex` 会先执行 SM3 压缩运算，再把 32 字节摘要传给 `to_hex`。这意味着整个链上的哈希文本始终是小写十六进制。

JS 侧 `scripts/demo-sm3.mjs` 提供了纯 JavaScript 参考实现，并通过已知向量 `"abc"` 做自检。这使它适合在浏览器、Node 或工具脚本中重现 Rust 的计算结果。虽然它不参与运行时一致性检查，但可作为跨语言比对依据。

需要特别区分两类哈希：

| 概念 | 作用域 | 典型列或字段 |
|---|---|---|
| `payload_hash` | 单条负载的内容指纹 | 源记录版本、证据快照 |
| `content_hash` | 文档或内容对象的指纹 | 受控文档、附件 |
| `record_hash` | 单条审计记录自身的规范摘要 | `audit_records.record_hash` |
| `prev_hash` | 上一个审计记录的 `record_hash` | `audit_records.prev_hash` |

**本节来源**
- [qms-kernel/src/canonical.rs:62-75](file://crates/qms-kernel/src/canonical.rs#L62-L75)
- [qms-kernel/src/canonical.rs:77-82](file://crates/qms-kernel/src/canonical.rs#L77-L82)
- [scripts/demo-sm3.mjs:60-76](file://scripts/demo-sm3.mjs#L60-L76)
- [migrations/20261205000001_platform_core.sql:101-118](file://migrations/20261205000001_platform_core.sql#L101-L118)
- [migrations/20261205000001_platform_core.sql:133-147](file://migrations/20261205000001_platform_core.sql#L133-L147)
- [migrations/20261205000001_platform_core.sql:341-351](file://migrations/20261205000001_platform_core.sql#L341-L351)
- [migrations/20261205000012_attachments.sql:13-25](file://migrations/20261205000012_attachments.sql#L13-L25)

### 审计链在数据库中的存储形态

`audit_records` 表以租户加序号作为主键约束，确保链内不会出现重复位置：

| 列 | 说明 |
|---|---|
| `id` | 审计记录唯一标识 |
| `tenant_id` | 租户隔离范围 |
| `seq` | 链内递增序号，带唯一约束 |
| `occurred_at` | 动作发生时间 |
| `actor_kind`、`actor_id` | 操作主体 |
| `action`、`category` | 动作语义 |
| `object_type`、`object_id` | 可选业务对象引用 |
| `request_id`、`correlation_id` | 跨流程跟踪 |
| `payload` | `jsonb` 负载 |
| `prev_hash` | 上一条记录的 `record_hash` |
| `record_hash` | 当前记录的 SM3 摘要 |

每条记录的 `record_hash` 计算方式为：

```mermaid
flowchart LR
    A["prev_hash"] --> B["拼接标准化 JSON"]
    B --> C["SM3 计算"]
    C --> D["record_hash"]
```

**图示来源**
- [qms-kernel/src/audit.rs:92-120](file://crates/qms-kernel/src/audit.rs#L92-L120)

链验证按 `seq` 依次进行，共检查三件事：

1. `seq` 必须从 1 开始严格递增。
2. `prev_hash` 必须等于上一条记录的 `record_hash`。
3. 对当前记录重新规范化并计算 SM3，结果必须等于当前 `record_hash`。

只要任一项失败，验证器就报告当前断链位置和原因，并停止继续消费。

**本节来源**
- [qms-kernel/src/audit.rs:121-182](file://crates/qms-kernel/src/audit.rs#L121-L182)
- [migrations/20261205000001_platform_core.sql:331-351](file://migrations/20261205000001_platform_core.sql#L331-L351)

### 版本化对象如何通过哈希链关联

对象系统使用两表结构：当前记录与不可变修订历史。`object_records` 存放活跃版本，`object_record_revisions` 保存每次变更的不可变副本。虽然该版本的审计机制由迁移脚本声明为只追加，但审计链仍可通过业务上下文的对象引用和审计 payload 建立逻辑关联。

与审计链相关的另一类哈希包括：

| 场景 | 列 | 是否参与 SM3 链 |
|---|---|---|
| 审计记录自身 | `record_hash` | 是 |
| 前一条记录指针 | `prev_hash` | 是 |
| 受控文档内容 | `content_hash` | 一般不进入审计链，作为内容指纹 |
| 源记录版本负载 | `payload_hash` | 作为数据指纹，与审计链分离 |
| 证据快照 | `payload_hash` | 同上 |
| 附件内容 | `content_hash` | 长度限制为 64 位，匹配 SM3 输出长度 |

这意味着哈希链主要用于证明“审计记录的先后顺序和内容未被同步篡改”，而 `content_hash`、`payload_hash` 主要证明“某一次负载或内容的指纹”。两者配合使用时，合规审计可以分别回答：

1. 某一时刻的真实负载是什么。
2. 谁在这一时刻记录了这个事实。
3. 这条记录之后的所有内容是否仍然保持链式一致。

**本节来源**
- [migrations/20261205000003_object_records.sql:1-52](file://migrations/20261205000003_object_records.sql#L1-L52)
- [migrations/20261205000001_platform_core.sql:101-147](file://migrations/20261205000001_platform_core.sql#L101-L147)
- [migrations/20261205000001_platform_core.sql:341-351](file://migrations/20261205000001_platform_core.sql#L341-L351)
- [migrations/20261205000012_attachments.sql:13-25](file://migrations/20261205000012_attachments.sql#L13-L25)

### 前端验证页面 `AuditVerifyPanel`

`AuditVerifyPanel` 负责向用户呈现审计链核验结果。其交互可分为三个阶段：

1. **初始状态**：显示标题，按钮可用且尚未有结果。
2. **验证中**：`pending` 为真时禁用按钮，避免重复触发。
3. **结果显示**：根据 `result.valid` 分别渲染通过或未通过。

通过分支显示已检查行数，并可显示链尾哈希；未通过分支显示最早断链的 `sequence`，同时仍可展示已成功检查的行数和尾部哈希。此外，始终展示限制说明，提醒用户链只能检测“未同步变更”，不能代替来源真实性证明。

需要注意的是，当前面板没有直接显示逐条比对的详细差异列表，而是以概要结果加上通用说明为主。若需逐行诊断，应结合 `/api/v1/audit` 返回的记录，对照链校验结果定位断点附近的内容差异。

**本节来源**
- [apps/web/src/features/audit/AuditVerifyPanel.tsx:1-42](file://apps/web/src/features/audit/AuditVerifyPanel.tsx#L1-L42)
- [apps/web/src/shared/types.ts:279-293](file://apps/web/src/shared/types.ts#L279-L293)

### 与 Auto-OQ 自动验证的联动

Auto-OQ 是一条自动运行的一致性检查通道，不等同于认证证书。其后端实现至少会验证两项与审计链相关的内容：

1. 状态机确定性：相同输入必须得到相同转移结果。
2. 审计链自测：构造两条探针记录，第一条校验成功；第二条改动负载后，链校验应在断链位置 `1` 失败。

这意味着 Auto-OQ 可以在启动或定期任务中快速确认“审计链能否检测到篡改”，而不是仅凭表面调用成功就认为数据可信。它把审计链的可检测性从手工核查变成持续可观察的系统能力。

**本节来源**
- [crates/qms-api/src/routes/audit.rs:118-190](file://crates/qms-api/src/routes/audit.rs#L118-L190)

### 外部程序尝试删改审计表时的告警与排障

当外部程序直接连接数据库并对受保护审计表执行 UPDATE 或 DELETE 时，PostgreSQL 会返回 SQLSTATE `42501`，错误信息中包含表和操作的类型。常见现象与步骤如下：

| 现象 | 可能原因 | 建议处理 |
|---|---|---|
| 应用写入审计记录时报 `42501` | 触发了 `trg_audit_records_append_only` | 检查是否存在 UPDATE/DELETE 语句 |
| 备份还原后链校验失败 | 部分记录被替换或删除 | 恢复后重新执行链校验，并根据 `broken_at_seq` 定位 |
| Auto-OQ 审计自测意外失败 | 探针链被外部修改 | 清理探针租户数据并重新执行校验 |
| 校验提示无法规范化 | audit payload 含浮点或不受支持数字 | 修复上游 JSON 模型，保留整数而非浮点 |
| 多个租户链交叉误判 | 校验使用了错误的 `tenant_id` | 确认当前事务租户上下文 |

推荐排障顺序：

1. 查看完整 SQLSTATE `42501` 信息，确认目标表和操作类型。
2. 用后端导出接口查询最近审计记录，确认是否存在断链。
3. 调用 `/api/v1/audit/verify`，读取 `valid`、`checked`、`broken_at_seq` 和 `reason`。
4. 核对断链位置的 `prev_hash`、`record_hash`、`payload` 是否与链前后记录匹配。
5. 不要试图绕过触发器修复数据；应先隔离问题租户，再使用官方导入或重建流程。

**本节来源**
- [migrations/20261205000001_platform_core.sql:30-43](file://migrations/20261205000001_platform_core.sql#L30-L43)
- [crates/qms-api/src/routes/audit.rs:80-115](file://crates/qms-api/src/routes/audit.rs#L80-L115)
- [crates/qms-api/src/routes/audit.rs:155-190](file://crates/qms-api/src/routes/audit.rs#L155-L190)

## 依赖关系分析

```mermaid
classDiagram
    class AuditRecord {
        +uuid id
        +uuid tenant_id
        +int64 seq
        +DateTime occurred_at
        +string actor_kind
        +uuid actor_id
        +string action
        +string category
        +Option~string~ object_type
        +Option~uuid~ object_id
        +Option~uuid~ request_id
        +Option~uuid~ correlation_id
        +Value payload
        +string prev_hash
        +string record_hash
        +new(...) Result
        +canonical_form() Result
        +recompute_hash() Result
    }

    class ChainVerification {
        +bool valid
        +uint64 checked
        +Option~int64~ broken_at_seq
        +Option~string~ reason
    }

    class CanonicalError {
        +FloatNotSupported path
        +UnsupportedNumber path
    }

    class VerificationFlow {
        +verify_chain(tenant_id, records) ChainVerification
        +genesis_hash(tenant_id) string
    }

    VerificationFlow --> AuditRecord : "遍历并验证"
    AuditRecord --> CanonicalError : "可能返回"
```

**图示来源**
- [qms-kernel/src/audit.rs:27-203](file://crates/qms-kernel/src/audit.rs#L27-L203)
- [qms-kernel/src/canonical.rs:36-61](file://crates/qms-kernel/src/canonical.rs#L36-L61)

## 性能与实现特性

| 关注点 | 实现方式 |
|---|---|
| 哈希算法 | SM3，固定 32 字节输出 |
| 链长度增长 | 线性验证 O(n) |
| 规范化比较 | 单次 JSON 结构化遍历 |
| 键排序 | 每对象 O(k log k) |
| 小数风险 | 通过异常提前阻断，避免隐性精度损失 |
| 错误传播 | 校验失败即返回断链位置 |

对于大审计链，后端接口提供 limit 参数控制导出规模；验证则一次性加载整条链。生产部署应考虑租户规模、链增长速率、内存占用及备份恢复后的全量校验频率。

[本节不直接分析特定代码块]

## 故障排查指南

以下是基于实现行为的系统性排障建议：

1. **识别错误来源**
   - 如果看到 SQLSTATE `42501`，重点排查哪些外部连接或运维脚本触发了 UPDATE/DELETE。
   - 如果链校验失败但没有 SQL 错误，重点看 `broken_at_seq` 和 `reason`。

2. **检查规范化失败**
   - 若 `reason` 提到规范化失败，检查 payload 是否含浮点或非 `i64`/`u64` 数字。
   - 使用 `canonicalize` 的错误路径定位具体字段。

3. **检查顺序污染**
   - 链校验要求 `seq` 从 1 递增。删除中间项会立即导致后续记录断链。
   - 重排记录同样会被判定为无效。

4. **区分哈希类型**
   - 如果怀疑业务数据不一致，优先检查 `payload_hash` 或 `content_hash`。
   - 如果怀疑审计链中断，优先检查 `prev_hash` 与 `record_hash`。

5. **隔离租户影响**
   - 每个租户使用独立 genesis 起点，其他租户链不得用于验证。

6. **避免自行修补审计链**
   - 正确做法是保留错误线索、恢复数据源、重新触发导入或校验，而不是跳过触发器或手动改写审计记录。

**本节来源**
- [qms-kernel/src/canonical.rs:36-61](file://crates/qms-kernel/src/canonical.rs#L36-L61)
- [qms-kernel/src/audit.rs:143-182](file://crates/qms-kernel/src/audit.rs#L143-L182)
- [migrations/20261205000001_platform_core.sql:353-383](file://migrations/20261205000001_platform_core.sql#L353-L383)

## 合规要求映射

食品与制药监管中的审计追踪通常要求记录“谁在何时做了什么事、数据版本如何演变、事后是否可验证”。该系统通过以下方式支撑这些要求：

| 合规要求 | 系统实现 | 注意事项 |
|---|---|---|
| 记录后不可修改 | `qms_append_only()` 触发器统一阻止审计、签名、证据、事件修订等表的 UPDATE/DELETE | 不阻止特权全局重写，仍需外部锚点 |
| 审计顺序可验证 | `seq`、`prev_hash`、`record_hash` 组成 SM3 链 | 删除或重排会导致断链 |
| 数据内容可追溯 | `payload_hash`、`content_hash` 存储负载或文档指纹 | 应与审计记录的业务上下文一起解释 |
| 电子签名证据 | `signatures` 表记录签名主体、对象、版本与记录摘要，并指向审计记录 | 审计表本身不可更新或删除 |
| 跨租户隔离 | 行级安全策略与 `tenant_id` 约束 | 校验必须以正确租户上下文执行 |
| 算法透明性 | SM3 输出长度和小写十六进制在 Rust 与 JS 中均可验证 | 不代表已获认证，也不代替签名算法认证 |
| 过程可解释 | 链验证返回断链位置和原因 | 不应只展示通过/失败 |

审计链的价值是“检测到未同步变更”和“形成可复现的证据顺序”，但它并不单独构成完整的来源真实性证明。合规评估应当同时考虑数据来源质量、身份认证、权限控制、不可变审计、外部链锚点和审计监督。

**本节来源**
- [qms-kernel/src/audit.rs:1-20](file://crates/qms-kernel/src/audit.rs#L1-L20)
- [migrations/20261205000001_platform_core.sql:353-383](file://migrations/20261205000001_platform_core.sql#L353-L383)
- [migrations/20261205000001_platform_core.sql:331-351](file://migrations/20261205000001_platform_core.sql#L331-L351)
- [crates/qms-api/src/routes/audit.rs:1-20](file://crates/qms-api/src/routes/audit.rs#L1-L20)

## 结论

审计不可变性在本系统中由三层共同实现：

1. **数据库触发器** 阻止对审计、签名、证据、事件修订等表的 UPDATE 与 DELETE，并把错误提升到 SQLSTATE `42501`。
2. **确定性规范化** 以字节序键排序、禁用无意义空白、拒绝浮点数为代价，确保哈希在不同运行时可复现。
3. **SM3 哈希链** 把每条记录的前指针与自身规范摘要串联起来，使删除、篡改、重排都能在验链时暴露。

前端验证界面和 Auto-OQ 自动校验把这些内核能力暴露为可操作、可观察的控制台功能。对外部威胁而言，触发器和链是一组强防御，但不是对全部特权的无限护盾；因此系统设计也明确公开限制说明，并建议通过外部锚点扩展信任边界。