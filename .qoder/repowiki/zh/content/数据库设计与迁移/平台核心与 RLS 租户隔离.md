# 平台核心与 RLS 租户隔离

<cite>
**本文引用的文件**
- [AGENTS.md](file://AGENTS.md)
- [platform_core.sql](file://migrations/20261205000001_platform_core.sql)
- [auth.rs](file://crates/qms-api/src/auth.rs)
- [middleware.rs](file://crates/qms-api/src/middleware.rs)
- [rls_isolation.rs](file://crates/qms-api/tests/rls_isolation.rs)
</cite>

## 目录
1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考虑](#性能考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：关键表、约束与索引速查](#附录关键表约束与索引速查)

## 引言
OMNI-QMS 以“质量决策与证据层”为边界，所有业务数据来自外部源系统；同时平台自身维护租户、账户、会话、受控文档、质量事件、审计记录、证据快照等基础表。为了在共享数据库中实现强隔离与审计不可变性，本设计采用 PostgreSQL Row-Level Security，并通过 `app.tenant_id` 事务级配置值完成跨租户访问控制。本文面向初学者解释概念，也为高级开发者给出迁移脚本、鉴权上下文与中间件的数据流映射及完整 DDL 片段的位置。

## 项目结构
本项目将数据库 schema 放在 `migrations` 目录中的 SQL 迁移文件里；Rust 侧的认证、鉴权与中间件位于 `crates/qms-api`；SQL 级别的行安全策略、审计不可变触发器以及辅助函数同样集中在平台核心迁移文件中；`crates/qms-api/tests` 中包含了针对 RLS 的集成测试。

```mermaid
graph TB
    subgraph "PostgreSQL 模式"
        PLATS["平台表<br/>tenants / actors / sessions"]
        CORE["租户域核心表<br/>documents / events / source records"]
        AUD["审计与证据<br/>audit_records / signatures / evidence_snapshots"]
        POL["RLS 策略<br/>tenant_isolation / tenants_tenant_isolation"]
    end

    subgraph "API 服务"
        MW["请求中间件<br/>鉴权 + 幂等性 + 身份守卫"]
        AUTH["服务端鉴权<br/>token → AuthContext"]
        DBH["DB 助手<br/>begin_tenant / append_audit"]
    end

    HTTP["HTTP 客户端"] --> MW
    MW --> AUTH
    AUTH --> DBH
    DBH --> PLATS
    DBH --> CORE
    DBH --> AUD
    POL --> CORE
    POL --> AUD
    POL --> PLATS
```

**图表来源**
- [platform_core.sql:1-566](file://migrations/20261205000001_platform_core.sql#L1-L566)
- [middleware.rs:1-534](file://crates/qms-api/src/middleware.rs#L1-L534)
- [auth.rs:1-200](file://crates/qms-api/src/auth.rs#L1-L200)

**小节来源**
- [platform_core.sql:1-566](file://migrations/20261205000001_platform_core.sql#L1-L566)
- [middleware.rs:1-120](file://crates/qms-api/src/middleware.rs#L1-L120)
- [auth.rs:1-60](file://crates/qms-api/src/auth.rs#L1-L60)

## 核心组件
- 租户隔离运行时
  - 通过 `qms_current_tenant()` 读取当前会话配置键 `app.tenant_id`。
  - 连接池中的 app 角色不具备 superuser 和 bypass_rls 能力。
- 平台基础表
  - 租户、演员、会话、受控文档、源记录、质量事件、审核记录、签名、证据快照、外部消息与幂等键等。
- 审计不可变链
  - 审计记录、签名、证据快照、源版本、事件修订等均使用 `BEFORE UPDATE OR DELETE` 触发器拒绝修改或删除。
- RLS 策略
  - 所有公共表开启 RLS，并使用 `CREATE POLICY` 基于 `tenant_id` 或 `id` 限制可见性与写入检查。
- 后端鉴权上下文
  - `AuthContext` 携带 `tenant_id`、`actor`、`session_id`、`via` 与可选 `site_scope`，由 `auth.rs` 解析 token 后注入请求扩展，并在 `middleware.rs` 中转换为 DB 事务上下文。

**小节来源**
- [platform_core.sql:1-20](file://migrations/20261205000001_platform_core.sql#L1-L20)
- [platform_core.sql:20-95](file://migrations/20261205000001_platform_core.sql#L20-L95)
- [platform_core.sql:200-420](file://migrations/20261205000001_platform_core.sql#L200-L420)
- [auth.rs:1-60](file://crates/qms-api/src/auth.rs#L1-L60)
- [middleware.rs:1-120](file://crates/qms-api/src/middleware.rs#L1-L120)

## 架构总览

### 多租户数据流
当客户端请求进入时，服务器首先做全局请求 ID 包装；随后对非公开路径执行 bearer token 解析，把结果封装为 `AuthContext`；中间件会拦截任何尝试从调用方头设置 `x-tenant-id`、`x-actor-id` 的请求，并记录安全审计；最后在每个写操作前通过 `begin_tenant` 在事务内设置 `app.tenant_id`，使 PostgreSQL 在执行每个语句时都能根据 RLS 判断当前行是否属于该租户。

```mermaid
sequenceDiagram
    participant C as "HTTP 客户端"
    participant RMW as "请求中间件"
    participant RA as "服务端的鉴权解析"
    participant CTX as "请求扩展<br/>AuthContext"
    participant TX as "DB 事务<br/>begin_tenant"
    participant PG as "PostgreSQL RLS"

    C->>RMW: "带 Bearer Token 的请求"
    RMW->>RA: "解析令牌"
    RA-->>CTX: "填充 tenant_id / actor / site_scope"
    RMW->>CTXT: "校验不允许的调用方头部"
    RMW->>TX: "开始事务并设置 app.tenant_id"
    TX->>PG: "发出 SQL"
    PG->>PG: "评估 USING/WITH CHECK"
    PG-->>TX: "返回被 RLS 过滤的结果"
    TX-->>C: "返回租户可见响应"
```

**图表来源**
- [middleware.rs:1-120](file://crates/qms-api/src/middleware.rs#L1-L120)
- [auth.rs:1-60](file://crates/qms-api/src/auth.rs#L1-L60)
- [platform_core.sql:1-20](file://migrations/20261205000001_platform_core.sql#L1-L20)

### 租户隔离的关键点
- **谁可以访问哪张表**：`ALTER TABLE ... ENABLE ROW LEVEL SECURITY`。
- **允许哪些行**：`CREATE POLICY ... USING (...)`。
- **插入与更新可接受哪些行**：`CREATE POLICY ... WITH CHECK (...)`。
- **租户取值来源**：PL/pgSQL 函数 `qms_current_tenant()` 仅从会话配置 `app.tenant_id` 中读取，不信任调用方头部。
- **越权行为**：当 `app.tenant_id` 未设置或未匹配行键时，查询结果为空集；当显式写入另一租户 `tenant_id` 时，因 `WITH CHECK` 失败而报错。

**小节来源**
- [platform_core.sql:340-470](file://migrations/20261205000001_platform_core.sql#L340-L470)
- [platform_core.sql:20-40](file://migrations/20261205000001_platform_core.sql#L20-L40)
- [rls_isolation.rs:1-120](file://crates/qms-api/tests/rls_isolation.rs#L1-L120)

## 详细组件分析

### 租户隔离机制与 `app.tenant_id`
`qms_current_tenant()` 是当前租户的行安全表达式入口：它读取会话变量 `app.tenant_id`，若为空、空字符串或格式非法，则返回 NULL。因此：
- 没有设置租户的事务看到零条租户相关记录。
- RLS 表达式比较时会因为 NULL 不相等而拒绝其他租户数据。
- 调用方传入的任何租户标识都不会直接进入此表达式，必须由可信后端中间件设置。

```mermaid
flowchart TD
    S["SQL 语句进入 PostgreSQL"] --> F["读取 app.tenant_id 会话配置"]
    F --> V{"是否为合法 UUID？"}
    V -- 否 --> E["返回 NULL"]
    V -- 是 --> U["返回租户 UUID"]
    E --> P1["POLICY: tenant_id = NULL"]
    U --> P2["POLICY: tenant_id = 当前租户"]
    P1 --> R1["SELECT 返回空集<br/>INSERT 被拒绝"]
    P2 --> R2["按租户过滤结果<br/>或允许写入"]
```

**图表来源**
- [platform_core.sql:12-24](file://migrations/20261205000001_platform_core.sql#L12-L24)
- [platform_core.sql:440-470](file://migrations/20261205000001_platform_core.sql#L440-L470)
- [rls_isolation.rs:100-160](file://crates/qms-api/tests/rls_isolation.rs#L100-L160)

### 平台基础表结构与约束
平台迁移文件定义了一系列租户隔离表，其共性是：
- 主键多为单列 UUID。
- 大多数业务表含 `tenant_id NOT NULL`，并与 `tenants(id)` 建立外键。
- 常见唯一键包含 `tenant_id`，例如 `tenants.code`、actors `(tenant_id, email)`、`controlled_documents (tenant_id, doc_no, version)`、`source_records (tenant_id, source_system, source_record_id)`、`quality_events (tenant_id, event_no)`、`audits (tenant_id, seq)` 等。
- 部分复合主键用于多字段关联，例如 `quality_event_source_links (tenant_id, event_id, source_record_id)`、`recall_lot_allocations (tenant_id, recall_id, lot_ref)`、`idempotency_keys (tenant_id, key)`。

| 表名 | 主键 | 关键字段 | 重要约束 | 说明 |
|---|---|---|---|---|
| `tenants` | `id uuid` | `code text`、`name text`、`status`、`is_demo` | `UNIQUE(code)` | 租户注册元数据。 |
| `actors` | `id uuid` | `tenant_id`、`kind`、`display_name`、`email`、`max_gate`、`roles`、`allowed_source_systems` | `UNIQUE(tenant_id, email)` | 人、代理或服务端系统账号。 |
| `auth_credentials` | `actor_id` | `tenant_id`、`password_hash`、`algorithm` | 外键指向 `actors` | 密码哈希存储。 |
| `sessions` | `id uuid` | `tenant_id`、`actor_id`、`token_hash`、`issued_at`、`expires_at`、`revoked_at` | `token_hash UNIQUE` | 会话生命周期管理。 |
| `object_contracts` | `name text` | `version`、`schema`、`states`、`transitions` 等 | 无租户列 | 对象契约平台级元数据，仍开启 RLS 但策略恒真。 |
| `controlled_documents` | `id uuid` | `tenant_id`、`doc_no`、`version`、`status`、`category`、`content_hash` | `UNIQUE(tenant_id, doc_no, version)` | 受控文档。 |
| `source_records` | `id uuid` | `tenant_id`、`source_system`、`source_record_id`、`current_version`、`latest_payload_hash` | `UNIQUE(tenant_id, source_system, source_record_id)` | 源事实记录主行。 |
| `source_record_versions` | `id uuid` | `tenant_id`、`source_record_id`、`version`、`payload_hash` | `UNIQUE(tenant_id, source_record_id, version)` | 追加写入的版本历史。 |
| `quality_events` | `id uuid` | `tenant_id`、`event_no`、`severity`、`status`、`origin`、`site_id` | `UNIQUE(tenant_id, event_no)` | 质量事件。 |
| `quality_event_source_links` | 复合 PK | `(tenant_id, event_id, source_record_id)` | 外键到事件与源记录 | 事件与源记录的链接。 |
| `event_revisions` | `id uuid` | `tenant_id`、`event_id`、`diff` | 触发器禁止修改或删除 | 事件修订证据。 |
| `containment_actions` | `id uuid` | `tenant_id`、`action_type`、`status`、`command_id`、`outbox_message_id` | `UNIQUE(tenant_id, command_id)` | 围堵动作。 |
| `containment_acks` | `id uuid` | `tenant_id`、`action_id`、`reported_status`、`evidence` | 触发器禁止修改或删除 | 围堵回执。 |
| `capas` | `id uuid` | `tenant_id`、`root_cause`、`criteria`、`status` | 触发器禁止修改或删除 | 纠正预防措施计划。 |
| `recalls` | `id uuid` | `tenant_id`、`recall_no`、`scope`、`status` | `UNIQUE(tenant_id, recall_no)` | 召回。 |
| `recall_quantity_snapshots` | `id uuid` | `tenant_id`、`recall_id`、`as_of`、`affected_quantity` | 触发器禁止修改或删除 | 数量快照。 |
| `recall_lot_allocations` | 复合 PK | `(tenant_id, recall_id, lot_ref)` | 外键到快照 | 批次分配明细。 |
| `audit_records` | `id uuid` | `tenant_id`、`seq`、`occurred_at`、`actor_kind`、`actor_id`、`action`、`prev_hash`、`record_hash` | `UNIQUE(tenant_id, seq)` | 审计记录。 |
| `signatures` | `id uuid` | `tenant_id`、`object_type`、`object_id`、`object_version`、`record_digest`、`audit_record_id` | 外键到审计记录 | 数字签名。 |
| `evidence_snapshots` | `id uuid` | `tenant_id`、`object_type`、`object_id`、`payload_hash`、`payload`、`signature_id` | 触发器禁止修改或删除 | 证据快照。 |
| `outbox_messages` | `id uuid` | `tenant_id`、`cloudevent`、`status`、`attempts` | — | 出队消息。 |
| `idempotency_keys` | 复合 PK | `(tenant_id, key)` | — | 幂等防重入。 |

这些表的 DDL 位置如下：

**小节来源**
- [platform_core.sql:20-95](file://migrations/20261205000001_platform_core.sql#L20-L95)
- [platform_core.sql:96-200](file://migrations/20261205000001_platform_core.sql#L96-L200)
- [platform_core.sql:200-420](file://migrations/20261205000001_platform_core.sql#L200-L420)

### RLS 策略声明与作用域
平台核心迁移通过循环为二十余张公共表执行 `ENABLE ROW LEVEL SECURITY`，然后统一创建名为 `<表名>_tenant_isolation` 的策略。对于非 `tenant_id` 主键的 `tenants` 表，则改用 `id = qms_current_tenant()`。所有策略均采用相同的形式：
- `USING (tenant_id = qms_current_tenant())` 决定读取可见性。
- `WITH CHECK (tenant_id = qms_current_tenant())` 决定是否允许该行作为 INSERT 或 UPDATE 的结果存在。

这意味着：
- 普通 SELECT 自动只看到满足条件的行。
- INSERT 或 UPDATE 时如果新行或新值的 `tenant_id` 不等于当前会话租户，语句会被数据库层拒绝。
- 跨租户写入即使设置了正确的 `tenant_id` 参数，但若当前会话租户不是目标租户，也会被 `WITH CHECK` 阻止；反之，把对方的 `tenant_id` 写入自己租户也会因条件失败而报错。

```mermaid
flowchart LR
    T["表启用 RLS"] --> P["创建 policy 名称<br/>table_tenant_isolation"]
    P --> R["SELECT 使用 tenant_id 过滤"]
    P --> W["INSERT/UPDATE 使用 tenant_id 验证"]
    R --> A["返回当前租户子集"]
    W --> G["拒绝不同租户的行"]
```

**图表来源**
- [platform_core.sql:420-470](file://migrations/20261205000001_platform_core.sql#L420-L470)

关于 permissive vs restrictive：
- PostgreSQL 默认对所有策略进行 OR 汇总，只要任一策略判定允许即放行。
- 若需要“全部策略都通过才能放行”，需显式指定 `FORALL POLICIES`，但该迁移并未使用。因此本项目的安全语义应理解为：**同一策略下多行的宽松合并**，而不是更严格的“全部策略交集”。新增多个策略时必须避免误用宽松合并放大权限。
- 本项目实际主要依赖一张 `<表名>_tenant_isolation` 策略完成租户隔离，因而风险面较小；但策略命名约定仍是强制要求，否则测试会自动失败。

**小节来源**
- [platform_core.sql:420-470](file://migrations/20261205000001_platform_core.sql#L420-L470)
- [rls_isolation.rs:1-60](file://crates/qms-api/tests/rls_isolation.rs#L1-L60)

### 审计不可变性与安全边界的合规含义
根据 AGENTS.md 的“架构边界（不可违反）”，所有租户表必须开启 RLS 与 `tenant_isolation` 策略，且平台不得重建业务主账或直连改写源系统数据库。该迁移通过三类保障支持这一目标：
- 审计记录、源版本、证据快照、签名、事件修订、围堵回执、召回数量快照均附加 `BEFORE UPDATE OR DELETE` 触发器，直接抛出错误，形成追加型链。
- 登录与会话解析通过 `SECURITY DEFINER` 函数完成，避免在 session 阶段盲目读取调用方上下文。
- 应用角色被授予普通 DML 权限，但没有 superuser 或 bypass_rls，从而确保运行时无法绕过 RLS。

```mermaid
classDiagram
    class TenantIsolation {
        +读取可见性
        +写入检查
    }
    class AppendOnlyTrigger {
        +拒绝 UPDATE
        +拒绝 DELETE
    }
    class RoleGrants {
        +qms_app 拥有普通表权限
        +没有 superuser
        +没有 bypass_rls
    }
    class SessionFunctions {
        +qms_login_lookup
        +qms_session_resolve
    }

    AppendOnlyTrigger --> TenantIsolation : "共同保护审计与证据"
    RoleGrants --> TenantIsolation : "运行时无法绕过"
    SessionFunctions --> TenantIsolation : "仅在受信上下文中解密身份"
```

**图表来源**
- [platform_core.sql:420-566](file://migrations/20261205000001_platform_core.sql#L420-L566)
- [platform_core.sql:1-20](file://migrations/20261205000001_platform_core.sql#L1-L20)
- [AGENTS.md:16-28](file://AGENTS.md#L16-L28)

**小节来源**
- [platform_core.sql:420-566](file://migrations/20261205000001_platform_core.sql#L420-L566)
- [AGENTS.md:16-28](file://AGENTS.md#L16-L28)

### 后端鉴权上下文与 `tenant_id` 注入
`AuthContext` 承载一次请求的服务端身份，包括 `actor`、`tenant_id`、可选 `session_id`、身份来源 `via` 以及站点范围 `site_scope`。token 解析逻辑会把 agent token、source token 和会话 token 分别映射成服务端 Actor；在固定 Actor 场景下再查询 `actors` 并加载对应的站点范围。

中间件负责以下转换：
1. 排除 `/health` 和登录接口后，要求请求携带 Bearer token。
2. 禁止调用方自行传入 `x-tenant-id` 与 `x-actor-id`，否则记录 `SECURITY_CALLER_CONTROLLED_IDENTITY_REJECTED` 审计并返回错误。
3. 可选解析 Act-As 授权引用，并交给内核再次检查。
4. 最终把 `AuthContext` 放入请求扩展，让路由处理器与 DB 访问工具可安全使用 `context.tenant_id`。

```mermaid
sequenceDiagram
    participant M as "Auth Middleware"
    participant A as "Token Resolver"
    participant X as "Request Extensions"
    participant DB as "db::begin_tenant"

    M->>A: "Bearer 解析"
    A-->>M: "AuthContext"
    M->>M: "拒绝 x-tenant-id、x-actor-id"
    M->>X: "保存 tenant_id"
    M->>DB: "开始事务并设置 app.tenant_id"
    DB-->>M: "受租户保护的连接上下文"
```

**图表来源**
- [auth.rs:1-60](file://crates/qms-api/src/auth.rs#L1-L60)
- [middleware.rs:60-200](file://crates/qms-api/src/middleware.rs#L60-L200)

**小节来源**
- [auth.rs:1-60](file://crates/qms-api/src/auth.rs#L1-L60)
- [middleware.rs:60-150](file://crates/qms-api/src/middleware.rs#L60-L150)

### 典型使用示例与拦截表现
由于本文不能直接粘贴长代码，下面列出可直接参考的路径与预期行为：
- 读取租户已启用表但未设置 `app.tenant_id`：SELECT 返回零行。参考测试中对 `controlled_documents` 与审计导出为空集的断言。
- 在同一事务中设置 `app.tenant_id` 为租户 A：只能读到租户 A 的记录，并且对租户 B 的 WHERE 条件计数为零。
- 把租户 B 的 `tenant_id` 写入当前租户 A 的事务：INSERT 语句因 RLS 的 `WITH CHECK` 失败而被数据库拒绝。
- API 层读取：不同 token 返回各自租户的文档列表，另一方访问另一个租户的文档 ID 返回 404。
- 审计导出：另一个租户的 token 看不到其他租户的审计记录。
- 调用方试图注入 `X-Tenant-Id` 或 `X-Actor-Id`：中间件返回 400，并把安全事件写入审计。
- 未提供 token：返回 401；无效 token 同样返回 401。

**小节来源**
- [rls_isolation.rs:1-200](file://crates/qms-api/tests/rls_isolation.rs#L1-L200)
- [rls_isolation.rs:200-392](file://crates/qms-api/tests/rls_isolation.rs#L200-L392)

## 依赖关系分析

```mermaid
graph TB
    M["middlewares::auth_middleware"] --> R["auth::resolve_token"]
    R --> P["PostgreSQL actors / sessions"]
    M --> B["db::begin_tenant"]
    B --> S["PG set_config app.tenant_id"]
    S --> POL["pg_policies <table>_tenant_isolation"]
    POL --> CORE["租户业务表"]
```

**图表来源**
- [middleware.rs:60-200](file://crates/qms-api/src/middleware.rs#L60-L200)
- [auth.rs:1-60](file://crates/qms-api/src/auth.rs#L1-L60)
- [platform_core.sql:420-470](file://migrations/20261205000001_platform_core.sql#L420-L470)

**小节来源**
- [middleware.rs:1-120](file://crates/qms-api/src/middleware.rs#L1-L120)
- [auth.rs:1-60](file://crates/qms-api/src/auth.rs#L1-L60)
- [platform_core.sql:420-470](file://migrations/20261205000001_platform_core.sql#L420-L470)

## 性能考虑
- RLS 在每行级别增加条件计算成本，但在正确覆盖 `tenant_id` 的查询路径中，PG 仍能利用普通索引。
- 建议：
  - 对外部查询尽量命中 `(tenant_id, ...)` 等前导索引。
  - 避免在 SQL 中绕过 `app.tenant_id` 的函数或视图，除非该函数本身也强制使用该上下文。
  - 审计日志、事件修订、证据快照都是追加表，批量 INSERT 时应关注 WAL 与序列增长，但不影响 RLS 的安全性。

[本节为通用性能建议]

## 故障排查指南

| 问题 | 现象 | 可能原因 | 排查与修复建议 |
|---|---|---|---|
| RLS 被误关闭 | 某张表突然能读到其他租户的数据 | 建表后忘记执行 `ENABLE ROW LEVEL SECURITY` 或迁移顺序异常 | 运行“每张公共表都必须启用 RLS 且至少有一条策略”的检查测试；确认迁移已执行。 |
| 策略缺失 | 新建表查询正常但越权暴露 | 忘记为新表创建 `<表名>_tenant_isolation` | 对照迁移中的策略数组，补充同名策略，并确保 `USING` 与 `WITH CHECK` 都使用 `tenant_id = qms_current_tenant()`。 |
| 策略命名冲突 | RLS 策略反复失败或重复定义 | 自定义脚本创建了同名策略 | 删除现有冲突策略，恢复迁移命名；必要时调整策略命名空间。 |
| 跨租户写入报语法或权限之外的错误 | `tenant_id` 不匹配导致失败 | 这是 RLS 的正常拒绝机制 | 检查事务中的 `app.tenant_id` 是否与写入行一致；不要通过调用方传租户。 |
| 审计导出泄漏另一租户数据 | 租户 B 的导出中出现租户 A 的记录 | RLS 失效、未设置租户、查询走超管连接或绕开应用层 | 先检查 `public` 模式下表是否都启用 RLS，再核对应用事务是否使用了 `begin_tenant`。 |
| 调用方注入 `X-Tenant-Id` 被拒 | 请求返回错误码 `CALLER_CONTROLLED_IDENTITY_REJECTED` | 这是安全边界设计，不应视为 Bug | 从前端移除相关头；在服务端通过真实鉴权上下文获取租户。 |
| 生产模式仍接受演示密钥 | 演示 Agent 或 Source 密钥仍可登录 | 生产配置未生效 | 检查运行期 `allow_seeded_demo`，并确认集成测试覆盖了生产模式拒绝演示密钥的场景。 |

**小节来源**
- [rls_isolation.rs:1-60](file://crates/qms-api/tests/rls_isolation.rs#L1-L60)
- [rls_isolation.rs:60-120](file://crates/qms-api/tests/rls_isolation.rs#L60-L120)
- [rls_isolation.rs:200-260](file://crates/qms-api/tests/rls_isolation.rs#L200-L260)
- [rls_isolation.rs:300-360](file://crates/qms-api/tests/rls_isolation.rs#L300-L360)

## 结论
OMNI-QMS 的平台数据安全建立在三层边界之上：应用层拒绝调用方自声明身份，后端只把已通过认证的 `tenant_id` 注入事务上下文；PostgreSQL 通过 `app.tenant_id`、RLS 策略与审计触发器在数据库层强制执行多租户隔离与不可变证据链；测试套件进一步保证所有公共表启用 RLS、策略存在，且跨租户读写被严格拒绝。这套设计既符合 AGENTS.md 中对租户表和架构边界的硬性约定，也为监管与审计提供了可解释的安全边界。

## 附录：关键表、约束与索引速查

### DDL 片段位置
- 辅助函数与审计防御：`qms_current_tenant()`、`qms_append_only()`。
- 平台租户、演员、会话、对象契约、受控文档、源记录与质量事件。
- 围堵、CAPA、召回及其附件快照。
- 审计记录、签名、证据快照、Outbox 与幂等键。
- 追加审计触发器、RLS 批量启用与策略生成、对象契约特殊策略、登录与 session 查找的 `SECURITY DEFINER` 函数、应用角色授权块。

**小节来源**
- [platform_core.sql:1-20](file://migrations/20261205000001_platform_core.sql#L1-L20)
- [platform_core.sql:20-200](file://migrations/20261205000001_platform_core.sql#L20-L200)
- [platform_core.sql:200-420](file://migrations/20261205000001_platform_core.sql#L200-L420)
- [platform_core.sql:420-566](file://migrations/20261205000001_platform_core.sql#L420-L566)