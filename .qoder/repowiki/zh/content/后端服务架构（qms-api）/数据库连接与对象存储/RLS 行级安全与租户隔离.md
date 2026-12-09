# RLS 行级安全与租户隔离

<cite>
**本文引用的文件**   
- [platform_core.sql](file://migrations/20261205000001_platform_core.sql)
- [site_scope.sql](file://migrations/20261205000013_site_scope.sql)
- [auth.rs](file://crates/qms-api/src/auth.rs)
- [middleware.rs](file://crates/qms-api/src/middleware.rs)
- [db.rs](file://crates/qms-api/src/db.rs)
- [rls_isolation.rs](file://crates/qms-api/tests/rls_isolation.rs)
- [site_scope.rs](file://crates/qms-api/tests/site_scope.rs)
- [site_scope_admin.rs](file://crates/qms-api/tests/site_scope_admin.rs)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能注意事项](#性能注意事项)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 引言

本项目的数据隔离边界由 PostgreSQL 的行级安全控制，而非仅依赖应用层业务代码。所有业务表都带有 `tenant_id` 列，并在数据库层启用行级安全；应用进程以非特权角色连接数据库，无法绕过该约束。

对于每个请求，认证模块负责把 `tenant_id`、`actor_id`、会话标识和站点范围解析为服务器端上下文。随后，在事务启动时，应用通过数据库会话配置注入租户值；所有 SQL 语句无需显式拼接 `WHERE tenant_id = ...`，而是依赖策略函数读取该设置。站点范围则通过 `app.allowed_sites` 会话设置进一步收敛结果集。

本文面向开发者，说明：

- 行级安全在迁移脚本中如何启用并生成策略。
- `app.tenant_id` 的注入时机与作用域。
- 为什么不应手工拼接租户条件。
- 多站点场景下 `site_scope` 如何影响查询。
- 常见权限错误和数据被静默截断的根因。
- 如何结合索引优化行级安全策略扫描。

## 项目结构

租户隔离的实现分布在迁移脚本、API 层、数据库辅助模块以及集成测试三个层面：

| 分层 | 责任 | 相关文件 |
|---|---|---|
| 数据模型与权限定义 | 创建租户主体表、每张业务表的 `tenant_id` 列、行级安全开关、默认策略、授予 `qms_app` 权限 | [platform_core.sql](file://migrations/20261205000001_platform_core.sql)、[site_scope.sql](file://migrations/20261205000013_site_scope.sql) |
| 身份解析 | 从代理令牌、来源系统令牌或人类会话令牌解析 `actor` 与 `tenant_id`，并收集站点范围 | [auth.rs](file://crates/qms-api/src/auth.rs) |
| 请求中间件 | 校验调用方不能伪造 `x-tenant-id` 等头，组装 `AuthContext`，并将站点范围交给后续资源限制 | [middleware.rs](file://crates/qms-api/src/middleware.rs) |
| 数据库事务辅助 | 每次事务写入 `app.tenant_id` 与 `app.allowed_sites` | [db.rs](file://crates/qms-api/src/db.rs) |
| 行为验证 | 验证未设置租户时为空集、跨租户写失败、多租户读隔离、站点范围收敛、管理操作审计 | [rls_isolation.rs](file://crates/qms-api/tests/rls_isolation.rs)、[site_scope.rs](file://crates/qms-api/tests/site_scope.rs)、[site_scope_admin.rs](file://crates/qms-api/tests/site_scope_admin.rs) |

```mermaid
flowchart LR
    Client["调用方请求"] --> MW["认证中间件"]
    MW --> AUTH["令牌与活动对象解析"]
    AUTH --> TX["开启租户事务<br/>设置 app.tenant_id"]
    TX --> DB["PostgreSQL 应用角色"]
    DB --> RLS["行级安全策略"]
    RLS --> Result["按租户与站点过滤后的行"]
```

上述流程是实际实现路径的概念图，不映射到具体源码节点，因此不附“图表来源”。

**章节来源**
- [platform_core.sql:1-100](file://migrations/20261205000001_platform_core.sql#L1-L100)
- [site_scope.sql:1-30](file://migrations/20261205000013_site_scope.sql#L1-L30)
- [auth.rs:1-40](file://crates/qms-api/src/auth.rs#L1-L40)
- [middleware.rs:1-20](file://crates/qms-api/src/middleware.rs#L1-L20)
- [db.rs:1-30](file://crates/qms-api/src/db.rs#L1-L30)

## 核心组件

### RLS 启用位置与策略定义

平台迁移使用循环批量启用行级安全，然后为不同主键语义的表生成独立策略：

- 对包含 `tenants`、`actors`、`auth_credentials`、`sessions`、`controlled_documents`、`source_records`、`source_record_versions`、`quality_events`、`quality_event_source_links`、`event_revisions`、`containment_actions`、`containment_acks`、`capas`、`recalls`、`recall_quantity_snapshots`、`recall_lot_allocations`、`audit_records`、`signatures`、`evidence_snapshots`、`outbox_messages`、`idempotency_keys` 的表执行启用行级安全。
- `tenants` 表以 `id` 作为租户可见性键。
- 其余表默认生成名称为 `<table>_tenant_isolation` 的策略，使用 `tenant_id = qms_current_tenant()`，并限制写入时同样满足该条件。
- `object_contracts` 属于平台元数据，仍启用行级安全，但允许全部读写。

站点相关表需要更复杂的表达式，详见后文。

#### 策略对照清单

| 表或表族 | 行级安全检查 | 检查目的 |
|---|---|---|
| `tenants` | 行可见性与写入均检查 `id = qms_current_tenant()` | 使租户主体自身成为可隔离查询目标 |
| `actors`、`auth_credentials`、`sessions` | `tenant_id = qms_current_tenant()` | 活动对象、凭据和会话必须落在当前租户 |
| `controlled_documents` | `tenant_id = qms_current_tenant()` | 受控文档按租户隔离 |
| `source_records` | `tenant_id = qms_current_tenant() AND qms_site_allowed(site_id)` | 既隔离租户，又限制站点 |
| `quality_events` | `tenant_id = qms_current_tenant() AND qms_site_allowed(site_id)` | 质量事件既隔离租户，又限制站点 |
| `genealogy_lots`、`genealogy_edges` | 租户 + 父站点 / 子站点范围 | 溯源边必须在同一租户且站点范围内 |
| `source_record_versions` | 租户 + 父记录存在性 | 版本不可绕开父记录直接可见 |
| `quality_event_source_links`、`event_revisions`、`containment_actions`、`containment_acks` | 租户 + 父事件存在性 | 子表继承父事件的租户边界 |
| `capas` | 租户 + 关联事件的可选存在性 | 无事件 CAPA 保留为租户级记录 |
| `audit_records`、`signatures`、`evidence_snapshots` | `tenant_id = qms_current_tenant()` | 审计与签名不可跨越租户 |
| `outbox_messages`、`idempotency_keys` | `tenant_id = qms_current_tenant()` | 出站消息与幂等键属于当前租户 |
| `object_contracts` | 始终允许 | 平台合约属于全局元数据 |

#### 站点可达性函数

站点判定通过 `qms_site_allowed(site text)` 完成：

- 如果未设置 `app.allowed_sites`，返回 true，表示活动对象具有整租户范围。
- 否则将逗号分隔字符串转为数组，并判断站点是否在该数组内。

登录查找与会话解析函数均为 `SECURITY DEFINER`，用于在尚未建立租户事务的阶段加载 `site_scope`，从而保证认证完成后中间件可以把该站点集合注入当前事务。

**章节来源**
- [platform_core.sql:500-566](file://migrations/20261205000001_platform_core.sql#L500-L566)
- [site_scope.sql:10-115](file://migrations/20261205000013_site_scope.sql#L10-L115)
- [site_scope.sql:117-198](file://migrations/20261205000013_site_scope.sql#L117-L198)

### tenant_id 注入时机

`tenant_id` 不是 HTTP 头，也不是参数直接暴露给 SQL 的地方。它在以下时刻生效：

1. 中间件接收请求。
2. 从 `Authorization: Bearer ...` 提取令牌。
3. `resolve_token` 根据令牌类型解析固定活动对象，或通过 `SECURITY DEFINER` 函数解析人类会话。
4. 认证返回包含 `tenant_id` 和 `site_scope` 的 `AuthContext`。
5. 中间件拒绝任何 `x-tenant-id`、`x-actor-id` 等来自调用方的身份头。
6. 站点范围交给 `ALLOWED_SITES.scope(sites, next.run(request))`。
7. 资源处理器进入业务逻辑后，通过 `begin_tenant(pool, tenant_id)` 开始事务。
8. 事务内第一个语句即执行 `set_config('app.tenant_id', $tenant, true)`。
9. 同一事务也设置 `app.allowed_sites`。
10. 策略函数 `qms_current_tenant()` 与 `qms_site_allowed(...)` 读取这些会话级配置。

```mermaid
sequenceDiagram
    participant Caller as "调用方"
    participant MW as "认证中间件"
    participant Auth as "令牌解析"
    participant Tx as "租户事务"
    participant PG as "PostgreSQL"

    Caller->>MW: "携带 Bearer 令牌的请求"
    MW->>Auth: "解析 actor 与 tenant_id"
    Auth-->>MW: "返回 AuthContext"
    MW->>MW: "拒绝 x-tenant-id 等头"
    MW->>Tx: "begin_tenant(tenant_id)"
    Tx->>PG: "set_config(app.tenant_id)"
    Tx->>PG: "set_config(app.allowed_sites)"
    PG-->>Tx: "事务可用"
    Tx-->>Caller: "策略已生效的数据行"
```

**图表来源**
- [middleware.rs:105-225](file://crates/qms-api/src/middleware.rs#L105-L225)
- [auth.rs:160-245](file://crates/qms-api/src/auth.rs#L160-L245)
- [db.rs:30-55](file://crates/qms-api/src/db.rs#L30-L55)
- [platform_core.sql:10-30](file://migrations/20261205000001_platform_core.sql#L10-L30)

**章节来源**
- [db.rs:20-55](file://crates/qms-api/src/db.rs#L20-L55)
- [auth.rs:160-245](file://crates/qms-api/src/auth.rs#L160-L245)
- [middleware.rs:105-225](file://crates/qms-api/src/middleware.rs#L105-L225)

### 为什么不应手工拼接 tenant_id 条件

RLS 策略已经强制了同一条件。如果开发者在 SQL 中继续手动附加 `WHERE tenant_id = $tenant`，可能产生两类问题：

| 问题 | 触发方式 | 结果 |
|---|---|---|
| 重复校验导致计划劣化 | 同时使用用户态 `tenant_id` 参数与策略中的 `qms_current_tenant()` | 执行计划中出现多次租户判断，尤其与外部 `EXISTS` 或 `JOIN` 组合时代价上升 |
| 语义不一致 | 传入变量取自表单、JSON、SQL 参数或调用方头 | 可能绕过 `qms_current_tenant()` 提供的防御，破坏“租户只由服务器上下文决定”的原则 |
| 误判空结果 | 参数绑定错误或类型不符 | 外层 `WHERE tenant_id = $tenant` 为 false 时，即使行已通过策略放行，最终结果仍为空 |
| 维护歧义 | 部分查询手工加条件、部分靠策略 | 新增表时若遗漏手动条件，反而形成虚假安全感 |

正确做法是保持以下条件不变：

- 让 `BEGIN T...` 的事务先设置 `app.tenant_id`。
- 让策略承担 `tenant_id` 过滤与写入检查。
- 需要额外限定范围时，只增加领域条件，例如时间范围、状态、对象标识或站点范围。
- 调试时先用 `EXPLAIN ANALYZE` 观察租户条件是否被合并进索引扫描或嵌套循环。

**章节来源**
- [platform_core.sql:500-566](file://migrations/20261205000001_platform_core.sql#L500-L566)
- [site_scope.sql:10-55](file://migrations/20261205000013_site_scope.sql#L10-L55)

### site_scope 对 RLS 的影响

站点范围不是租户边界，而是在同一租户内部进一步收敛的结果集。其行为如下：

| 情况 | `site_scope` 内容 | 查询行为 |
|---|---|---|
| 未配置站点范围 | 空数组 | `qms_site_allowed` 接受任意站点 |
| 固定到站点 A | `['SITE-A']` | 只能看到 `site_id = 'SITE-A'` 的记录 |
| 固定到多个站点 | `['SITE-A', 'SITE-B']` | 只能看到站点集合内的记录 |
| 写操作 | 不在允许的站点 | RLS 阻止插入或更新，上层可能向上层转换为 NOT FOUND |
| 导出 | 只包含允许的站点 | 数据不会通过导出接口流向其他站点 |
| 证据附件 | 目标对象不在允许站点 | 附件列表为空或直接找不到 |

具体策略表现：

- `source_records` 和 `quality_events` 要求当前站点参与 `site_id`。
- `genealogy_edges` 要求起点站点与终点站点都在允许集合中。
- 版本、链接、修订、CAPA、容陷回执等表通过父记录存在性间接收敛。
- 会话解析会读出 `actors.site_scope`，并在中间件中注入 `app.allowed_sites`。

```mermaid
flowchart TD
    Start["会话解析"] --> Scope{"site_scope 是否为空"}
    Scope -->|"否"| Set["写入 app.allowed_sites"]
    Scope -->|"是"| Skip["跳过站点限制"]
    Set --> Policy["策略使用 qms_site_allowed"]
    Skip --> Policy
    Policy --> Read["SELECT 行被收敛"]
    Policy --> Write["INSERT/UPDATE 受限"]
```

**图表来源**
- [site_scope.sql:10-55](file://migrations/20261205000013_site_scope.sql#L10-L55)
- [site_scope.sql:55-115](file://migrations/20261205000013_site_scope.sql#L55-L115)
- [auth.rs:160-245](file://crates/qms-api/src/auth.rs#L160-L245)

**章节来源**
- [site_scope.sql:1-115](file://migrations/20261205000013_site_scope.sql#L1-L115)
- [site_scope.rs:40-140](file://crates/qms-api/tests/site_scope.rs#L40-L140)
- [site_scope_admin.rs:70-130](file://crates/qms-api/tests/site_scope_admin.rs#L70-L130)

## 架构总览

下图展示一次 API 访问如何经过身份解析、会话配置、RLS 策略并最终得到按租户与站点收敛的行集合。

```mermaid
graph TB
    Client["调用方"] --> Header["Bearer 令牌"]
    Header --> Auth["auth.rs 令牌解析"]
    Auth --> Context["AuthContext<br/>actor、tenant_id、site_scope"]
    Context --> MW["middleware.rs"]
    MW --> TenantTx["db.rs begin_tenant"]
    TenantTx --> Config["set_config<br/>app.tenant_id、app.allowed_sites"]
    Config --> Planner["PostgreSQL 查询规划器"]
    Planner --> Strategy["qms_current_tenant<br/>qms_site_allowed"]
    Strategy --> RowSet["按租户与站点收敛的结果行"]
```

**图表来源**
- [auth.rs:1-40](file://crates/qms-api/src/auth.rs#L1-L40)
- [auth.rs:160-245](file://crates/qms-api/src/auth.rs#L160-L245)
- [middleware.rs:105-225](file://crates/qms-api/src/middleware.rs#L105-L225)
- [db.rs:30-55](file://crates/qms-api/src/db.rs#L30-L55)
- [platform_core.sql:10-30](file://migrations/20261205000001_platform_core.sql#L10-L30)
- [site_scope.sql:10-55](file://migrations/20261205000013_site_scope.sql#L10-L55)

## 详细组件分析

### 平台迁移：权限、策略与授予

平台迁移包含三部分关键内容：

1. **租户主体与业务表结构**。每张业务表都有 `tenant_id`，多数主键含 `tenant_id` 或与唯一约束共同限定作用域。
2. **行级安全批量启用**。枚举所有受保护表并执行 `ENABLE ROW LEVEL SECURITY`。
3. **策略与授予**。`tenants` 表按 `id` 隔离；其他表按 `tenant_id` 隔离；`object_contracts` 用始终为真策略承载平台元数据；最后向 `qms_app` 授予 schema、全表 CRUD 及函数执行权限。

```mermaid
erDiagram
    TENANTS {
        uuid id PK
        text code
        text name
        text status
        boolean is_demo
    }
    ACTORS {
        uuid id PK
        uuid tenant_id
        text kind
        text display_name
        text[] roles
        text[] allowed_source_systems
        text[] site_scope
    }
    AUTH_CREDENTIALS {
        uuid actor_id FK
        uuid tenant_id
        text password_hash
    }
    SESSIONS {
        uuid id PK
        uuid tenant_id
        uuid actor_id
        text token_hash
        timestamp issued_at
        timestamp expires_at
    }
    SOURCE_RECORDS {
        uuid id PK
        uuid tenant_id
        text site_id
        text source_record_id
    }
    QUALITY_EVENTS {
        uuid id PK
        uuid tenant_id
        text site_id
        text event_no
    }
    AUDIT_RECORDS {
        uuid id PK
        uuid tenant_id
        bigint seq
        jsonb payload
    }

    TENANTS ||--o{ ACTORS : "拥有"
    ACTORS ||--o{ AUTH_CREDENTIALS : "凭据"
    ACTORS ||--o{ SESSIONS : "持有"
    TENANTS ||--o{ SOURCE_RECORDS : "拥有"
    TENANTS ||--o{ QUALITY_EVENTS : "拥有"
    TENANTS ||--o{ AUDIT_RECORDS : "审计链"
```

**图表来源**
- [platform_core.sql:30-200](file://migrations/20261205000001_platform_core.sql#L30-L200)
- [site_scope.sql:1-10](file://migrations/20261205000013_site_scope.sql#L1-L10)

#### 权限授予清单

| 对象 | 授予内容 |
|---|---|
| schema `public` | `USAGE` |
| 所有表 | `SELECT`、`INSERT`、`UPDATE`、`DELETE` |
| 所有函数 | `EXECUTE` |

该角色不得超级用户、不得绕过行级安全、不得创建数据库，相关断言由 `rls_isolation` 集成测试覆盖。

**章节来源**
- [platform_core.sql:500-566](file://migrations/20261205000001_platform_core.sql#L500-L566)
- [rls_isolation.rs:60-95](file://crates/qms-api/tests/rls_isolation.rs#L60-L95)

### 认证中间件与身份解析

`auth.rs` 承担以下职责：

- 构建 `AuthContext`，包含 `actor`、`tenant_id`、可选 `session_id`、`via` 来源标签和站点范围。
- 处理代理令牌与两个来源系统令牌；生产模式拒绝种子演示凭证。
- 人类令牌走 `qms_session_resolve` 会话解析，校验过期时间与活动状态。
- 构建 `Actor` 时携带 `max_gate`、`roles` 与 `allowed_source_systems`。
- 登录流程创建会话并追加审计记录。
- `load_fixed_actor` 在同一租户事务中读取活动对象与 `site_scope`。

`middleware.rs` 负责：

- 白名单 `/health` 与 `/api/v1/auth/login`。
- 拦截缺少 `Authorization` 的请求。
- 拒绝 `x-tenant-id`、`x-actor-id`。
- 解析 Act-As 委托引用并进行安全审计。
- 将站点范围交给 `ALLOWED_SITES.scope`。

**章节来源**
- [auth.rs:20-40](file://crates/qms-api/src/auth.rs#L20-L40)
- [auth.rs:120-200](file://crates/qms-api/src/auth.rs#L120-L200)
- [auth.rs:201-245](file://crates/qms-api/src/auth.rs#L201-L245)
- [auth.rs:246-320](file://crates/qms-api/src/auth.rs#L246-L320)
- [middleware.rs:70-145](file://crates/qms-api/src/middleware.rs#L70-L145)
- [middleware.rs:145-225](file://crates/qms-api/src/middleware.rs#L145-L225)

### 租户事务与设置注入

`db.rs` 中的 `begin_tenant` 是租户隔离的实际注入点：

- 打开普通事务。
- 写入 `app.tenant_id`。
- 从任务局部存储取出 `current_site_scope()`；未设置时使用空字符串。
- 把站点列表以逗号分隔写入 `app.allowed_sites`。
- 整个事务内所有 SQL 都能通过 `current_setting('app.tenant_id', true)` 读到该值。

`qms_current_tenant()` 对空字符串和非法 UUID 文本返回 `NULL`，因此策略比较通常不会产生隐式可见副作用；没有租户事务时，行级条件无法满足，读取结果为空集而不是越权结果。

**章节来源**
- [db.rs:20-55](file://crates/qms-api/src/db.rs#L20-L55)
- [platform_core.sql:10-30](file://migrations/20261205000001_platform_core.sql#L10-L30)

### 集成测试行为

测试覆盖三类关键属性：

| 测试主题 | 预期行为 |
|---|---|
| 每表行级安全 | `pg_class.relrowsecurity` 为 true，且每表至少有一条策略 |
| 应用角色能力 | 非超级用户、不绕过 RLS、不创建数据库 |
| 未设置租户 | 查询结果为 0 |
| 租户读隔离 | 租户 A 只能看到自己文档 |
| 跨租户写 | 插入另一个租户的行应失败 |
| API 端读隔离 | 租户 B 获取租户 A 文档应返回 NOT FOUND |
| 站点范围读 | 活动对象被限制为指定站点后不再看到其他站点 |
| 站点范围写 | 目标站点不允许时附件写入返回找不到对象 |
| 站点范围导出 | 导出项不包含其他站点 |
| 站点范围审计 | 管理员扩大或缩小范围会产生审计记录；拒绝也会被审计 |
| 干运行 | 预览不写入审计记录 |

**章节来源**
- [rls_isolation.rs:20-60](file://crates/qms-api/tests/rls_isolation.rs#L20-L60)
- [rls_isolation.rs:95-150](file://crates/qms-api/tests/rls_isolation.rs#L95-L150)
- [site_scope.rs:40-140](file://crates/qms-api/tests/site_scope.rs#L40-L140)
- [site_scope_admin.rs:70-160](file://crates/qms-api/tests/site_scope_admin.rs#L70-L160)

## 依赖关系分析

RLS 的成功不仅取决于策略本身，还取决于四个依赖条件：

1. 表启用了行级安全。
2. 每条策略的 `USING` 与 `WITH CHECK` 一致覆盖读与写。
3. 事务内已设置 `app.tenant_id`。
4. 涉及站点的表已设置 `app.allowed_sites`。

```mermaid
graph LR
    P["平台迁移"] --> S["RLS 策略"]
    A["auth.rs"] --> C["AuthContext"]
    M["middleware.rs"] --> T["站点范围约束"]
    D["db.rs"] --> E["app.tenant_id 与 app.allowed_sites"]
    E --> S
    T --> S
    S --> R["应用角色可见行"]
```

**图表来源**
- [platform_core.sql:500-566](file://migrations/20261205000001_platform_core.sql#L500-L566)
- [site_scope.sql:55-115](file://migrations/20261205000013_site_scope.sql#L55-L115)
- [auth.rs:200-245](file://crates/qms-api/src/auth.rs#L200-L245)
- [middleware.rs:200-225](file://crates/qms-api/src/middleware.rs#L200-L225)
- [db.rs:30-55](file://crates/qms-api/src/db.rs#L30-L55)

**章节来源**
- [platform_core.sql:500-566](file://migrations/20261205000001_platform_core.sql#L500-L566)
- [site_scope.sql:55-115](file://migrations/20261205000013_site_scope.sql#L55-L115)
- [db.rs:20-55](file://crates/qms-api/src/db.rs#L20-L55)

## 性能注意事项

行级安全会在每条匹配行的计算路径上评估策略表达式。若无合适索引，大规模租户数据容易退化为顺序扫描。

### 推荐的索引策略

| 场景 | 推荐索引 | 原因 |
|---|---|---|
| 大多数表按租户查询 | `(tenant_id)` | 策略主要比较 `tenant_id`，索引可使扫描从全表变为租户区间 |
| 复合范围查询 | `(tenant_id, site_id)` | 站点策略需要同时评估租户与站点 |
| 按事件或来源记录定位 | 先建 `(tenant_id, event_id)` 或 `(tenant_id, source_record_id)`，再叠加业务列 | 避免 EXISTS 子查询退化为每行外部扫描 |
| `audits` 与排序 | `(tenant_id, seq DESC)` | 审计链按序列号倒序取最新记录 |
| `source_record_versions` | `(tenant_id, source_record_id, version)` | 版本表已有唯一约束，可复用或补充用于性能视图 |
| `source_records` 与 `quality_events` | `(tenant_id, site_id)` | `qms_site_allowed(site_id)` 可在索引条件下配合哈希数组比较 |
| 外键列 | 若 EXISTS 明显成为瓶颈，可考虑冗余列或显式外键索引 | 现有策略依赖父记录存在性，索引可降低 EXISTS 成本 |

### 执行计划解读要点

使用 `EXPLAIN ANALYZE` 验证租户策略是否命中索引。

| 输出特征 | 含义 | 建议 |
|---|---|---|
| `Seq Scan` + 行计数很大 | 全表扫描，策略在每行计算 | 添加 `(tenant_id)` 或 `(tenant_id, site_id)` 索引 |
| `Index Only Scan` 或 `Index Scan` | 租户条件参与索引选择 | 保持良好，但需确认 `app.tenant_id` 确实已设置 |
| `Nested Loop` 内出现 `Bitmap Heap Scan` | EXISTS 正在回表 | 关注父记录是否有租户复合索引 |
| `Filter` 中出现大量行被丢弃 | 策略为每行筛选 | 优先考虑可推入索引的条件 |
| 计划中同时出现 `qms_current_tenant()` 与用户态 `$tenant` | 双重判断 | 移除用户态重复条件，只保留 RLS 表达式 |
| `actual rows != loops * expected rows` | 估算与实际差异大 | 统计信息可能过期，可刷新分析后再比较 |

### 调试命令模板

可在具备管理员连接的会话中执行以下类型命令。为避免泄露敏感数据，示例只显示结构，不代入真实 ID。

```text
-- 1. 确认表启用行级安全
SELECT c.relname AS table_name, c.relrowsecurity AS rls_enabled
FROM pg_class c
JOIN pg_namespace n ON n.oid = c.relnamespace
WHERE n.nspname = 'public'
  AND c.relkind = 'r';

-- 2. 查看每表拥有的策略
SELECT tablename, policyname, cmd, permissive, qual
FROM pg_policies
WHERE schemaname = 'public';

-- 3. 查看租户函数是否可用
SELECT current_setting('app.tenant_id') AS tenant;

-- 4. 查看站点范围是否已注入
SELECT current_setting('app.allowed_sites') AS allowed_sites;

-- 5. 在租户事务中执行诊断查询
BEGIN;
SELECT set_config('app.tenant_id', '<租户ID>', true);
SET app.allowed_sites TO '<站点A,站点B>';
EXPLAIN ANALYZE SELECT * FROM source_records WHERE site_id = '<站点A>';
COMMIT;
```

注意：诊断会话必须以与 `qms_app` 相同角色的权限执行，才能复现真实的行级安全行为；超管角色若不切换到该角色，将观察到完整数据集，从而掩盖问题。

**章节来源**
- [platform_core.sql:500-566](file://migrations/20261205000001_platform_core.sql#L500-L566)
- [site_scope.sql:10-55](file://migrations/20261205000013_site_scope.sql#L10-L55)
- [rls_isolation.rs:20-60](file://crates/qms-api/tests/rls_isolation.rs#L20-L60)

## 故障排查指南

### “permission denied for table xxx”

该错误通常不是普通业务逻辑问题，而是数据库层拒绝。常见根因包括：

| 根因 | 定位方法 | 修复方式 |
|---|---|---|
| 行级安全未启用或策略缺失 | 查看 `pg_policies` 与 `pg_class.relrowsecurity` | 重新执行对应迁移 |
| 应用角色只有 `SELECT` 而需要写 | 核对授予清单 | 补发 `INSERT`、`UPDATE`、`DELETE` |
| 函数执行权限缺失 | 检查 `qms_current_tenant()` 与 `qms_site_allowed()` 的 `EXECUTE` | 迁移中已授权给 `qms_app` |
| 活动对象未激活 | 检查 `actors.active` | 由租户管理员恢复活动对象 |
| 域名大小写或字符编码异常 | 检查 `site_id` 与实际值 | 统一大小写并清理脏数据 |

**章节来源**
- [platform_core.sql:500-566](file://migrations/20261205000001_platform_core.sql#L500-L566)
- [site_scope.sql:170-198](file://migrations/20261205000013_site_scope.sql#L170-L198)

### 查询结果被静默截断为空集

这不是 bug，而是 RLS 的预期行为。典型原因包括：

1. 事务未调用 `begin_tenant`，`app.tenant_id` 为空，策略返回不可见行。
2. `tenant_id` 字符串未被正确转换为 `uuid`，函数返回 `NULL`。
3. 活动对象被设置为单站点，但查询的目标站点不在 `site_scope`。
4. 父记录对当前租户不可见，子表通过 EXISTS 隐藏。
5. 应用层把空结果包装成成功响应，而没有区分“零条”与“不存在”。

验证步骤：

```text
BEGIN;
-- 1. 检查是否已在当前会话设置租户
SELECT current_setting('app.tenant_id', true) IS NULL AS tenant_missing;
-- 2. 在管理员会话中对比行数
SELECT count(*) FROM <表名> WHERE tenant_id = '<租户ID>';
-- 3. 以应用角色模拟租户事务
SELECT set_config('app.tenant_id', '<租户ID>', true);
SET app.allowed_sites TO '';
SELECT count(*) FROM <表名>;
COMMIT;
```

若第二条语句有行，第三条返回 0，则问题在于会话或站点注入，而不是数据损坏。

**章节来源**
- [db.rs:20-55](file://crates/qms-api/src/db.rs#L20-L55)
- [site_scope.rs:110-170](file://crates/qms-api/tests/site_scope.rs#L110-L170)

### 跨租户数据泄露

风险点通常出现在以下环节：

| 风险位置 | 症状 | 排查方式 |
|---|---|---|
| SQL 拼接调用方提供的租户 ID | 能看到其他租户数据 | 检查是否绕过 `begin_tenant` |
| 新表缺少行级安全 | 管理员可见但业务角色可见异常 | 将表加入 `platform_core` 中的 RLS 列表 |
| 缺少 `WITH CHECK` | 读正常但能插入其他租户数据 | 补齐 `WITH CHECK (tenant_id = qms_current_tenant())` |
| 子表缺少 EXISTS | 通过孤儿 id 读取到其他租户子记录 | 参照 `source_record_versions` 与事件链表补齐存在性检查 |
| 站点范围被清空 | 同一租户的不同站点互相看见 | 检查 `ACTOR_SITE_SCOPE_SET` 审计记录 |
| 未校验应用角色能力 | 角色具有超越预期的权限 | 确认非超级用户且不绕过 RLS |

**章节来源**
- [rls_isolation.rs:20-95](file://crates/qms-api/tests/rls_isolation.rs#L20-L95)
- [site_scope.sql:55-115](file://migrations/20261205000013_site_scope.sql#L55-L115)

### 快速定位清单

1. 确认表在 `pg_policies` 中有策略。
2. 确认会话设置了 `app.tenant_id`。
3. 如果是站点表，确认 `app.allowed_sites`。
4. 用相同角色执行 `EXPLAIN ANALYZE`。
5. 检查是否存在外部 `WHERE tenant_id = ...`，并与策略表达式对比。
6. 若是写失败，核对 `WITH CHECK` 与业务参数的租户值是否一致。
7. 若涉及站点变更，检查 `audit_records.action = 'ACTOR_SITE_SCOPE_SET'` 及拒绝原因 `SECURITY_SITE_SCOPE_REJECTED`。

**章节来源**
- [site_scope_admin.rs:130-220](file://crates/qms-api/tests/site_scope_admin.rs#L130-L220)

## 结论

本项目租户隔离的核心是“服务器侧解析 + 事务注入 + 数据库策略”三重约束：

- 活动对象与租户只在服务端解析，HTTP 头不可声明身份。
- `app.tenant_id` 由 `begin_tenant` 在每个事务中注入，`qms_current_tenant()` 是策略的唯一可信来源。
- 站点范围通过 `app.allowed_sites` 注入，并由 `qms_site_allowed(site_id)` 收敛结果。
- 策略应覆盖读 `USING` 与写 `WITH CHECK`，禁止在应用 SQL 中再次硬编码租户条件。
- 性能优化的关键是让 `(tenant_id)` 或 `(tenant_id, site_id)` 等索引承接策略条件。
- 故障排查应以数据库会话配置、策略存在性和执行计划为主线，而不是优先假设业务查询出错。