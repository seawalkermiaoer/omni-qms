# 站点范围（Site Scope）与可见性边界

<cite>
**本文引用的文件**
- [platform_core.sql](file://migrations/20261205000001_platform_core.sql)
- [site_scope.sql](file://migrations/20261205000013_site_scope.sql)
- [genealogy.sql](file://migrations/20261205000010_genealogy.sql)
- [object_records.sql](file://migrations/20261205000003_object_records.sql)
- [auth.rs](file://crates/qms-api/src/auth.rs)
- [db.rs](file://crates/qms-api/src/db.rs)
- [middleware.rs](file://crates/qms-api/src/middleware.rs)
- [session.tsx](file://apps/web/src/shared/auth/session.tsx)
- [site-scope.spec.ts](file://apps/web/e2e/site-scope.spec.ts)
- [site_scope.rs](file://crates/qms-api/tests/site_scope.rs)
- [site_scope_admin.rs](file://crates/qms-api/tests/site_scope_admin.rs)
</cite>

## 目录

1. [文档目标与适用范围](#文档目标与适用范围)
2. [项目结构中的相关位置](#项目结构中的相关位置)
3. [site_scope 的数据库语义](#site_scope-的数据库语义)
4. [qms_site_allowed 的事务级可见性计算](#qms_site_allowed-的事务级可见性计算)
5. [数据表策略分类与可见性推导](#数据表策略分类与可见性推导)
6. [登录函数与 qms_app 角色授权](#登录函数与-qms_app-角色授权)
7. [当前请求站点限制的注入路径](#当前请求站点限制的注入路径)
8. [迁移、策略表达式与端到端验证](#迁移策略表达式与端到端验证)
9. [排障指南](#排障指南)
10. [结论](#结论)

## 文档目标与适用范围

本文面向多租户、多工厂的 QMS 数据隔离需求。平台需要保证：

- `site_scope` 是 actors 行上的一种附加业务边界，不会替代 `tenant_id`。
- 空数组表示“不限制”，因此默认行为保持向后兼容。
- `app.allowed_sites` session 设置在每个事务内逐条评估可见性。
- 带独立 `site_id` 的表和通过外键继承父记录站点的表使用不同但可衔接的策略写法。
- `qms_login_lookup` 和 `qms_session_resolve` 返回 `site_scope`，由服务端在服务进程中完成边界传播。
- 前端不构造站点上下文；只有认证后的服务端可以决定 `Allowed sites`。

## 项目结构中的相关位置

| 关注点 | 仓库位置 |
|---|---|
| actors、source_records、quality_events、genealogy_lots、genealogy_edges 等核心表 | [platform_core.sql](file://migrations/20261205000001_platform_core.sql) |
| site_scope 列、RLS 重写、SECURITY DEFINER 函数、qms_app 授权 | [site_scope.sql](file://migrations/20261205000013_site_scope.sql) |
| genealogy_lots 与 genealogy_edges 索引 | [genealogy.sql](file://migrations/20261205000010_genealogy.sql) |
| AuthContext 中 site_scope 字段及其来源 | [auth.rs](file://crates/qms-api/src/auth.rs) |
| `app.tenant_id` 与 `app.allowed_sites` 的设置 | [db.rs](file://crates/qms-api/src/db.rs) |
| 认证中间件提取 site_scope 并进入请求作用域 | [middleware.rs](file://crates/qms-api/src/middleware.rs) |
| 前端 Session Provider 与登录流程 | [session.tsx](file://apps/web/src/shared/auth/session.tsx) |
| 单站点可见性测试 | [site_scope.rs](file://crates/qms-api/tests/site_scope.rs) |
| 管理员配置、拒绝审计与 dry run 测试 | [site_scope_admin.rs](file://crates/qms-api/tests/site_scope_admin.rs) |
| E2E 对账号、读取、写入、导出、附件及审计的综合断言 | [site-scope.spec.ts](file://apps/web/e2e/site-scope.spec.ts) |

```mermaid
flowchart LR
    Subgraph_A["数据库层<br/>actors.site_scope"]
    Subgraph_B["会话函数层<br/>qms_login_lookup、qms_session_resolve"]
    Subgraph_C["服务认证层<br/>AuthContext.site_scope"]
    Subgraph_D["事务层<br/>app.allowed_sites"]
    Subgraph_E["数据库安全层<br/>qms_site_allowed 与 RLS"]

    Subgraph_A --> Subgraph_B
    Subgraph_B --> Subgraph_C
    Subgraph_C --> Subgraph_D
    Subgraph_D --> Subgraph_E
```

**图表来源**
- [site_scope.sql:5-30](file://migrations/20261205000013_site_scope.sql#L5-L30)
- [site_scope.sql:82-190](file://migrations/20261205000013_site_scope.sql#L82-L190)
- [auth.rs:20-40](file://crates/qms-api/src/auth.rs#L20-L40)
- [db.rs:20-50](file://crates/qms-api/src/db.rs#L20-L50)
- [site_scope.sql:32-60](file://migrations/20261205000013_site_scope.sql#L32-L60)

**章节来源**
- [platform_core.sql:37-68](file://migrations/20261205000001_platform_core.sql#L37-L68)
- [site_scope.sql:5-60](file://migrations/20261205000013_site_scope.sql#L5-L60)

## site_scope 的数据库语义

`site_scope` 是 actors 表的 `text[]` 列，初始值为空数组，不能为 NULL。

空数组表示该账户覆盖整个租户。非空数组表示该账户只允许访问指定站点。这种设计让旧部署在不修改任何配置时继续保持原有行为。

`site_scope` 不是查询过滤参数，也不是请求头或前端能力。它属于演员主数据的租户配置项。更新该列由具备租户质量权威能力的管理员接口执行，而非 Actor 自改。

在平台初始化迁移中，`actors` 表已有 `id`、`tenant_id`、`kind`、`display_name`、`email`、`max_gate`、`roles`、`allowed_source_systems`、`is_demo`、`active` 等字段。站点范围迁移在此基础上追加 `site_scope text[] NOT NULL DEFAULT '{}'`。

| 属性 | 值 |
|---|---|
| 列名 | `site_scope` |
| 所属表 | `actors` |
| 类型 | `text[]` |
| NULL | 不允许 |
| 默认值 | 空数组 |
| 空数组语义 | 访问本租户所有站点 |
| 非空数组语义 | 仅允许出现在 `app.allowed_sites` 中的站点 |
| 是否租户边界 | 否，仅为租户内部边界 |
| 是否可被 Actor 自行修改 | 否，需管理员接口且通过审计 |

```mermaid
classDiagram
    class actors {
        +uuid id
        +uuid tenant_id
        +text kind
        +text display_name
        +text email
        +text max_gate
        +text[] roles
        +text[] allowed_source_systems
        +boolean is_demo
        +boolean active
        +datetime created_at
        +text[] site_scope
    }

    class sessions {
        +uuid id
        +uuid tenant_id
        +uuid actor_id
        +text token_hash
        +datetime issued_at
        +datetime expires_at
        +datetime revoked_at
    }

    class source_records {
        +uuid id
        +uuid tenant_id
        +text source_system
        +text source_record_id
        +integer current_version
        +text site_id
        +text object_type
        +uuid object_id
        +string latest_payload_hash
        +datetime created_at
        +datetime updated_at
    }

    actors ||--o{ sessions : "actor_id"
    actors ||--o{ source_records : "间接可见"
```

**图表来源**
- [platform_core.sql:55-68](file://migrations/20261205000001_platform_core.sql#L55-L68)
- [platform_core.sql:69-88](file://migrations/20261205000001_platform_core.sql#L69-L88)
- [platform_core.sql:104-117](file://migrations/20261205000001_platform_core.sql#L104-L117)
- [site_scope.sql:15-17](file://migrations/20261205000013_site_scope.sql#L15-L17)

**章节来源**
- [site_scope.sql:5-20](file://migrations/20261205000013_site_scope.sql#L5-L20)
- [platform_core.sql:55-68](file://migrations/20261205000001_platform_core.sql#L55-L68)

## qms_site_allowed 的事务级可见性计算

`qms_site_allowed(site)` 是一个 SQL 函数，用于判断某个站点是否在当前会话允许集合中。它读取 session 变量 `app.allowed_sites`。

该函数的核心逻辑是：

1. 如果 `app.allowed_sites` 不存在或为空字符串，则直接返回 true。
2. 否则将逗号分隔字符串拆成文本数组。
3. 判断传入站点是否出现在数组中。
4. 没有匹配则返回 false。

这意味着站点边界是纯运行时条件，不在应用代码中写死，也不随连接池复用发生跨请求泄漏。真正的绑定发生在事务开启阶段。

`begin_tenant` 在 `BEGIN` 之后依次执行两条会话级设置：

| 会话变量 | 数据来源 | 用途 |
|---|---|---|
| `app.tenant_id` | `begin_tenant` 的参数 `tenant_id` | 主租户隔离条件 |
| `app.allowed_sites` | `ALLOWED_SITES` task-local 的值，若未设置则为空列表 | 站点隔离条件 |

`ALLOWED_SITES` 定义为 tokio task-local `Vec<String>`。`current_site_scope()` 可以读取当前任务范围内的站点列表。`auth_middleware` 在完成身份解析后，把 `context.site_scope` 传给 `ALLOWED_SITES.scope(...)`，随后交给下游 handler。

因此，RLS 并不直接从 `actors.site_scope` 做逐行 lookup，而是在事务开始阶段一次性取得当前 Actor 的 `site_scope`，再作为本次事务内的静态边界。这样既能避免查询计划缓存误用错误 session 变量的风险，也让 `USING` 表达式保持简单稳定。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Middleware as "认证中间件"
    participant Auth as "AuthContext"
    participant DbTx as "begin_tenant"
    participant Policy as "qms_site_allowed"
    participant Table as "source_records 等表"

    Client->>Middleware: 携带 bearer token 的请求
    Middleware->>Auth: resolve_token
    Auth->>DbTx: 查询 sessions / actors
    DbTx-->>Auth: 返回 site_scope
    Middleware->>Middleware: ALLOWED_SITES.scope(site_scope)
    Client->>DbTx: 业务查询或写入
    DbTx->>DbTx: set_config app.tenant_id
    DbTx->>DbTx: set_config app.allowed_sites
    DbTx->>Policy: 调用 USING 表达式
    Policy-->>Table: 决定是否可见
    Table-->>Client: 符合边界的行集合
```

**图表来源**
- [site_scope.sql:32-42](file://migrations/20261205000013_site_scope.sql#L32-L42)
- [db.rs:20-50](file://crates/qms-api/src/db.rs#L20-L50)
- [middleware.rs:160-230](file://crates/qms-api/src/middleware.rs#L160-L230)

**章节来源**
- [site_scope.sql:32-42](file://migrations/20261205000013_site_scope.sql#L32-L42)
- [db.rs:20-50](file://crates/qms-api/src/db.rs#L20-L50)
- [middleware.rs:160-230](file://crates/qms-api/src/middleware.rs#L160-L230)

## 数据表策略分类与可见性推导

### 第一类：含独立 site_id 的表

这类表直接在数据行上存储站点标识。因此策略必须同时检查租户和站点。

| 表 | 站点列 | 租户列 | 策略基础逻辑 |
|---|---|---|---|
| `source_records` | `site_id` | `tenant_id` | 必须满足租户相等且站点受允许 |
| `quality_events` | `site_id` | `tenant_id` | 必须满足租户相等且站点受允许 |
| `genealogy_lots` | `site_id` | `tenant_id` | 必须满足租户相等且站点受允许 |
| `genealogy_edges` | `from_site_id`、`to_site_id` | `tenant_id` | 两端站点都必须受允许 |

`genealogy_edges` 的特殊之处在于一条边会跨越起点和终点两个站点。策略在 `USING` 和 `WITH CHECK` 中都要求两端均被允许。这样可以防止一条消费、拆分或混合边绕过另一个站点的隔离。

`genealogy_lots` 还额外维护了 `(tenant_id, site_id, lot_ref)` 唯一索引，使同一工厂内相同批号不会被合并。这与站点范围相互补充：唯一约束解决工厂内身份问题，站点边界解决跨租户访问问题。

### 第二类：继承父记录的表

这些表自身不保存站点列，而是通过外键连接到已受 RLS 保护的父记录。策略只需确认父记录对本事务可见。

| 表 | 继承方式 | 策略基础逻辑 |
|---|---|---|
| `source_record_versions` | `source_record_id → source_records.id` | `EXISTS` 子查询校验父记录存在于同租户 |
| `quality_event_source_links` | `event_id → quality_events.id` | `EXISTS` 子查询校验父事件存在 |
| `event_revisions` | `event_id → quality_events.id` | `EXISTS` 子查询校验父事件存在 |
| `containment_actions` | `event_id → quality_events.id` | `EXISTS` 子查询校验父事件存在 |
| `containment_acks` | `action_id → containment_actions.id` | `EXKSIST` 子查询校验父操作存在 |
| `capas` | `event_id → quality_events.id` | `event_id` 为空时可作为租户级记录 |

继承模式的关键保障是“父不可见即子不可见”。因为父记录已经通过 `tenant_id = qms_current_tenant()` 加上 `qms_site_allowed` 保护，子表只要证明父记录在当前上下文中存在，就无需再次重复站点判断。这减少了冗余站点计算，也让历史版本链保持正确可见性。

`capas` 是唯一显式区分“无事件 CAPA”的场景。其策略允许 `event_id IS NULL`，此时该行被视为租户级别记录，不再依赖事件可见性。这是一个有意的设计例外，需要单独理解。

### 可见性组合规则

可用布尔形式概括：

- `tenants`、`actors`、`sessions`、`audit_records` 等管理型表按 `tenant_id` 隔离。
- 独立站点表按 `tenant_id AND qms_site_allowed(站点列)` 隔离。
- 边缘表同时约束入口站点和出口站点。
- 子记录表通过 `EXISTS` 引用父记录的同租户父行。
- 不含 `site_id` 的管理表不参与站点过滤，因此系统账户仍可正常采集不受限数据。

```mermaid
flowchart TD
    Start["进入查询或写入"] --> TenantCheck["tenant_id = qms_current_tenant()"]
    TenantCheck --> HasSiteCol{"表是否有独立 site_id？"}

    HasSiteCol -->|是| SiteCheck["qms_site_allowed(site_id)"]
    HasSiteCol -->|否| ParentCheck{"表是否有可见父记录？"}

    SiteCheck --> EdgesCheck{"是否是 genealogy_edges？"}
    EdgesCheck -->|是| BothSites["from_site_id 与 to_site_id 都允许"]
    EdgesCheck -->|否| AllowRow["允许当前行"]
    BothSites --> AllowRow

    ParentCheck -->|是| AllowChild["允许当前子记录"]
    ParentCheck -->|否| Deny["隐藏或删除失败"]

    Deny --> End(["结束"])
    AllowRow --> End
    AllowChild --> End
```

**图表来源**
- [site_scope.sql:44-160](file://migrations/20261205000013_site_scope.sql#L44-L160)
- [genealogy.sql:14-60](file://migrations/20261205000010_genealogy.sql#L14-L60)
- [platform_core.sql:104-220](file://migrations/20261205000001_platform_core.sql#L104-L220)

**章节来源**
- [site_scope.sql:44-160](file://migrations/20261205000013_site_scope.sql#L44-L160)
- [genealogy.sql:14-60](file://migrations/20261205000010_genealogy.sql#L14-L60)
- [platform_core.sql:104-220](file://migrations/20261205000001_platform_core.sql#L104-L220)

## 登录函数与 qms_app 角色授权

`qms_login_lookup(email)` 原本只返回账户基本信息。站点范围迁移重新创建该函数，并在结果集中追加 `site_scope`。这样登录流程可以在第一次查找时直接获得 Actor 允许的站点集合。

`qms_session_resolve(token_hash)` 同样被重新定义，除了从 `sessions` 取出过期时间之外，也关联 `actors` 并返回 `site_scope`。它在 `WHERE` 中排除已被撤销的会话，并对已过期会话和服务端其他层进行二次拒绝处理。

这两个函数都是 `SECURITY DEFINER`。这是必要的，因为调用它们时可能还没有完整的租户上下文，而它们需要在 `public` schema 中直接访问 `actors` 和 `sessions`。

迁移最后以幂等方式向 `qms_app` 授予以下执行权限：

| 对象 | 授权内容 |
|---|---|
| `qms_site_allowed(text)` | `EXECUTE` |
| `qms_login_lookup(text)` | `EXECUTE` |
| `qms_session_resolve(text)` | `EXECUTE` |

这个授权块放在 `DO $$ BEGIN ... END $$;` 中，并使用 `IF EXISTS (SELECT 1 FROM pg_roles WHERE rolname = 'qms_app')` 判断角色是否存在。这样不会影响尚未创建 `qms_app` 的部署环境。

原始平台迁移中也定义了同名函数，但结果列较少，没有 `site_scope`。站点范围迁移覆盖了这些函数定义，从而统一了函数签名。若未来新增结果列，必须确保两端函数同步变更。

```mermaid
flowchart LR
    Input["输入邮箱或令牌哈希"] --> Login["qms_login_lookup"]
    Input --> Resolve["qms_session_resolve"]
    Login --> ReturnScope["actor + site_scope"]
    Resolve --> ReturnScope
    ReturnScope --> AppRole["qms_app 角色拥有 EXECUTE 权限"]
```

**图表来源**
- [site_scope.sql:82-190](file://migrations/20261205000013_site_scope.sql#L82-L190)
- [platform_core.sql:478-566](file://migrations/20261205000001_platform_core.sql#L478-L566)

**章节来源**
- [site_scope.sql:82-198](file://migrations/20261205000013_site_scope.sql#L82-L198)
- [platform_core.sql:478-566](file://migrations/20261205000001_platform_core.sql#L478-L566)

## 当前请求站点限制的注入路径

服务端注入分为三步：函数返回、中间件收集、事务绑定。

第一步，登录或服务端固定 Actor 加载时必须读取 `site_scope`。人类会话走 `qms_session_resolve`，Agent 和 source system 固定 Actor 走 `load_fixed_actor`。两者最终都会把站点数组放入 `AuthContext.site_scope`。

第二步，认证中间件在 `resolve_token` 成功后，把 `context.site_scope` 克隆进任务本地变量 `ALLOWED_SITES`，然后进入下游 handler。请求头不允许 caller 控制 `x-tenant-id` 和 `x-actor-id`，站点同理也不能来自上游请求。

第三步，`begin_tenant` 在 `BEGIN` 时把 `app.tenant_id` 和 `app.allowed_sites` 写入 session。前者来自 `begin_tenant` 参数，后者来自 `ALLOWED_SITES`。事务结束后，RLS 通过 `qms_current_tenant()` 与 `qms_site_allowed` 完成实际过滤。

```mermaid
flowchart TD
    Token["客户端 bearer token"] --> Resolve["resolve_token"]
    Resolve --> Context["AuthContext.site_scope"]
    Context --> ScopeSet["ALLOWED_SITES.scope"]
    ScopeSet --> BeginTenant["begin_tenant"]
    BeginTenant --> AppTenant["set_config app.tenant_id"]
    BeginTenant --> AppSites["set_config app.allowed_sites"]
    AppSites --> Rls["qms_site_allowed 与 RLS 生效"]
```

**图表来源**
- [auth.rs:20-40](file://crates/qms-api/src/auth.rs#L20-L40)
- [auth.rs:110-190](file://crates/qms-api/src/auth.rs#L110-L190)
- [auth.rs:190-300](file://crates/qms-api/src/auth.rs#L190-L300)
- [middleware.rs:200-230](file://crates/qms-api/src/middleware.rs#L200-L230)
- [db.rs:34-50](file://crates/qms-api/src/db.rs#L34-L50)

**章节来源**
- [auth.rs:20-40](file://crates/qms-api/src/auth.rs#L20-L40)
- [auth.rs:110-300](file://crates/qms-api/src/auth.rs#L110-L300)
- [middleware.rs:200-230](file://crates/qms-api/src/middleware.rs#L200-L230)
- [db.rs:34-50](file://crates/qms-api/src/db.rs#L34-L50)

## 迁移、策略表达式与端到端验证

站点范围迁移包含四个关键部分：

1. 为 `actors` 添加 `site_scope text[] NOT NULL DEFAULT '{}'`。
2. 定义 `qms_site_allowed(site text)`。
3. 删除旧租户隔离策略并重建各表的 RLS 策略。
4. 重新定义 `qms_login_lookup` 和 `qms_session_resolve`，同时授予 `qms_app` 执行权限。

独立站点表的策略共用同一模板：

`USING (tenant_id = qms_current_tenant() AND qms_site_allowed(site_id))`  
`WITH CHECK (tenant_id = qms_current_tenant() AND qms_site_allowed(site_id))`

`genealogy_edges` 的策略在 `USING` 和 `WITH CHECK` 中分别对 `from_site_id` 与 `to_site_id` 调用 `qms_site_allowed`。

子记录表采用 `EXISTS` 引用父表：

`USING (tenant_id = qms_current_tenant() AND EXISTS (SELECT 1 FROM parent_table p WHERE p.id = child.table.parent_id AND p.tenant_id = child.table.tenant_id))`

`capas` 则在 `EXISTS` 外部增加 `event_id IS NULL OR ...` 分支，从而允许无事件的 CAPA 作为租户级数据存在。

端到端测试覆盖三种重要情形：

| 测试场景 | 断言要点 |
|---|---|
| 单站点可见性 | 限制后 QA 只能看到 SITE-A；SITE-B 查询显示 404；导出也不会包含 SITE-B |
| 附件边界 | 受限账号无法新建指向另一站点的附件；原来已在另一站点归档的证据对该账号不再列出 |
| 源系统不受限 | source-token 仍能读取原本受站点限制的数据 |

管理员迁移测试进一步验证：

| 管理场景 | 预期结果 |
|---|---|
| 租户质量负责人设置站点范围 | 成功并生成 `ACTOR_SITE_SCOPE_SET` |
| 普通 QA 尝试自改 | 返回 403 且错误码为 `SITE_SCOPE_ADMIN_ONLY` |
| Agent 或 source-token 调用 | 返回 403 且错误码为 `SITE_SCOPE_HUMAN_ONLY` |
| 管理者试图修改自己 | 返回 403 且错误码为 `SITE_SCOPE_SELF_CHANGE_REFUSED` |
| 未知 actor | 返回 404 且错误码为 `ACTOR_NOT_FOUND` |
| dry_run | 返回 `dry_run=true`，不写入审计链 |
| 拒绝总计数 | 每个拒绝产生 `SECURITY_SITE_SCOPE_REJECTED` |
| 原因留空或站点为空 | 返回不可处理实体错误 |
| 已限定范围的管理者仍无法管理 | 返回 403 且错误码为 `SITE_SCOPE_CALLER_SCOPED` |

前端本身不需要承担站点注入职责。`SessionProvider` 负责持有 token、恢复当前 Actor 状态并提供登录、登出方法。实际的租户与站点约束由服务端中间件和数据库共同完成。

```mermaid
sequenceDiagram
    participant Admin as "管理员"
    participant Api as "Actor 站点范围接口"
    participant Kernel as "内核鉴权"
    participant Audit as "审计链"

    Admin->>Api: POST /actors/{id}/site-scope
    Api->>Kernel: 检查 Human + 租户权威 + 非自我修改
    alt 批准
        Kernel-->>Admin: 返回新 site_scope
        Kernel->>Audit: 记录 ACTOR_SITE_SCOPE_SET
    else 拒绝
        Kernel-->>Admin: FORBIDDEN
        Kernel->>Audit: 记录 SECURITY_SITE_SCOPE_REJECTED
    end
```

**图表来源**
- [site_scope_admin.rs:20-234](file://crates/qms-api/tests/site_scope_admin.rs#L20-L234)
- [site-scope.spec.ts:1-85](file://apps/web/e2e/site-scope.spec.ts#L1-L85)

**章节来源**
- [site_scope.sql:1-198](file://migrations/20261205000013_site_scope.sql#L1-L198)
- [site_scope.rs:1-220](file://crates/qms-api/tests/site_scope.rs#L1-L220)
- [site_scope_admin.rs:1-234](file://crates/qms-api/tests/site_scope_admin.rs#L1-L234)
- [site-scope.spec.ts:1-85](file://apps/web/e2e/site-scope.spec.ts#L1-L85)

## 排障指南

当发现“某站点数据查询为空”时，可按以下顺序排查。

### 常见原因一：Actor 被限定到其它站点

若 `actors.site_scope` 为 `['SITE-A']`，那么该账户在后续事务中 `app.allowed_sites` 就是 `SITE-A`。原本在 `SITE-B` 的数据会被 RLS 隐藏。

验证步骤：

1. 检查对应租户下该 email 对应的 `site_scope` 值。
2. 确认查询使用的 token 来自该 Actor。
3. 确认当前事务确实设置了 `app.allowed_sites`。
4. 查看该 token 是否在限制设置之后继续使用旧连接。

### 常见原因二：`app.allowed_sites` 未被设置

如果某些业务代码直接打开事务但没有调用 `begin_tenant`，`app.tenant_id` 和 `app.allowed_sites` 可能缺失。此时 `qms_current_tenant()` 可能返回空值，所有租户隔离策略可能不成立或出现不可见的异常行为。

建议优先在每次读取或写入前使用事务包装器，而不是手动执行 `set_config`。

### 常见原因三：genealogy_edges 两端站点不一致

`genealogy_edges` 要求 `from_site_id` 和 `to_site_id` 都在允许站点中。如果 Actor 只覆盖 `from` 站点，而边另一端位于 `to` 站点，该边将不可见。这也是“能看到批次却看不到转换关系”的典型原因。

### 常见原因四：父记录不可见导致子记录全部隐藏

`source_record_versions`、`event_revisions`、`containment_actions`、`containment_acks` 都通过 `EXISTS` 引用父记录。如果父记录因站点原因不可见，子记录也会不可见。

这种情况通常不是 bug，而是正确的继承可见性。应检查外层聚合查询是否能定位到父记录。

### 常见原因五：CAPA 无事件时的特殊行为

`capas.event_id IS NULL` 的行仍然对租户内其他用户可见。若希望某个 CAPA 完全受事件站点限制，必须为它设置有效的 `event_id`。

### 常见原因六：admin 接口被已限定的管理者调用

即使该人是租户质量负责人，只要其 `site_scope` 非空，就不能调用站点范围管理接口。测试明确要求该场景返回 `SITE_SCOPE_CALLER_SCOPED`。因此排障时应先检查调用者自己的站点限制。

### 常见原因七：函数或授权缺失

如果 `qms_site_allowed`、`qms_login_lookup`、`qms_session_resolve` 未执行完整站点范围迁移，可能出现函数列数不一致、`site_scope` 取不到、或 `qms_app` 缺少 `EXECUTE` 的情况。

建议在部署脚本中将站点范围迁移置于基础平台迁移之后，并以幂等方式执行。

### 快速诊断清单

| 症状 | 首要怀疑点 |
|---|---|
| 全租户都能查到但限流后查不到 | `site_scope` 非空 |
| 列表有行但按 id 获取 404 | RLS 隐藏了具体行 |
| 事件有行但附件、修订不可见 | `EXISTS` 父记录不可见 |
| 批次链中有节点，没有边 | `genealogy_edges` 一端或两端站点不受允许 |
| 管理 API 返回 403 但不影响数据查询 | 调用者自身也被限定 |
| 旧登录路径读不到新列 | 需要重新部署并完成站点范围迁移 |
| 查询突然变空但未改配置 | 确认事务中 `app.allowed_sites` 是否由最新 `AuthContext` 注入 |

**章节来源**
- [site_scope.rs:1-220](file://crates/qms-api/tests/site_scope.rs#L1-L220)
- [site_scope_admin.rs:1-234](file://crates/qms-api/tests/site_scope_admin.rs#L1-L234)
- [site_scope.sql:32-198](file://migrations/20261205000013_site_scope.sql#L32-L198)
- [db.rs:34-50](file://crates/qms-api/src/db.rs#L34-L50)

## 结论

QMS 的站点范围是一种租户内部边界，它建立在已有的租户边界之上，而非替代租户边界。`site_scope` 默认空数组意味着未配置时行为完全向后兼容。

真正起约束作用的并不是 `actors.site_scope` 这一列的瞬时值，而是认证阶段读取到的值被固化到当前事务的 `app.allowed_sites`。`qms_site_allowed` 负责根据该 session 变量进行逐行判断。

独立站点表通过 `qms_site_allowed(site_id)` 强制检查；`genealogy_edges` 额外检查起点和终点。继承子表通过 `EXISTS` 父记录复用可见性，避免重复站点计算。`capas` 保留无事件的租户级例外。`qms_login_lookup` 和 `qms_session_resolve` 作为 `SECURITY DEFINER` 函数输出 `site_scope`，由服务端的 `AuthContext`、`ALLOWED_SITES` 和 `begin_tenant` 形成完整传播链路。

排障时应先区分“租户边界、站点边界、父记录边界”三类原因，再结合管理员接口、审计日志、函数授权和 session 变量逐一确认。