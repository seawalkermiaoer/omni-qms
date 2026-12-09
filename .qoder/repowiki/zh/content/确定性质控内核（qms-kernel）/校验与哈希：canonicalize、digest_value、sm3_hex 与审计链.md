# 校验与哈希：canonicalize、digest_value、sm3_hex 与审计链

<cite>
**本文档引用的文件**
- [crates/qms-kernel/src/canonical.rs](file://crates/qms-kernel/src/canonical.rs)
- [crates/qms-kernel/src/audit.rs](file://crates/qms-kernel/src/audit.rs)
- [crates/qms-kernel/src/signature.rs](file://crates/qms-kernel/src/signature.rs)
- [crates/qms-kernel/src/source.rs](file://crates/qms-kernel/src/source.rs)
- [crates/qms-kernel/src/lib.rs](file://crates/qms-kernel/src/lib.rs)
- [crates/qms-kernel/tests/audit_chain.rs](file://crates/qms-kernel/tests/audit_chain.rs)
- [crates/qms-kernel/tests/source_corrections.rs](file://crates/qms-kernel/tests/source_corrections.rs)
- [crates/qms-api/src/routes/audit.rs](file://crates/qms-api/src/routes/audit.rs)
- [crates/qms-api/src/routes/events.rs](file://crates/qms-api/src/routes/events.rs)
- [scripts/demo-sm3.mjs](file://scripts/demo-sm3.mjs)
</cite>

## 目录
1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录](#附录)

## 引言

本专题文档聚焦 OMNI-QMS 确定性内核（`qms-kernel`）中的**校验与哈希机制**。该系统使用三个紧密协作的原语来保证审计数据的不可篡改性与跨端可复现性：

- **`canonicalize`**：将 JSON 值做字段级规范化排序，排除可变时间戳精度等差异，使不同客户端生成的等价结构产生一致字节流。
- **`digest_value`**：基于规范化后的数据计算 SM3 摘要值（十六进制字符串）。
- **`sm3_hex`**：对任意字节调用 SM3 国密哈希，输出 64 位小写十六进制。

三者串联形成**审计条目（`AuditRecord`）的哈希链**——每条记录的 `record_hash` 由其前一项 `prev_hash` 与其自身的规范化表单共同决定，从而构成一条从租户专属创世哈希出发的单向链接、不可篡改的审计链。签名（`Signature`）则与这些哈希解耦但相互呼应：签名记录的是“人类在某个对象版本上做出的意思表示”，其 `record_digest` 是所针对快照的 SM3 摘要，而非审计链本身。

本文面向具备基础技术背景但希望理解该子系统设计与实现的读者，逐层展开数据结构、处理逻辑与端到端流程。

## 项目结构

与本章主题直接相关的代码分布于三层：

| 层级 | 模块 | 职责 |
| --- | --- | --- |
| 底层原语 | `canoncal.rs` | 规范化、SM3 哈希、十六进制编码 |
| 链式模型 | `audit.rs` | `AuditRecord`、`ChainVerification`、创世哈希、链校验 |
| 人类签名 | `signature.rs` | `Signature`、`SigningMeaning`、人类签署者断言 |
| 上层集成 | `source.rs`、`lib.rs`、`routes/*.rs` | 在源事实校验、API 层中消费上述原语 |
| 测试 | `audit_chain.rs`、`source_corrections.rs` | 覆盖链检测、哈希独立性、错误传播 |

```mermaid
graph TB
    subgraph "qms-kernel 内核"
        canonical["canonical.rs<br/>canonicalize / sm3_hex / digest_value"]
        audit["audit.rs<br/>AuditRecord / verify_chain / genesis_hash"]
        signature["signature.rs<br/>Signature / SigningMeaning"]
        source_mod["source.rs<br/>SourceFact.payload_hash"]
        lib_mod["lib.rs<br/>公开导出 canonicalize/digest_value/sm3_hex"]
    end

    subgraph "qms-api 服务层"
        api_audit["routes/audit.rs<br/>GET /api/v1/audit/verify<br/>AUTO-OQ 自检"]
        api_events["routes/events.rs<br/>record_digest / 签名校验"]
    end

    test_audit["tests/audit_chain.rs"]
    test_source["tests/source_corrections.rs"]
    demo_sm3["scripts/demo-sm3.mjs"]

    lib_mod --> canonical
    canonical --> audit
    canonical --> source_mod
    canonical --> api_events
    audit --> api_audit
    signature --> api_events
    api_audit --> test_audit
    test_source -.-> canonical
    demo_sm3 -.验证向量.-> canonical
```

**图示来源**
- [crates/qms-kernel/src/canonical.rs:1-142](file://crates/qms-kernel/src/canonical.rs#L1-L142)
- [crates/qms-kernel/src/audit.rs:1-182](file://crates/qms-kernel/src/audit.rs#L1-L182)
- [crates/qms-kernel/src/signature.rs:1-68](file://crates/qms-kernel/src/signature.rs#L1-L68)
- [crates/qms-kernel/src/source.rs:1-50](file://crates/qms-kernel/src/source.rs#L1-L50)
- [crates/qms-kernel/src/lib.rs:30-45](file://crates/qms-kernel/src/lib.rs#L30-L45)

**本节来源**
- [crates/qms-kernel/src/lib.rs:30-45](file://crates/qms-kernel/src/lib.rs#L30-L45)

## 核心组件

### canonicalize：字段级规范化排序

`canonicalize` 接收一个 `serde_json::Value`，递归遍历并输出无多余空白、键按字典序排列的紧凑 JSON 字符串。其关键约束：

1. **对象键按字节序排序**：避免 `{"b":2,"a":1}` 与 `{"a":1,"b":2}` 产生不同哈希。
2. **浮点数被拒绝**：因为 `jsonb` 不保留浮点文本形式，静默的差异会破坏所有依赖它的摘要。失败返回 `CanonicalError::FloatNotSupported { path }`。
3. **仅支持 i64/u64 整数**：其它数值类型返回 `CanonicalError::UnsupportedNumber { path }`。
4. **路径追踪**：每个节点携带从根 `$` 展开的路径（如 `$[0].key`），便于定位异常位置。
5. **数组保持顺序**：顺序本身也是语义的一部分，不参与排序。

`write_canonical` 是实际实现，内部依次处理 `Null`、`Bool`、`Number`、`String`、`Array`、`Object` 六种情形。

**本节来源**
- [crates/qms-kernel/src/canonical.rs:69-142](file://crates/qms-kernel/src/canonical.rs#L69-L142)

### digest_value：基于规范化的摘要值

`digest_value(value)` 是对 `canonicalize(value)` 结果的二次封装，直接返回 SM3 的小写十六进制字符串；同样抛出 `CanonicalError`。它把“规范化 + 哈希”两个步骤固化为一步调用，方便业务侧只关心“这个 JSON 的摘要是什么”。

**本节来源**
- [crates/qms-kernel/src/canonical.rs:64-67](file://crates/qms-kernel/src/canonical.rs#L64-L67)

### sm3_hex：国密 SM3 单步哈希与十六进制表示

`sm3_hex(bytes)` 调用 `Sm3` 摘要器完成单步计算，再用内部 `to_hex` 转换为 64 字符小写十六进制。`to_hex` 使用预查表法（`HEX` 常量）以 `O(n)` 时间完成字节到十六进制的转换。单元测试用 SM3 官方测试向量 `"abc"` → `"66c7f0f462eeedd9d1f2d46bdc10e4e24167c4875cf2f7a2297da02b8f4ba8e0"` 作为断言。

Node.js 端的 `scripts/demo-sm3.mjs` 提供了纯 JS 的 SM3 实现，用于跨语言一致性自测，进一步印证了算法的确定性与可复现性。

**本节来源**
- [crates/qms-kernel/src/canonical.rs:45-67](file://crates/qms-kernel/src/canonical.rs#L45-L67)
- [scripts/demo-sm3.mjs:1-76](file://scripts/demo-sm3.mjs#L1-L76)

## 架构总览

下图展示了从“原始事件”到“写入审计表”再到“链式校验通过”的完整数据流，以及签名在其中扮演的角色。

```mermaid
sequenceDiagram
    participant Client as "客户端/上游系统"
    participant API as "API 路由层<br/>events.rs / audit.rs"
    participant Kernel as "qms-kernel 内核"
    participant Canonical as "canonicalize"
    participant Audit as "AuditRecord"
    participant DB as "PostgreSQL audit_records"

    Client->>API: 提交事件或动作请求
    API->>Kernel: 构建 Snapshot / Payload
    Kernel->>Canonical: canonicalize(snapshot)
    Canonical-->>Kernel: 规范化 JSON 字符串
    Kernel->>Kernel: digest_value(snapshot)
    Kernel-->>API: record_digest（十六进制摘要）
    API->>Audit: AuditRecord::new(prev_hash, payload)
    Audit->>Audit: canonical_form() → prev_hash + 自身字段
    Audit->>Audit: recompute_hash() = sm3_hex(prev_hash || canonical_form)
    Audit-->>API: record.record_hash
    API->>DB: INSERT INTO audit_records (...)
    Note over DB: 写入 prev_hash, record_hash, payload 等
    Client->>API: GET /api/v1/audit/verify
    API->>DB: load_chain(tenant_id)
    API->>Audit: verify_chain(tenant_id, records)
    Audit->>Audit: 逐条检查 seq 递增、prev_hash 匹配、record_hash 计算正确
    Audit-->>API: ChainVerification{valid, checked, broken_at_seq, reason}
    API-->>Client: {valid, checked, limitation, tenant_id}
```

**图示来源**
- [crates/qms-api/src/routes/audit.rs:1-200](file://crates/qms-api/src/routes/audit.rs#L1-L200)
- [crates/qms-api/src/routes/events.rs:500-560](file://crates/qms-api/src/routes/events.rs#L500-L560)
- [crates/qms-kernel/src/audit.rs:1-182](file://crates/qms-kernel/src/audit.rs#L1-L182)
- [crates/qms-kernel/src/canonical.rs:1-142](file://crates/qms-kernel/src/canonical.rs#L1-L142)

## 详细组件分析

### 审计记录（AuditRecord）与哈希链

`AuditRecord` 是链上的一个节点，包含标识字段（`id`、`tenant_id`、`seq`）、时间（`occurred_at`，被截断到微秒）、主体与行为描述（`actor_kind`、`actor_id`、`action`、`category`）、目标对象（`object_type`、`object_id`）、关联 ID（`request_id`、`correlation_id`）、业务载荷（`payload`），以及链指针与自身摘要（`prev_hash`、`record_hash`）。

构造过程由 `AuditRecord::new` 驱动：先填充全部字段，再调用 `recompute_hash()` 得到 `record_hash`。注意 `occurred_at` 会被 `truncate_to_micros` 截断到微秒——这是为了消除 `timestamptz` 往返精度抖动导致的哈希变化。

#### canonical_form 与 recompute_hash

`canonical_form()` 将记录的 13 个字段序列化为 JSON 并调用 `canonicalize`，形成一个**确定性的规范化字符串**——这正是参与 `record_hash` 计算的“正文”。

`recompute_hash()` 将 `prev_hash` 与 `canonical_form()` 拼接后再做 SM3 哈希，即：

```
record_hash = SM3(prev_hash || canonical_form(record))
```

这条公式是整条链的核心不变量：任何对 `prev_hash`、`payload`、`action`、`occurred_at` 甚至字段的增删改，都会改变 `record_hash`，进而导致下游所有记录的 `prev_hash` 不再匹配。

```mermaid
flowchart TD
    Start(["构建 AuditRecord"]) --> FillFields["填充字段<br/>id/tenant_id/seq/occurred_at/.../payload"]
    FillFields --> Truncate["occurred_at 截断到微秒"]
    Truncate --> CanonicalForm["canonical_form()<br/>序列化 13 个字段为 JSON"]
    CanonicalForm --> Canonicalize["canonicalize()<br/>键排序/拒绝浮点/去空白"]
    Canonicalize --> BuildStr["拼接字符串<br/>prev_hash + canonical_str"]
    BuildStr --> SM3["sm3_hex() 计算 SM3 摘要"]
    SM3 --> SetHash["写入 record_hash"]
    SetHash --> End(["记录就绪，可写入数据库"])
```

**图示来源**
- [crates/qms-kernel/src/audit.rs:76-130](file://crates/qms-kernel/src/audit.rs#L76-L130)
- [crates/qms-kernel/src/canonical.rs:69-142](file://crates/qms-kernel/src/canonical.rs#L69-L142)

**本节来源**
- [crates/qms-kernel/src/audit.rs:30-130](file://crates/qms-kernel/src/audit.rs#L30-L130)

### 链式校验：verify_chain

`verify_chain(tenant_id, records)` 按 `seq` 升序逐项校验：

1. **创世哈希对齐**：`expected_prev` 初始化为 `genesis_hash(tenant_id)`。
2. **序列号连续**：若 `record.seq != expected_seq`，立即失败并报告 `broken_at_seq`。
3. **前向链接检查**：若 `record.prev_hash != expected_prev`，说明该条被插入或篡改。
4. **内容自证**：重新计算 `recompute_hash()` 并与 `record.record_hash` 比对。
5. **推进指针**：校验通过后，`expected_prev = record.record_hash`，形成单向依赖。

返回 `ChainVerification { valid, checked, broken_at_seq, reason }`。空链视为合法。

```mermaid
flowchart TD
    Start(["verify_chain 入口"]) --> Init["expected_prev = genesis_hash(tenant_id)<br/>checked = 0"]
    Init --> Loop{"还有未校验记录？"}
    Loop -->|否| Done(["返回 ChainVerification{valid:true}"])
    Loop -->|是| CheckSeq["核对 seq == expected_seq ?"]
    CheckSeq --> SeqOk{"序列正确？"}
    SeqOk -->|否| FailSeq["返回 broken_at_seq=record.seq<br/>reason='expected sequence...'"]
    SeqOk -->|是| CheckPrev["核对 prev_hash == expected_prev ?"]
    CheckPrev --> PrevOk{"链接正确？"]
    PrevOk -->|否| FailPrev["返回 broken_at_seq=record.seq<br/>reason='prev_hash does not match'"]
    PrevOk -->|是| Recompute["record.recompute_hash() 并比对 record_hash"]
    Recompute --> HashOk{"哈希一致？"]
    HashOk -->|否| FailHash["返回 broken_at_seq=record.seq<br/>reason='record_hash does not match'"]
    HashOk -->|是| ErrCheck{"规范化为失败？"]
    ErrCheck -->|是| FailCanon["返回 broken_at_seq=record.seq<br/>reason='record could not be canonicalised'"]
    ErrCheck -->|否| Advance["expected_prev = record.record_hash<br/>checked++"]
    Advance --> Loop
```

**图示来源**
- [crates/qms-kernel/src/audit.rs:132-182](file://crates/qms-kernel/src/audit.rs#L132-L182)

**本节来源**
- [crates/qms-kernel/src/audit.rs:132-182](file://crates/qms-kernel/src/audit.rs#L132-L182)

### 创世哈希：genesis_hash

`genesis_hash(tenant_id)` 返回形如 `OMNI-QMS-AUDIT-GENESIS-V1{tenant_id}` 的 SM3 摘要。由于串入了 `tenant_id`，**每个租户拥有独立且唯一**的审计链起点，天然避免多租户链相互污染。测试 `genesis_hash_is_tenant_specific` 断言了两个租户的创世哈希不相等且长度均为 64 个十六进制字符。

**本节来源**
- [crates/qms-kernel/src/audit.rs:22-28](file://crates/qms-kernel/src/audit.rs#L22-L28)

### 签名（Signature）与 record_digest

`Signature` 描述“人类在何时以何种意义对哪个对象版本做了什么确认”，其字段为：

| 字段 | 含义 |
| --- | --- |
| `signer_actor_id` | 签署者主体 ID |
| `signer_kind` | 始终为 `"HUMAN"`，构造函数强制断言 |
| `signing_meaning` | 枚举：`REVIEW`、`APPROVAL`、`CLOSE`、`RELEASE`、`EFFECTIVENESS` |
| `object_version` | 被确认的对象版本号 |
| `record_digest` | 快照的 SM3 摘要（十六进制） |

关键点：**签名并不签名审计链本身**，而是签名“某对象的快照”——即对 `record_digest` 指向的那份数据。因此验签时依赖的是该对象快照的规范化结果，而不是 `AuditRecord` 的字段集合。这一设计把“人类意愿”与“审计轨迹”做了明确边界：审计链证明“平台记录了什么”，签名证明“谁在什么时候认可了什么”。

在事件路由中，`record_digest(snapshot)` 优先调用 `digest_value(snapshot)`；仅在规范化失败时才退化为普通 `serde_json::to_string` 后做 SM3，以确保接口不因非典型输入而崩溃，同时保留最大兼容性。

**本节来源**
- [crates/qms-kernel/src/signature.rs:1-68](file://crates/qms-kernel/src/signature.rs#L1-L68)
- [crates/qms-api/src/routes/events.rs:500-560](file://crates/qms-api/src/routes/events.rs#L500-L560)

### 源事实（SourceFact）中的 payload_hash

除审计链外，`digest_value` 还被用于“源事实”的完整性保障。`SourceFact` 在入库前计算 `payload_hash = digest_value(&fact.payload)`，并在 `validate_fact` 中再次校验 `payload_hash` 是否与当前 `payload` 一致——一旦上游篡改载荷，就会报 `PayloadHashMismatch`。此外，测试 `payload_hash_must_match_the_payload`、`payload_hash_is_key_order_independent` 与 `payload_hash_rejects_floating_point_values` 覆盖了关键场景。

```mermaid
classDiagram
    class AuditRecord {
        +Uuid id
        +Uuid tenant_id
        +i64 seq
        +DateTime occurred_at
        +String actor_kind
        +Uuid actor_id
        +String action
        +String category
        +Option~String~ object_type
        +Option~Uuid~ object_id
        +Option~Uuid~ request_id
        +Option~Uuid~ correlation_id
        +Value payload
        +String prev_hash
        +String record_hash
        +canonical_form() Result~String,CanonicalError~
        +recompute_hash() Result~String,CanonicalError~
    }

    class ChainVerification {
        +bool valid
        +u64 checked
        +Option~i64~ broken_at_seq
        +Option~String~ reason
    }

    class Signature {
        +Uuid signer_actor_id
        +str signer_kind
        +SigningMeaning signing_meaning
        +i64 object_version
        +String record_digest
        +human(signer_actor_id, meaning, version, digest) Signature
    }

    class SourceFact {
        +String source_system
        +String source_record_id
        +Option~String~ source_version
        +String site_id
        +DateTime occurred_at
        +DateTime ingested_at
        +String unit
        +Option~i64~ quantity
        +Value payload
        +String payload_hash
        +String sync_run_id
    }

    AuditRecord --> "校验" ChainVerification : "verify_chain"
    SourceFact ..> "计算摘要" Signature : "payload_hash ↔ record_digest"
```

**图示来源**
- [crates/qms-kernel/src/audit.rs:30-130](file://crates/qms-kernel/src/audit.rs#L30-L130)
- [crates/qms-kernel/src/signature.rs:40-68](file://crates/qms-kernel/src/signature.rs#L40-L68)
- [crates/qms-kernel/src/source.rs:16-50](file://crates/qms-kernel/src/source.rs#L16-L50)

### 端到端示例：从事件到审计链校验通过

下面的序列图描述了“构造一条事件 → 规范化 → 计算摘要 → 写入审计 → 链式校验通过”的完整流程，对应 `build_chain` 辅助函数与 `verify_chain` 的行为。

```mermaid
sequenceDiagram
    participant Builder as "构建器 build_chain"
    participant Record as "AuditRecord::new"
    participant Canon as "canonicalize"
    participant Chain as "链条累积 prev_hash"

    Builder->>Chain: prev = genesis_hash(tenant_id)
    loop seq = 1 .. n
        Builder->>Record: new(seq, at(seq), "HUMAN", ACTOR, "ACTION_n", ...)
        Record->>Record: truncate_to_micros(occurred_at)
        Record->>Canon: canonical_form() → json(13 fields)
        Canon-->>Record: 规范化字符串
        Record->>Record: recompute_hash() = SM3(prev || canonical)
        Record-->>Builder: record.record_hash
        Builder->>Chain: prev = record.record_hash
    end
    Builder-->>Verifier: Vec<AuditRecord>
```

**图示来源**
- [crates/qms-kernel/tests/audit_chain.rs:24-47](file://crates/qms-kernel/tests/audit_chain.rs#L24-L47)
- [crates/qms-kernel/src/audit.rs:76-130](file://crates/qms-kernel/src/audit.rs#L76-L130)

对应的校验侧流程（来自 `in tact_chain_verifies` 等测试）可概括为：

| 步骤 | 操作 | 期望 |
| --- | --- | --- |
| 1 | 调用 `verify_chain(TENANT_A, chain)` | `valid == true` |
| 2 | 检查 `checked == n` | 所有记录均被核验 |
| 3 | 检查 `broken_at_seq.is_none()` | 无断点 |

**本节来源**
- [crates/qms-kernel/tests/audit_chain.rs:47-131](file://crates/qms-kernel/tests/audit_chain.rs#L47-L131)

### 攻击面与检测用例

测试套件覆盖了若干典型的篡改手段及相应检测结果：

| 篡改方式 | 触发位置 | `broken_at_seq` | 原因说明 |
| --- | --- | --- | --- |
| 用另一租户的链 | `chain_of_another_tenant_does_not_verify` | 1 | 创世哈希不一致 |
| 修改 payload | `modifying_a_payload_is_detected` | 3 | 第 2 项内容变更影响第 3 项 |
| 修改 action | `modifying_an_action_is_detected` | 2 | 第 1 项内容变更影响第 2 项 |
| 删除中间记录 | `deleting_a_record_is_detected` | 有值 | 序列号错位 |
| 重排记录顺序 | `reordering_records_is_detected` | 有值 | 序列号错位 |
| 只重算单条 hash 不重新链接 | `recomputing_a_single_record_hash_without_relinking_is_detected` | 3 | 下游链接断裂 |

这些用例直观地说明了：**只有沿链重新计算才能“修补”哈希，单独修改某条无法通过后续节点的 `prev_hash` 检查**。

**本节来源**
- [crates/qms-kernel/tests/audit_chain.rs:47-131](file://crates/qms-kernel/tests/audit_chain.rs#L47-L131)

## 依赖关系分析

```mermaid
graph LR
    canonical["canonical.rs"] --> api_lib["lib.rs 公开导出"]
    api_lib --> source_mod["source.rs"]
    api_lib --> audit_mod["audit.rs"]
    canonical --> audit_mod
    audit_mod --> api_audit["routes/audit.rs"]
    api_lib --> api_events["routes/events.rs"]
    source_mod --> api_events
    api_audit --> test_audit["tests/audit_chain.rs"]
    api_events --> test_source["tests/source_corrections.rs"]
```

**图示来源**
- [crates/qms-kernel/src/lib.rs:30-45](file://crates/qms-kernel/src/lib.rs#L30-L45)
- [crates/qms-kernel/src/canonical.rs:1-142](file://crates/qms-kernel/src/canonical.rs#L1-L142)
- [crates/qms-api/src/routes/audit.rs:1-200](file://crates/qms-api/src/routes/audit.rs#L1-L200)

**本节来源**
- [crates/qms-kernel/src/lib.rs:30-45](file://crates/qms-kernel/src/lib.rs#L30-L45)

## 性能考量

1. **时间与空间复杂度**
   - `canonicalize` 为 **O(n)**，n 为 JSON 节点数；每次递归只做常数次字符串追加。
   - `digest_value` 额外进行一次 `Sm3` 计算，时间仍为 O(n)。
   - `to_hex` 预先分配 `bytes.len() * 2` 容量，避免多次扩容。
   - `verify_chain` 对每条记录调用一次 `recompute_hash()` → `canonicalize` → `sm3_hex`，整体为 **O(total_nodes)**。

2. **内存特征**
   - `canonicalize` 内部使用单个 `String` 缓冲区进行原地拼接，峰值内存与最终字符串长度成正比。
   - 大批量校验时，建议分批读取链记录以避免一次性加载过多行。

3. **批量处理注意事项**
   - **序列化开销**：`canonical_form` 会把整条记录（含 `payload`）转为 JSON，payload 体积大时会显著拉高延迟。应避免在高频路径上反复对超大 payload 做哈希。
   - **幂等性**：同一批数据重复调用 `verify_chain` 会得到确定结果，可结合缓存 `checked` 计数做增量校验。
   - **事务边界**：链读取与校验位于独立事务中（`begin_tenant` + `load_chain`），读一致性由数据库提供。
   - **SM3 向量复用**：`sm3_hex` 每次新建 `Sm3` 摘要器；对大量短输入，可考虑复用或批量合并以提升吞吐（需业务自行权衡实现复杂性）。

4. **前端同步自测**
   - `scripts/demo-sm3.mjs` 提供了纯 JS 的 SM3 实现，可用于跨语言一致性回归，但其实现未做批量优化，不适合在生产环境对海量数据进行哈希计算。

[本节为通用性能指导，无需特定源码引用]

## 故障排查指南

| 症状 | 可能原因 | 排查方向 |
| --- | --- | --- |
| `FloatNotSupported { path }` | payload 中出现浮点数 | 上游应传输整数或字符串化金额/数量；参考 `FloatNotSupported` 报错路径 |
| `UnsupportedNumber { path }` | 使用了超出 i64/u64 的数值类型 | 确认字段类型是否属于支持的整数范围 |
| `prev_hash does not match the preceding record` | 记录顺序错乱、删除或伪造插入 | 检查 `seq` 是否严格递增、记录是否被移除 |
| `record_hash does not match the record content` | 内容被改写但未更新 `record_hash` | 确认记录写入后未被手动修改 |
| `record could not be canonicalised` | payload 含非法数字/浮点 | 查看 `BrokenAtSeq` 定位具体字段 |
| `PayloadHashMismatch` | 源事实载荷与上报的 `payload_hash` 不一致 | 比较 `payload` 原文与校验时的 `digest_value` |
| 跨端 SM3 结果不一致 | 十六进制大小写或字节编码差异 | 对照 `sm3_matches_the_published_test_vector` 测试向量 |

**本节来源**
- [crates/qms-kernel/src/audit.rs:132-182](file://crates/qms-kernel/src/audit.rs#L132-L182)
- [crates/qms-kernel/src/canonical.rs:12-43](file://crates/qms-kernel/src/canonical.rs#L12-L43)
- [crates/qms-kernel/tests/source_corrections.rs:100-140](file://crates/qms-kernel/tests/source_corrections.rs#L100-L140)

## 结论

OMNI-QMS 的校验与哈希机制围绕三个简洁原语构建：`canonicalize` 保证**跨端一致的字节表示**，`digest_value` 把它变成**固定长度的十六进制摘要**，`sm3_hex` 提供**国密 SM3 的单步实现**。审计记录通过 `prev_hash + canonical_form` 的拼接哈希把每条记录钉到前一条之上，从而形成从租户专属创世哈希出发的单向链；`verify_chain` 按序校验三件事——序列连续、前向链接、内容自证。签名则与这条链正交，它声明“人类在某个对象版本上的意思表示”，并通过 `record_digest` 锚定该快照的哈希。

需要特别强调的是，系统在 `AUDIT_LIMITATION_NOTE` 中明确声明：SM3 链只能检测到**已记录条目的未同步变更**，不能证明源事实的真实性，也无法抵御拥有特权的整体链重写攻击——除非链被外部锚定。这一透明声明本身就是质量体系的重要组成部分。

## 附录

### API 端点一览（与本章相关）

| 端点 | 方法 | 说明 |
| --- | --- | --- |
| `/api/v1/audit` | GET | 查询最近审计条目（默认 200 条，上限 5000） |
| `/api/v1/audit/verify` | GET | 执行整链校验并返回 `valid`、`checked`、`broken_at_seq`、`reason`、`limitation`、`tenant_id` |
| `/api/v1/auto-oq/run` | GET | 确定性自测：状态机确定性 + 审计链自愈能力探针 |

**本节来源**
- [crates/qms-api/src/routes/audit.rs:75-140](file://crates/qms-api/src/routes/audit.rs#L75-L140)

### 关键测试用例索引

| 测试名 | 覆盖场景 |
| --- | --- |
| `genesis_hash_is_tenant_specific` | 创世哈希租户隔离与 64 字符长度 |
| `in tact_chain_verifies` | 完整链校验成功 |
| `chain_of_another_tenant_does_not_verify` | 租户边界 |
| `modifying_a_payload_is_detected` | payload 篡改 |
| `modifying_an_action_is_detected` | action 篡改 |
| `deleting_a_record_is_detected` | 删除记录 |
| `reordering_records_is_detected` | 重排记录 |
| `recomputing_a_single_record_hash_without_relinking_is_detected` | 局部重算失效 |
| `empty_chain_is_valid` | 空链合法 |
| `limitation_note_is_explicit_about_what_sm3_does_not_prove` | 局限性文案覆盖 |
| `payload_hash_is_key_order_independent` | 键顺序无关性 |
| `payload_hash_rejects_floating_point_values` | 浮点拒绝 |
| `sm3_is_the_digest_algorithm` | SM3 测试向量 |

**本节来源**
- [crates/qms-kernel/tests/audit_chain.rs:47-131](file://crates/qms-kernel/tests/audit_chain.rs#L47-L131)
- [crates/qms-kernel/tests/source_corrections.rs:200-255](file://crates/qms-kernel/tests/source_corrections.rs#L200-L255)