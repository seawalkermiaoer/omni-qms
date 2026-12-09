# 审计、Auto-OQ 与导出 API 文档

<cite>
**本文档引用的文件**   
- [audit.rs](file://crates/qms-api/src/routes/audit.rs)
- [exports.rs](file://crates/qms-api/src/routes/exports.rs)
- [attachments.rs](file://crates/qms-api/src/routes/attachments.rs)
- [mod.rs](file://crates/qms-api/src/routes/mod.rs)
- [db.rs](file://crates/qms-api/src/db.rs)
- [audit.rs (kernel)](file://crates/qms-kernel/src/audit.rs)
- [attachment.rs (kernel)](file://crates/qms-kernel/src/attachment.rs)
- [storage.rs](file://crates/qms-api/src/storage.rs)
- [main.tsx](file://apps/web/src/main.tsx)
- [audit-and-oq.spec.ts](file://apps/web/e2e/audit-and-oq.spec.ts)
- [exports.spec.ts](file://apps/web/e2e/exports.spec.ts)
- [attachments.spec.ts](file://apps/web/e2e/attachments.spec.ts)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [端点详细解析](#端点详细解析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介

本仓库实现了一个面向医药质量体系的 REST API，其中三个接口族构成"记录可验证、可携带、可自动验收"的完整闭环：

- **审计链（Audit Chain）**：通过 `GET /api/v1/audit` 列出追加式（append-only）审计记录；通过 `GET /api/v1/audit/verify` 校验 SM3 哈希链完整性。
- **自动化符合性验证（Auto-OQ）**：通过 `GET /api/v1/auto-oq/run` 在系统侧执行确定性自检并返回证据报告，但明确声明其不替代客户的真实数据验收签认。
- **记录导出（Exports）**：通过 `GET /api/v1/exports` 按类型导出租户内数据；附件型导出会自动取回字节体并附加内容摘要校验结果。

所有接口的访问均经过认证、身份（人类或智能体）、门限等级（G1/G2/G3）以及对象级别权限校验；每一次拒绝也都会以安全审计条目留下痕迹。

**本节为概览性说明，不涉及具体源码行号，故不提供章节来源。**

## 项目结构

相关代码分布在 Rust 后端的两层中：API 路由层（`crates/qms-api`）负责 HTTP 协议处理、参数校验、鉴权与响应封装；内核层（`crates/qms-kernel`）提供与业务语义和一致性无关的可复规则（SM3 哈希、规范序列化、签名、门限授权等）。前端 E2E 用例位于 `apps/web/e2e`，用于端到端验证行为契约。

```mermaid
graph TB
    subgraph "浏览器前端"
        FE["web 应用<br/>main.tsx"]
        E2E["Playwright E2E 用例"]
    end

    subgraph "API 路由层 crates/qms-api/src/routes"
        AUDIT["audit.rs<br/>审计列表 + 验真 + Auto-OQ"]
        EXPORTS["exports.rs<br/>记录导出"]
        ATTACHMENTS["attachments.rs<br/>证据采集与读取"]
        MOD["mod.rs<br/>ReqCtx / 鉴权 / LimitQuery"]
    end

    subgraph "内核层 crates/qms-kernel/src"
        KA["audit.rs<br/>genesis_hash / verify_chain"]
        KATT["attachment.rs<br/>MAX_ATTACHMENT_BYTES"]
    end

    subgraph "基础设施"
        DB["db.rs<br/>begin_tenant / append_audit / load_chain"]
        STORE["storage.rs<br/>ObjectStore get/put"]
    end

    FE -->|HTTP 请求| AUDIT
    FE -->|HTTP 请求| EXPORTS
    FE -->|HTTP 请求| ATTACHMENTS
    E2E -->|断言契约| AUDIT
    E2E -->|断言契约| EXPORTS
    E2E -->|断言契约| ATTACHMENTS
    AUDIT --> DB
    AUDIT --> KA
    EXPORTS --> DB
    EXPORTS --> STORE
    ATTACHMENTS --> DB
    ATTACHMENTS --> KATT
    ATTACHMENTS --> STORE
    MOD --> DB
```

**图表来源**
- [audit.rs:1-200](file://crates/qms-api/src/routes/audit.rs#L1-L200)
- [exports.rs:1-200](file://crates/qms-api/src/routes/exports.rs#L1-L200)
- [mod.rs:1-100](file://crates/qms-api/src/routes/mod.rs#L1-L100)
- [db.rs:1-120](file://crates/qms-api/src/db.rs#L1-L120)
- [audit.rs (kernel):1-182](file://crates/qms-kernel/src/audit.rs#L1-L182)
- [attachment.rs (kernel):1-60](file://crates/qms-kernel/src/attachment.rs#L1-L60)

**章节来源**
- [audit.rs:1-200](file://crates/qms-api/src/routes/audit.rs#L1-L200)
- [exports.rs:1-200](file://crates/qms-api/src/routes/exports.rs#L1-L200)
- [mod.rs:1-200](file://crates/qms-api/src/routes/mod.rs#L1-L200)

## 核心组件

### AuditEntry 与 SM3 哈希链

审计记录在存储层被建模为一个不可变结构，字段包含 `id`、`tenant_id`、`seq`、`occurred_at`、`actor_kind`、`actor_id`、`action`、`category`、`object_type`、`object_id`、`request_id`、`correlation_id`、`payload`、`prev_hash`、`record_hash`。每条记录的 `record_hash` 由其自身的规范化 JSON 与上一条记录的 `prev_hash` 共同决定——这正是"追加式（append-only）"语义的技术基础：任何对已落库条目的篡改都会破坏下游所有条目的哈希。

哈希计算由内核模块完成：

- `genesis_hash(tenant_id)` 生成每个租户独立的链起点哈希。
- `AuditRecord::canonical_form()` 将除 `id`、`record_hash` 之外的全部字段序列化为规范 JSON。
- `recompute_hash()` 把 `prev_hash` 与规范表单串接后求 SM3 十六进制值。
- `verify_chain(tenant_id, records)` 从 `seq=1` 起逐条校验前向链接与自校验哈希，遇到不一致立即返回带 `broken_at_seq` 与 `reason` 的结果，否则累加计数器并继续。

`append_audit` 在数据库事务内先获取一条表级 advisory lock（`pg_advisory_xact_lock`），再以当前最大 `seq` 加一作为新序号，并把上一条 `record_hash` 作为 `prev_hash` 写入。这保证了并发写者无法分叉同租户的链。

**章节来源**
- [audit.rs (kernel):20-182](file://crates/qms-kernel/src/audit.rs#L20-L182)
- [db.rs:88-120](file://crates/qms-api/src/db.rs#L88-L120)

### Auto-OQ 自检矩阵

Auto-OQ 端点内部会构造一组独立于业务数据的探针（probe）与自测函数，最终汇总成一份"检查清单"。它刻意不使用本次调用所处的租户做"自身链已通过"的作弊判断，而是先用一个临时租户构造两条审计记录，分别让 `verify_chain` 返回"完整"与"篡改检出"，以此证明链检测逻辑本身有效。

**章节来源**
- [audit.rs:120-270](file://crates/qms-api/src/routes/audit.rs#L120-L270)

### 导出策略

导出遵循三条硬性约束：只允许显式白名单中的对象类型；必须是人类身份（`IdentityKind::Human`）才能发起；无论导出成功还是被拒，都写入审计条目。附件型导出还会额外触发内容取回与摘要复核，只要有一张附件缺失或摘要不符就整体拒绝。

**章节来源**
- [exports.rs:1-200](file://crates/qms-api/src/routes/exports.rs#L1-L200)

## 架构总览

下面的时序图展示了从浏览器调用到数据库持久化的完整路径，涵盖审计列表、验真与附件导出三条关键流。

```mermaid
sequenceDiagram
    participant Client as "调用方（客户端）"
    participant Auth as "认证中间件"
    participant Route as "路由处理器<br/>routes/audit.rs, exports.rs"
    participant Gate as "授权门限<br/>gate::authorize"
    participant DB as "PostgreSQL"
    participant Store as "对象存储<br/>ObjectStore"

    Note over Client,Route: GET /api/v1/audit?limit=N
    Client->>Auth: 携带认证令牌
    Auth-->>Client: 失败则 401 UNAUTHENTICATED
    Client->>Route: 进入 list_audit
    Route->>DB: begin_tenant + LIMIT SQL
    DB-->>Route: rows
    Route-->>Client: { items, total }

    Note over Client,Route: GET /api/v1/audit/verify
    Client->>Route: 进入 verify_audit
    Route->>DB: load_chain(tenant_id)
    DB-->>Route: AuditRecord[]
    Route->>Route: verify_chain(genesis_hash, records)
    Route-->>Client: { valid, checked, broken_at_seq, reason, limitation }

    Note over Client,Route: GET /api/v1/exports?object_type=ATTACHMENT&limit=N
    Client->>Route: 进入 export_records
    Route->>Gate: authorize(Read, object_type)
    Gate-->>Client: 非 Human 则 403 EXPORT_HUMAN_ONLY
    Route->>DB: 查询附件行
    Route->>Store: get(tenant_id, content_hash)
    Store-->>Route: bytes
    Route->>Route: verify_content(bytes, hash)
    Route-->>Client: { items[].content_base64, verified }
```

**图表来源**
- [audit.rs:60-120](file://crates/qms-api/src/routes/audit.rs#L60-L120)
- [exports.rs:130-246](file://crates/qms-api/src/routes/exports.rs#L130-L246)
- [db.rs:20-60](file://crates/qms-api/src/db.rs#L20-L60)
- [storage.rs:17-64](file://crates/qms-api/src/storage.rs#L17-L64)

## 端点详细解析

### `GET /api/v1/audit`

列出当前租户下的审计记录，默认 200 条、上限 5000 条，按 `seq` 降序返回。

| 项目 | 说明 |
| --- | --- |
| 方法 | `GET` |
| 路径 | `/api/v1/audit` |
| 认证 | 必需 |
| 鉴权 | 仅需要 `ReqCtx`，不做对象级授权 |
| 查询参数 | `limit: i64`，可选。未提供时默认为 200，超过 5000 会被收敛到 5000 |

#### 请求示例

```text
GET /api/v1/audit?limit=100
Host: api.example.com
Authorization: Bearer <token>
```

#### 响应体 schema

`200 OK`

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `items` | `AuditEntry[]` | 审计记录数组 |
| `total` | `integer` | 实际返回的记录数 |

`AuditEntry` 各字段：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | `string(UUID)` | 记录唯一标识 |
| `tenant_id` | `string(UUID)` | 所属租户 |
| `seq` | `integer` | 链内递增序号 |
| `occurred_at` | `string(RFC 3339)` | 发生时间（微秒精度） |
| `actor_kind` | `string` | 行为主体类型 |
| `actor_id` | `string(UUID)` | 行为主体 ID |
| `action` | `string` | 动作编码 |
| `category` | `string` | 类别编码 |
| `object_type` | `string\|null` | 关联对象类型 |
| `object_id` | `string\|null` | 关联对象 ID |
| `request_id` | `string\|null` | 链路追踪 ID |
| `correlation_id` | `string\|null` | 关联请求 ID |
| `payload` | `object` | 业务负载 |
| `prev_hash` | `string(SM3 hex)` | 前一条记录的哈希 |
| `record_hash` | `string(SM3 hex)` | 本记录的自校验哈希 |

#### 错误码

| 状态码 | 错误码 | 含义 |
| --- | --- | --- |
| `401` | `UNAUTHENTICATED` | 未携带或无效认证信息 |

#### curl 示例

```bash
curl -i "https://api.example.com/api/v1/audit?limit=50" \
  -H "Authorization: Bearer YOUR_TOKEN"
```

**章节来源**
- [audit.rs:60-110](file://crates/qms-api/src/routes/audit.rs#L60-L110)
- [mod.rs:420-445](file://crates/qms-api/src/routes/mod.rs#L420-L445)

---

### `GET /api/v1/audit/verify`

校验当前租户的审计链是否完整。调用前需先取得该租户的全部记录（通常由服务端内部的 `load_chain` 完成，按 `seq` 升序传入），再交给 `verify_chain`。

#### 请求示例

```text
GET /api/v1/audit/verify
Host: api.example.com
Authorization: Bearer <token>
```

#### 响应体 schema

`200 OK`

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `valid` | `boolean` | 整条链是否完整 |
| `checked` | `integer` | 已核验的记录条数 |
| `broken_at_seq` | `integer\|null` | 若断裂，第一条出现问题的 `seq` |
| `reason` | `string\|null` | 断裂原因文本 |
| `limitation` | `string` | 链能力的能力边界说明（`AUDIT_LIMITATION_NOTE`） |
| `tenant_id` | `string(UUID)` | 本次核验的租户 |

#### 错误码

| 状态码 | 错误码 | 含义 |
| --- | --- | --- |
| `401` | `UNAUTHENTICATED` | 未携带或无效认证信息 |

#### curl 示例

```bash
curl -i "https://api.example.com/api/v1/audit/verify" \
  -H "Authorization: Bearer YOUR_TOKEN"
```

#### 校验算法流程图

```mermaid
flowchart TD
    Start(["verify_chain 入口"]) --> Init["expected_prev = genesis_hash(tenant_id)<br/>checked = 0"]
    Init --> Loop{"还有下一条记录?"}
    Loop -->|否| Ok(["返回 { valid=true, checked, ... }"])
    Loop -->|是| SeqCheck{"record.seq 等于期望 seq ?"}
    SeqCheck -->|否| BrokenSeq["设置 broken_at_seq = record.seq<br/>reason = 'expected sequence ...'"]
    SeqCheck -->|是| PrevCheck{"record.prev_hash 等于 expected_prev ?"}
    PrevCheck -->|否| BrokenPrev["设置 broken_at_seq = record.seq<br/>reason = 'prev_hash does not match'"]
    PrevCheck -->|是| Recompute["record.recompute_hash()"]
    Recompute --> HashOk{"自研哈希相等?"}
    HashOk -->|否| BrokenHash["reason = 'record_hash does not match'"]
    HashOk -->|是| Advance["expected_prev = record.record_hash<br/>checked += 1"]
    BrokenSeq --> Break(["返回不完整结果"])
    BrokenPrev --> Break
    BrokenHash --> Break
    Advance --> Loop
    Ok --> End(["结束"])
    Break --> End
```

**图表来源**
- [audit.rs (kernel):140-182](file://crates/qms-kernel/src/audit.rs#L140-L182)

**章节来源**
- [audit.rs:112-145](file://crates/qms-api/src/routes/audit.rs#L112-L145)
- [audit.rs (kernel):120-182](file://crates/qms-kernel/src/audit.rs#L120-L182)

---

### `GET /api/v1/auto-oq/run`

运行一套确定性的自检，产出证据报告。该端点的返回值是一个"测试证据包"，并包含明确的免责声明。

| 项目 | 说明 |
| --- | --- |
| 方法 | `GET` |
| 路径 | `/api/v1/auto-oq/run` |
| 认证 | 必需 |
| 鉴权 | 不需要对象级授权，但需要一个有效的租户上下文 |

#### 内置检查项

| 检查编号 | 名称 | 含义 |
| --- | --- | --- |
| — | `KERNEL_FSM_DETERMINISM` | 相同输入下有限状态机迁移结果一致 |
| — | `KERNEL_AUDIT_CHAIN_SELF_TEST` | 完整的探测链可通过验真，篡改后的链在对应 `seq` 被检出 |
| — | `KERNEL_RECALL_BALANCE_FORMULA` | 召回平衡公式成立，无法解释的差异被拒绝 |
| — | `DATABASE_RLS_POLICIES_PRESENT` | 数据库中存在 RLS 策略表与策略条目 |
| — | `TENANT_AUDIT_CHAIN_VERIFIED` | 调用租户自身的审计链完整 |

此外还会输出黄金闭环（Golden Loop A—F），用于展示六步技术检验与对应的现场测量值。

#### 响应体 schema

`200 OK`

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `disclaimer` | `string` | Auto-OQ 证据边界声明 |
| `generated_at` | `string(RFC 3339)` | 报告生成时间 |
| `tenant_id` | `string(UUID)` | 本次运行的租户 |
| `checks` | `check[]` | 检查清单，每项含 `id`、`result`、`detail` |
| `passed` | `integer` | 通过的检查数 |
| `total` | `integer` | 检查总数 |
| `golden_loop` | `step[]` | 黄金闭环步骤 A—F |
| `golden_loop_passed` | `integer` | 黄金闭环通过数 |
| `golden_loop_total` | `integer` | 黄金闭环总数 |
| `golden_loop_note` | `string` | 技术证据不替代客户第 9 部分五条验收门的声明 |
| `substitutes_for_customer_acceptance` | `boolean` | 固定为 `false` |
| `limitation` | `string` | 审计链能力边界说明 |

每个 `check`：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | `string` | 检查编号 |
| `result` | `string` | `"PASS"` 或 `"FAIL"` |
| `detail` | `string` | 该检查产出的证据描述 |

每个 `golden_loop` 项：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `step` | `string` | `"A"` … `"F"` |
| `name` | `string` | 可读名称 |
| `self_test` | `string` | 确定性自测的预期语义 |
| `self_test_passed` | `boolean` | 自测是否通过 |
| `measurements` | `object` | 针对本租户的现场测量值 |
| `result` | `string` | `"PASS"` 或 `"FAIL"` |

#### 错误码

| 状态码 | 错误码 | 含义 |
| --- | --- | --- |
| `401` | `UNAUTHENTICATED` | 未携带或无效认证信息 |
| `500` | `internal`（内部） | 探针记录构造、摘要计算或内部探测出错 |

#### curl 示例

```bash
curl -i "https://api.example.com/api/v1/auto-oq/run" \
  -H "Authorization: Bearer YOUR_TOKEN"
```

#### Auto-OQ 主控制流程

```mermaid
flowchart TD
    Entry(["auto_oq 入口"]) --> FSM["KERNEL_FSM_DETERMINISM<br/>两次 open→investigation 迁移"]
    FSM --> ChainProbe["KERNEL_AUDIT_CHAIN_SELF_TEST<br/>在临时租户构建完整与篡改两条链"]
    ChainProbe --> Recall["KERNEL_RECALL_BALANCE_FORMULA<br/>平衡公式与异常差异"]
    Recall --> RLS["DATABASE_RLS_POLICIES_PRESENT<br/>RLS 表与策略计数"]
    RLS --> TenantChain["TENANT_AUDIT_CHAIN_VERIFIED<br/>本租户链验真"]
    TenantChain --> Golden["golden_loop A—F<br/>引用拒收 / 幂等 / G3 拒绝 / 人签 / 篡改 / 报告"]
    Golden --> Merge["合并 checks 与 golden_loop 计数"]
    Merge --> Body["组装 disclaimer / generated_at / tenant_id"]
    Body --> Done(["返回 200 报告"])
```

**图表来源**
- [audit.rs:147-270](file://crates/qms-api/src/routes/audit.rs#L147-L270)
- [audit.rs:430-568](file://crates/qms-api/src/routes/audit.rs#L430-L568)

**章节来源**
- [audit.rs:120-270](file://crates/qms-api/src/routes/audit.rs#L120-L270)
- [audit.rs:430-568](file://crates/qms-api/src/routes/audit.rs#L430-L568)
- [audit-and-oq.spec.ts:1-70](file://apps/web/e2e/audit-and-oq.spec.ts#L1-L70)

---

### `GET /api/v1/exports`

按对象类型导出租户内的业务记录。导出不是跨租户的操作，也不会泄露其他租户的数据；Row Level Security 已经保证这一隔离。

| 项目 | 说明 |
| --- | --- |
| 方法 | `GET` |
| 路径 | `/api/v1/exports` |
| 认证 | 必需 |
| 鉴权 | 需要 `Action::Read` 并对 `object_type` 做对象级授权 |
| 人类独占 | 是。`AGENT_TOKEN`、`SOURCE_TOKEN` 一律返回 `403` |

#### 查询参数

| 参数 | 类型 | 必填 | 默认值 | 取值范围 | 说明 |
| --- | --- | --- | --- | --- | --- |
| `object_type` | `string` | 是 | — | `QUALITY_EVENT`、`SOURCE_RECORD`、`OBJECT_RECORD`、`ATTACHMENT` | 要导出的记录家族 |
| `limit` | `i64` | 否 | 200 | 1 .. 5000 | 最大返回条数；实际查询会再多取一行以便判断是否截断 |

#### 支持的导出类型与 SQL 投影

| `object_type` | 导出字段 |
| --- | --- |
| `QUALITY_EVENT` | `id`、`tenant_id`、`event_no`、`title`、`description`、`severity`、`status`、`origin`、`site_id`、`trait_ref`、`trait_payload`、`rule_id`、`citations`、`source_refs`、`created_by_actor_id`、`created_by_kind`、`version`、`closed_at`、`created_at`、`updated_at` |
| `SOURCE_RECORD` | `id`、`tenant_id`、`source_system`、`source_record_id`、`current_version`、`site_id`、`object_type`、`object_id`、`latest_payload_hash`、`created_at`、`updated_at` |
| `OBJECT_RECORD` | `id`、`tenant_id`、`object_type`、`status`、`version`、`payload`、`linked_refs`、`source_system`、`source_record_ref`、`created_by_actor_id`、`created_by_kind`、`created_at`、`updated_at` |
| `ATTACHMENT` | `id`、`tenant_id`、`object_type`、`object_id`、`kind`、`file_name`、`content_type`、`size_bytes`、`content_hash`、`captured_by_actor_id`、`captured_at` |

#### 附件导出的内容回填

当 `object_type=ATTACHMENT` 时，处理器会从对象存储逐条取回字节体，并用 `verify_content` 比对 `content_hash`。通过后向该行追加两个字段：`content_base64`（Base64 正文）与 `verified=true`。如果任意一条附件不存在或摘要不符，**整个导出被整体拒绝**，不会退化为"部分可用"的文件包。

#### 请求示例

```text
GET /api/v1/exports?object_type=SOURCE_RECORD&limit=5000
Host: api.example.com
Authorization: Bearer YOUR_TOKEN
```

#### 响应体 schema

`200 OK`

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `export_id` | `string(UUID)` | 本次导出标识，同时作为审计载荷 |
| `object_type` | `string` | 导出的对象类型 |
| `exported_at` | `string(RFC 3339)` | 导出时间 |
| `record_count` | `integer` | 返回条数（已截断到 limit） |
| `truncated` | `boolean` | 是否因超出 limit 而被截断 |
| `items` | `object[]` | 导出的记录数组 |

对 `ATTACHMENT` 类型，`items[i]` 还会多出：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `content_base64` | `string` | Base64 化的原始字节 |
| `verified` | `boolean` | 摘要校验结果 |

`201` 或 `200` 之外还可能附带一条 `EXPORT_CREATED` 审计条目，其 `payload.export_id` 与响应中的 `export_id` 一致。

#### 错误码

| 状态码 | 错误码 | 含义 |
| --- | --- | --- |
| `400` | `INVALID_JSON` | 请求体非法 JSON |
| `401` | `UNAUTHENTICATED` | 未认证 |
| `403` | `EXPORT_HUMAN_ONLY` | 非人类身份（Agent / Source）不允许导出数据 |
| `403` | `SECURITY_EXPORT_REJECTED` | 拒绝出口留痕（审计动作名） |
| `404` | `ATTACHMENT_OBJECT_NOT_FOUND` | 附件关联的对象在当前租户不存在 |
| `422` | `EXPORT_OBJECT_TYPE_UNSUPPORTED` | 不在白名单的对象类型 |
| `409` | `EXPORT_ATTACHMENT_CONTENT_UNAVAILABLE` | 附件内容缺失或摘要不符导致整体拒绝 |

#### curl 示例

```bash
curl -i "https://api.example.com/api/v1/exports?object_type=QUALITY_EVENT&limit=5000" \
  -H "Authorization: Bearer YOUR_TOKEN"

curl -i "https://api.example.com/api/v1/exports?object_type=ATTACHMENT&limit=5000" \
  -H "Authorization: Bearer YOUR_TOKEN"
```

#### 导出决策流程图

```mermaid
flowchart TD
    Entry(["export_records 入口"]) --> TypeOK{"object_type 已提供?"}
    TypeOK -->|否| ErrRequired["validation 报错"]
    TypeOK -->|是| Limit["limit 缺省 200，钳制到 1..5000"]
    Limit --> Supported{"在白名单内?"}
    Supported -->|否| Unsupported["422 EXPORT_OBJECT_TYPE_UNSUPPORTED"]
    Supported -->|是| Human{"human_only 且身份不是 Human ?"}
    Human -->|是| SecRej["security_audit + 403 EXPORT_HUMAN_ONLY"]
    Human -->|否| Authorize["对象级 Read 授权"]
    Authorize --> Query["查询 limit+1 行"]
    Query --> IsAtt{"object_type == ATTACHMENT?"}
    IsAtt -->|是| Evidence["逐条 ObjectStore.get + verify_content"]
    IsAtt -->|否| Truncate
    Evidence --> AttachOk{"全部附件可用?"}
    AttachOk -->|否| Conflict["409 EXPORT_ATTACHMENT_CONTENT_UNAVAILABLE"]
    AttachOk -->|是| AppendAudit["append_audit(EXPORT_CREATED)"]
    Truncate --> AppendAudit
    AppendAudit --> Ok(["200 导出报告"])
```

**图表来源**
- [exports.rs:1-246](file://crates/qms-api/src/routes/exports.rs#L1-L246)

**章节来源**
- [exports.rs:1-246](file://crates/qms-api/src/routes/exports.rs#L1-L246)
- [exports.spec.ts:1-149](file://apps/web/e2e/exports.spec.ts#L1-L149)

---

### `GET /api/v1/attachments/{id}/content`

下载指定附件的原始字节体，并在响应中标识摘要校验结果。这是证据"取回即复核"的关键保障：服务端每次读取都会重新计算并对比 `content_hash`。

| 项目 | 说明 |
| --- | --- |
| 方法 | `GET` |
| 路径 | `/api/v1/attachments/{id}/content` |
| 路径参数 | `id: UUID` —— 要下载的附件行 ID |
| 认证 | 必需 |
| 鉴权 | 对象存在性校验走 Row Level Security，跨租户直接视为"不存在" |

#### 路径参数

| 参数 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `id` | `string(UUID)` | 是 | 附件记录 ID |

#### 请求示例

```text
GET /api/v1/attachments/<attachment-id>/content
Host: api.example.com
Authorization: Bearer YOUR_TOKEN
```

#### 响应体 schema

`200 OK`

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `content_base64` | `string` | Base64 编码的原始字节 |
| `content_hash` | `string(SM3 hex)` | 内容的 SM3 摘要，与附件行一致 |
| `verified` | `boolean` | 读取时的摘要校验结果 |

#### 错误码

| 状态码 | 错误码 | 含义 |
| --- | --- | --- |
| `401` | `UNAUTHENTICATED` | 未认证 |
| `403` | 由 `Denial` 映射 | 无权读取该对象 |
| `404` | `ATTACHMENT_OBJECT_NOT_FOUND` | 附件所属对象在当前租户不存在 |
| `500` | `INTERNAL_SERVER_ERROR` | 附件内容与记录的摘要不匹配（`AttachmentError::HashMismatch`） |

#### curl 示例

```bash
curl -i --output attachment.png \
  "https://api.example.com/api/v1/attachments/<attachment-id>/content" \
  -H "Authorization: Bearer YOUR_TOKEN"
```

**章节来源**
- [attachments.rs:1-200](file://crates/qms-api/src/routes/attachments.rs#L1-L200)
- [attachments.spec.ts:1-80](file://apps/web/e2e/attachments.spec.ts#L1-L80)

---

### `POST /api/v1/attachments`

为证据创建附件记录，同时将原始字节写入内容寻址的对象存储。

| 项目 | 说明 |
| --- | --- |
| 方法 | `POST` |
| 路径 | `/api/v1/attachments` |
| 认证 | 必需 |
| 鉴权 | 需要 `Action::WriteRecord` 并对 `object_type`、`object_id` 授权 |
| 主体限制 | 必须由人类身份或基于人类委托的智能体完成 |

#### 请求体 schema

| 字段 | 类型 | 必填 | 说明 |
| --- | --- | --- | --- |
| `object_type` | `string` | 是 | 目标对象类型（`SOURCE_RECORD`、`QUALITY_EVENT`、`CONTAINMENT_ACTION`、`RECALL`、`OBJECT_RECORD`） |
| `object_id` | `string(UUID)` | 是 | 目标对象 ID |
| `kind` | `string` | 是 | 证据种类：`IMAGE`、`VIDEO`、`DOCUMENT`、`OTHER` |
| `file_name` | `string` | 是 | 文件名 |
| `content_type` | `string` | 是 | MIME 类型 |
| `content_base64` | `string` | 是 | Base64 编码的原始字节 |

#### 大小限制

原始附件的最大接受大小为 `4 MiB`（`MAX_ATTACHMENT_BYTES`）。由于传输层以 Base64 形式嵌入 JSON，而请求中间件已将请求体上限设置为 8 MiB，因此 4 MiB 的原始数据处于安全区间之内。超出时返回：

| 状态码 | 错误码 | 含义 |
| --- | --- | --- |
| `422` | `ATTACHMENT_CONTENT_INVALID` | `content_base64` 不是合法 Base64 |
| `413` | `ATTACHMENT_TOO_LARGE`（来自 `AttachmentError::TooLarge`） | 超过 `max_bytes`，详情含 `size_bytes` 与 `max_bytes` |
| `422` | `ATTACHMENT_OBJECT_TYPE_UNSUPPORTED` | 不在允许的 5 种对象类型之中 |
| `403` | `ATTACHMENT_HUMAN_ONLY` | 系统身份（Connector）不得取证 |
| `404` | `ATTACHMENT_OBJECT_NOT_FOUND` | 目标对象在当前租户不存在 |

#### 响应体 schema

`201 Created`

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | `string(UUID)` | 附件记录 ID |
| `tenant_id` | `string(UUID)` | 所属租户 |
| `object_type` | `string` | 所属对象类型 |
| `object_id` | `string(UUID)` | 所属对象 ID |
| `kind` | `string` | 证据种类 |
| `file_name` | `string` | 文件名 |
| `content_type` | `string` | MIME 类型 |
| `size_bytes` | `integer` | 原始字节长度 |
| `content_hash` | `string(SM3 hex)` | 内容的 SM3 摘要 |
| `captured_by_actor_id` | `string(UUID)` | 采集者身份 |
| `captured_at` | `string(RFC 3339)` | 采集时间 |

#### curl 示例

```bash
curl -i -X POST "https://api.example.com/api/v1/attachments" \
  -H "Authorization: Bearer YOUR_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "object_type": "SOURCE_RECORD",
    "object_id": "<record-id>",
    "kind": "IMAGE",
    "file_name": "disposal-photo.png",
    "content_type": "image/png",
    "content_base64": "<base64-encoded-bytes>"
  }'
```

**章节来源**
- [attachments.rs:1-200](file://crates/qms-api/src/routes/attachments.rs#L1-L200)
- [attachment.rs (kernel):1-60](file://crates/qms-kernel/src/attachment.rs#L1-L60)
- [attachments.spec.ts:1-80](file://apps/web/e2e/attachments.spec.ts#L1-L80)

## 依赖关系分析

API 路由之间通过共享的 `ReqCtx`、`AuthorizeExt` 与 `LimitQuery` 耦合；对外部系统的依赖包括 PostgreSQL（Row Level Security 与 advisory lock）、内容寻址的对象存储，以及内核层的 SM3 哈希、规范序列化、签名与门限授权。

```mermaid
graph LR
    REQCTX["ReqCtx<br/>认证 + 请求ID + ActAs"]
    AUTHZ["AuthorizeExt<br/>Gate 授权"]
    LQ["LimitQuery<br/>limit 收敛"]
    AP["Audit 路由"]
    EX["Exports 路由"]
    AT["Attachments 路由"]
    DB["db.rs<br/>begin_tenant / append_audit / load_chain"]
    KS["Kernel audit.rs<br/>genesis_hash / verify_chain"]
    ST["ObjectStore<br/>get / put"]
    KC["Kernel attachment.rs<br/>MAX_ATTACHMENT_BYTES"]

    REQCTX --> AUTHZ
    REQCTX --> AP
    REQCTX --> EX
    REQCTX --> AT
    LQ --> AP
    LQ --> EX
    AP --> DB
    AP --> KS
    EX --> DB
    EX --> ST
    AT --> DB
    AT --> KC
    AT --> ST
```

**图表来源**
- [mod.rs:20-200](file://crates/qms-api/src/routes/mod.rs#L20-L200)
- [audit.rs:1-60](file://crates/qms-api/src/routes/audit.rs#L1-L60)
- [exports.rs:1-60](file://crates/qms-api/src/routes/exports.rs#L1-L60)
- [attachments.rs:1-60](file://crates/qms-api/src/routes/attachments.rs#L1-L60)

**章节来源**
- [mod.rs:20-200](file://crates/qms-api/src/routes/mod.rs#L20-L200)
- [db.rs:1-120](file://crates/qms-api/src/db.rs#L1-L120)
- [storage.rs:1-64](file://crates/qms-api/src/storage.rs#L1-L64)

## 性能考量

以下建议均基于代码中体现的内存与 I/O 行为，不涉及特定机器指标。

| 关注点 | 现状与建议 |
| --- | --- |
| 审计列表分页 | `?limit` 默认 200、上限 5000；生产调用应显式提供较小值以避免一次拉取全量 |
| 导出扫描 | 附件导出会逐条读对象存储并解码 Base64，`limit` 越大成本越高；建议结合业务所需的最小数量分页 |
| 链验真 | `verify_chain` 是 O(n) 线性遍历，`checked` 即为复杂度上界；大批量链校验时应注意耗时 |
| 导出截断判定 | 导出会多取一行（`limit + 1`）来检测是否被截断，属于一次额外行读取，开销可忽略 |
| Advisory Lock | 审计追加使用 `pg_advisory_xact_lock` 串行化，避免并发写者分叉同租户链 |
| 附件尺寸 | 单次上传不超过 4 MiB，请求体上限 8 MiB，避免触达传输层熔断 |
| 内存占用 | 导出返回的是完整 JSON 对象数组，`limit=5000` 时会一次性拼装大响应体；对于大规模导出建议分页或多轮获取 |
| I/O 顺序 | 附件导出按 `captured_at DESC, id DESC` 排序取回，顺序与采集时间一致 |

[本节为通用指导，不直接分析具体源码行，故不提供章节来源]

## 故障排查指南

### 常见问题与定位方式

| 现象 | 可能原因 | 定位线索 |
| --- | --- | --- |
| `401 UNAUTHENTICATED` | 未传 `Authorization` 头或令牌无效 | 检查请求头是否包含 `Bearer <token>` |
| `403 EXPORT_HUMAN_ONLY` | 使用了 Agent Token 或 Source Token | Auto-OQ 与导出接口对非 Human 身份一律拒绝 |
| `403 SECURITY_EXPORT_REJECTED` | 非人类身份的导出尝试已被记入安全审计 | 查看审计列表中 `SECURITY_EXPORT_REJECTED` 条目 |
| `409 EXPORT_ATTACHMENT_CONTENT_UNAVAILABLE` | 附件存储不存在或摘要不符 | 响应细节含 `reason`（`MISSING` 或 `DIGEST_MISMATCH`）与 `attachment_ids` |
| `422 EXPORT_OBJECT_TYPE_UNSUPPORTED` | 传入了不在白名单的对象类型 | 响应细节含 `supported` 数组 |
| `500 INTERNAL_SERVER_ERROR`（附件） | 附件内容与记录的 `content_hash` 不匹配 | 响应细节含 `expected` 与 `actual` |
| `valid=false` 且 `broken_at_seq` 有值 | 某条记录的 `prev_hash` 或 `record_hash` 与其内容不一致 | 用 `broken_at_seq` 取出该条并比对 `prev_hash`/`record_hash` |

### 审计链诊断思路

1. 调用 `GET /api/v1/audit/verify` 获取 `valid`、`broken_at_seq` 与 `reason`。
2. 若 `broken_at_seq` 为空但 `valid=false`，说明链中出现了 `seq` 不连续。
3. 若 `broken_at_seq` 不为空，调 `GET /api/v1/audit?limit=<broken_at_seq+10>` 提取该条附近记录，人工比对 `prev_hash` 与前条 `record_hash` 是否一致。
4. 注意 `limitation` 字段已明确提示：SM3 链能检测"未被同步的修改"，但不证明源头事实正确，也无法抵御特权攻击者在外部锚定缺失的情况下重写整条链。

### 导出失败排查

1. 确认调用者是人类身份（`Actor.kind == "Human"`）。
2. 确认 `object_type` 属于白名单 `QUALITY_EVENT` / `SOURCE_RECORD` / `OBJECT_RECORD` / `ATTACHMENT`。
3. 若是附件导出且返回 409，从 `attachment_ids` 中挑出失败 ID，单独用 `GET /api/v1/attachments/{id}/content` 确认是否能取回。
4. 导出成功会在审计表中新增一条 `EXPORT_CREATED`，其 `payload.export_id` 与响应一致，可用于交叉核对。

**章节来源**
- [audit.rs (kernel):20-60](file://crates/qms-kernel/src/audit.rs#L20-L60)
- [exports.rs:100-246](file://crates/qms-api/src/routes/exports.rs#L100-L246)
- [attachments.rs:60-120](file://crates/qms-api/src/routes/attachments.rs#L60-L120)

## 结论

本文档覆盖了审计链的追加式语义与 SM3 哈希推导过程、`/api/v1/audit/verify` 的完整返回结构、Auto-OQ 所触发的五类核心自检与 A—F 黄金闭环、导出的类型白名单与人类独占约束、附件导出的内容回填与大小限制，以及附件字节下载端点的校验机制。这些接口共同构成了"记录可验证、证据可携带、验收有证据"的质量体系基石；使用时请始终留意 `limitation` 与 `disclaimer` 所陈述的能力边界——自动化测试证据不能替代第五道上线签认门。

[本节为总结性内容，不直接分析具体源码行，故不提供章节来源]