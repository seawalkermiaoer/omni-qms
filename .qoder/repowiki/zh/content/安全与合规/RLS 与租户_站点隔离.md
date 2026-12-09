# RLS 与租户/站点隔离

<cite>
**本文引用的文件**   
- [20261205000001_platform_core.sql](file://migrations/20261205000001_platform_core.sql)
- [20261205000013_site_scope.sql](file://migrations/20261205000013_site_scope.sql)
- [db.rs](file://crates/qms-api/src/db.rs)
- [auth.rs](file://crates/qms-api/src/auth.rs)
- [middleware.rs](file://crates/qms-api/src/middleware.rs)
- [rls_isolation.rs](file://crates/qms-api/tests/rls_isolation.rs)
- [site_scope.rs](file://crates/qms-api/tests/site_scope.rs)
</cite>

## 目录

1. [设计目标](#设计目标)
2. [租户会话变量机制](#租户会话变量机制)
3. [站点作用域约束](#站点作用域约束)
4. [表级隔离策略](#表级隔离策略)
5. [登录与会话解析函数](#登录与会话解析函数)
6. [请求到数据的访问流](#请求到数据的访问流)
7. [误配风险清单](#误配风险清单)
8. [调试与常见错误](#调试与常见错误)
9. [迁移 SQL 引用](#迁移-sql引用)
10. [结论](#结论)

### 设计目标

该平台在数据库层同时使用 PostgreSQL Row Level Security、事务级会话变量和服务器端身份中间件，实现两层隔离：

| 隔离边界 | 判断依据 | 主要载体 |
|---|---|---|
| 租户边界 | `app.tenant_id` 会话变量与每行的 `tenant_id` | `qms_current_tenant()`、`*_tenant_isolation` 策略 |
| 站点边界 | `app.allowed_sites` 会话变量与 Actor 的 `site_scope` | `qms_site_allowed(site)` |
| 调用方身份 | HTTP Bearer Token 或服务端配置 token | `resolve_token`、中间件 |
| 账户数据 | `actors.site_scope` | 登录与会话查询结果 |

设计文档明确指出：每个租户表都携带 `tenant_id`，并通过行级安全保护；应用以非 superuser 角色连接；租户只能在经过认证的服务器端上下文中按事务设置。这种“服务端负责身份和租户、PostgreSQL 负责强制隔离”的组合避免了仅靠业务代码过滤的风险。

RLS 只保护数据库访问通道。它并不阻止未认证的外部直接发起请求，也不负责判定 Actor 的业务权限、门禁等级或审计记录生成；这些职责分别由 Axum 中间件、`AuthContext`、内核授权以及附加触发器共同承担。

**章节来源**
- [platform_core.sql:1-12](file://migrations/20261205000001_platform_core.sql#L1-L12)
- [rls_isolation.rs:1-6](file://crates/qms-api/tests/rls_isolation.rs#L1-L6)
- [site_scope.rs:1-6](file://crates/qms-api/tests/site_scope.rs#L1-L6)

### 租户会话变量机制

#### `qms_current_tenant()`

该函数读取会话配置 `app.tenant_id`，并在值为空或非 UUID 时返回 `NULL`，从而让基于 `tenant_id = qms_current_tenant()` 的策略匹配失败。返回 `NULL` 是关键语义：任何没有显式设置租户的事务都不会隐式看到整张表，而是遵循 RLS “默认拒绝”的规则。

| 输入场景 | 行为 | 隔离效果 |
|---|---|---|
| 已设置合法 UUID | 返回该 tenant_id | 只能看到同租户行 |
| 设置为空字符串 | 返回 NULL | 读操作不返回任意行 |
| 设置为非法 UUID | 捕获异常并返回 NULL | 写操作的 `WITH CHECK` 同样失败 |
| 完全未设置 | `current_setting` 缺省选项使函数静默得到 NULL | 所有无策略显式允许的行被隐藏 |

#### `begin_tenant`

`begin_tenant` 是服务端的唯一租户入口。它先开启事务，再以事务作用域配置方式写入 `app.tenant_id`，随后把 `ALLOWED_SITES` tokio task-local 中的站点列表以逗号拼接为 `app.allowed_sites`。两者都是当前会话可见的配置，不会随跨进程调用传播。

```mermaid
flowchart TD
    Start["调用 begin_tenant(tenant_id)"] --> BeginTx["开始事务"]
    BeginTx --> SetTenant["set_config<br/>app.tenant_id"]
    SetTenant --> ReadSiteScope["读取 ALLOWED_SITES task-local"]
    ReadSiteScope --> JoinSites["将站点列表以逗号拼接"]
    JoinSites --> SetAllowed["set_config<br/>app.allowed_sites"]
    SetAllowed --> ReturnTx["返回受租户保护的事务"]
```

**图表来源**
- [db.rs:28-52](file://crates/qms-api/src/db.rs#L28-L52)

`current_site_scope()` 允许上游在创建事务前决定当前请求是否应缩小站点范围；若未设置，则为空向量，拼成空字符串，并使 `qms_site_allowed` 进入整租户模式。

**章节来源**
- [platform_core.sql:15-31](file://migrations/20261205000001_platform_core.sql#L15-L31)
- [db.rs:12-52](file://crates/qms-api/src/db.rs#L12-L52)
- [rls_isolation.rs:63-90](file://crates/qms-api/tests/rls_isolation.rs#L63-L90)

### 站点作用域约束

#### `app.allowed_sites` 与 `qms_site_allowed`

`app.allowed_sites` 来自 Actor 的 `site_scope text[]`。迁移中把该列添加到 `actors` 表并设置默认空数组；空数组表示“未配置”，即该 Actor 覆盖整个租户。这是保持向后兼容的设计决策：部署初期可以不配置站点，而行为仍等同于原有单租户表现。

`qms_site_allowed(site)` 的执行规则如下：

```mermaid
flowchart TD
    Start["传入 site 值"] --> ReadConfig["读取 app.allowed_sites"]
    ReadConfig --> NullCheck{"是否为空？"}
    NullCheck -->|"空或未设置"| AllowAll["返回 true"]
    NullCheck -->|"存在值"| Split["按逗号拆分为数组"]
    Split --> Match{"site 是否在数组中？"}
    Match -->|"是"| Allow["返回 true"]
    Match -->|"否"| Deny["返回 false"]
```

**图表来源**
- [site_scope.sql:10-22](file://migrations/20261205000013_site_scope.sql#L10-L22)
- [db.rs:37-47](file://crates/qms-api/src/db.rs#L37-L47)

关键结论：

- 空 `site_scope` 不是“禁止访问”，而是“允许租户内全部站点”。
- 非空 `site_scope` 严格按逗号分隔字符串匹配 `site_id`。
- 该匹配发生在每个 RLS `USING` 和 `WITH CHECK` 子句中，因此无法通过绕过 `SELECT` 的条件来绕过插入限制。

测试表明，Actor 从未受限变为受限后，同一会话对另一个站点的记录会返回 `NOT_FOUND`；可访问记录不受影响；作为平台元数据的同步源系统 token 不受站点作用域限制。

**章节来源**
- [site_scope.sql:1-22](file://migrations/20261205000013_site_scope.sql#L1-L22)
- [site_scope.rs:51-133](file://crates/qms-api/tests/site_scope.rs#L51-L133)
- [site_scope.rs:180-210](file://crates/qms-api/tests/site_scope.rs#L180-L210)

### 表级隔离策略

所有核心表都先执行 `ENABLE ROW LEVEL SECURITY`，再创建名为 `*_tenant_isolation` 的策略。平台核心迁移用循环语句批量启用 RLS，并在 `tenants` 上使用基于 `id` 的租户映射策略；站点细化策略则集中在站点作用域迁移中。

| 表 | 策略名称 | 租户判断 | 站点或父级判断 | 继承机制 |
|---|---|---|---|---|
| `source_records` | `source_records_tenant_isolation` | `tenant_id` 相等 | 直接比较 `site_id` | 无 |
| `quality_events` | `quality_events_tenant_isolation` | `tenant_id` 相等 | 直接比较 `site_id` | 无 |
| `genealogy_lots` | `genealogy_lots_tenant_isolation` | `tenant_id` 相等 | 直接比较 `site_id` | 无 |
| `genealogy_edges` | `genealogy_edges_tenant_isolation` | `tenant_id` 相等 | `from_site_id` 与 `to_site_id` 均须允许 | 无 |
| `source_record_versions` | `source_record_versions_tenant_isolation` | `tenant_id` 相等 | `EXISTS source_records` | 子行依赖父行可见性 |
| `quality_event_source_links` | `quality_event_source_links_tenant_isolation` | `tenant_id` 相等 | `EXISTS quality_events` | 子行依赖父行可见性 |
| `event_revisions` | `event_revisions_tenant_isolation` | `tenant_id` 相等 | `EXISTS quality_events` | 子行依赖父行可见性 |
| `containment_actions` | `containment_actions_tenant_isolation` | `tenant_id` 相等 | `EXISTS quality_events` | 子行依赖父行可见性 |
| `containment_acks` | `containment_acks_tenant_isolation` | `tenant_id` 相等 | `EXISTS containment_actions` | 二级子行继承父级可见性 |
| `capas` | `capas_tenant_isolation` | `tenant_id` 相等 | `event_id IS NULL` 或 `EXISTS quality_events` | 独立事件可为租户级记录 |
| `tenants` | `tenants_tenant_isolation` | `id = qms_current_tenant()` | 不适用 | 按主键映射租户 |
| `object_contracts` | `object_contracts_read` | `true` | 不适用 | 平台级元数据 |

#### 为什么子表使用 `EXISTS parent`

像 `source_record_versions`、`quality_event_source_links`、`event_revisions`、`containment_actions`、`containment_acks` 这类表自身没有独立的 `site_id`，其站点信息完全由父行承担。如果只检查自身的 `tenant_id`，就会发生两种风险：

1. 恶意写入可以在另一租户的父记录上挂子记录。
2. 不可见的父记录仍然可能使其子记录被直接根据外部 ID 查到。

由于父行已经被自身的 `_tenant_isolation` 策略保护，`EXISTS` 子查询复用该保护，使得“不可见父行自然屏蔽所有子行”。这一设计避免了对子表重复编写站点校验逻辑。

`capas` 的特殊之处在于：CAPA 本身可能没有关联事件。因此它的策略允许 `event_id IS NULL` 的场景仍然存在，但一旦指定了 `event_id`，就要求对应的质量事件可见。这既保留跨事件的租户级 CAPA，又防止 CAPA 成为泄露质量事件信息的侧信道。

```mermaid
graph TB
    SourceRecords["source_records<br/>含 site_id"] --> Versions["source_record_versions<br/>无 site_id"]
    QualityEvents["quality_events<br/>含 site_id"] --> EventLinks["quality_event_source_links<br/>无 site_id"]
    QualityEvents --> Revisions["event_revisions<br/>无 site_id"]
    QualityEvents --> ContainmentActions["containment_actions<br/>无 site_id"]
    ContainmentActions --> ContainmentAcks["containment_acks<br/>无 site_id"]
    QualityEvents -.可选关系.--> Capas["capas<br/>event_id 可为空"]
```

**图表来源**
- [site_scope.sql:24-138](file://migrations/20261205000013_site_scope.sql#L24-L138)
- [platform_core.sql:201-271](file://migrations/20261205000001_platform_core.sql#L201-L271)
- [platform_core.sql:350-500](file://migrations/20261205000001_platform_core.sql#L350-L500)

**章节来源**
- [site_scope.sql:24-138](file://migrations/20261205000013_site_scope.sql#L24-L138)
- [platform_core.sql:350-500](file://migrations/20261205000001_platform_core.sql#L350-L500)

### 登录与会话解析函数

#### 为何必须在租户未知阶段运行

登录和会话解析发生在以下三个阶段之前：

1. 密码验证尚未完成；
2. 还没有确定 Actor 属于哪个租户；
3. 还没有决定是否需要为该请求设置 `app.tenant_id`。

如果这些查询走普通用户函数，它们将被 RLS 策略拦截。但由于此时 `app.tenant_id` 未设置，`qms_current_tenant()` 返回 `NULL`，策略会把整张 `actors`、`sessions`、`auth_credentials` 表视为不可见，导致任何人都无法登录。

`SECURITY DEFINER` 解决的是“在身份确认前如何安全读取身份数据”的问题。函数内部通过固定的 `search_path` 访问表，而不继承当前用户的会话上下文所触发的 RLS 行为；Rust 层的 `qms_login_lookup` 和 `qms_session_resolve` 则把这些结果转换为 `AuthContext`，再由后续流程调用 `begin_tenant` 设置租户。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Auth as "认证接口"
    participant SDef as "SECURITY DEFINER 查询"
    participant App as "Rust 认证层"
    participant Tx as "事务与 RLS"

    Client->>Auth: "提交凭证"
    Auth->>SDef: "调用 qms_login_lookup 或 qms_session_resolve"
    SDef-->>Auth: "actor、tenant_id、site_scope 等字段"
    Auth->>Auth: "校验过期状态、活跃性与演示令牌策略"
    Auth->>Tx: "begin_tenant(tenant_id)"
    Tx->>Tx: "设置 app.tenant_id"
    Auth->>Tx: "写入会话或固定 Actor"
    Tx-->>Client: "返回会话结果"
```

**图表来源**
- [platform_core.sql:480-545](file://migrations/20261205000001_platform_core.sql#L480-L545)
- [site_scope.sql:140-190](file://migrations/20261205000013_site_scope.sql#L140-L190)
- [auth.rs:228-270](file://crates/qms-api/src/auth.rs#L228-L270)
- [auth.rs:271-347](file://crates/qms-api/src/auth.rs#L271-L347)

#### 两个函数的完整 Actor 字段集合

| 返回字段 | `qms_login_lookup` | `qms_session_resolve` | 用途 |
|---|---:|---:|---|
| `actor_id` | 是 | 是 | 标识 Actor |
| `tenant_id` | 是 | 是 | 确定租户会话 |
| `kind` | 是 | 是 | Human / Agent / System |
| `display_name` | 是 | 是 | 审计与显示 |
| `max_gate` | 是 | 是 | 门禁等级 |
| `roles` | 是 | 是 | 角色集合 |
| `allowed_source_systems` | 是 | 是 | 允许的源头系统 |
| `site_scope` | 是 | 是 | 站点作用域 |
| `is_demo` | 是 | 是 | 演示凭据控制 |
| `active` | 是 | 是 | Actor 活跃性 |
| `password_hash` | 是 | 否 | 仅用于口令登录 |
| `session_id` | 否 | 是 | 仅用于会话解析 |
| `expires_at` | 否 | 是 | 会话过期控制 |

需要特别注意迁移差异：平台核心初始版本没有包含 `site_scope`，后续站点作用域迁移重新创建了这两个函数，并把 `site_scope` 加入返回结果。因此生产环境部署时必须确保最终生效的 DDL 来自最新的站点作用域迁移，否则服务层拿不到 `site_scope`，站点隔离也会失效。

**章节来源**
- [platform_core.sql:480-545](file://migrations/20261205000001_platform_core.sql#L480-L545)
- [site_scope.sql:140-190](file://migrations/20261205000013_site_scope.sql#L140-L190)
- [auth.rs:228-270](file://crates/qms-api/src/auth.rs#L228-L270)
- [auth.rs:271-347](file://crates/qms-api/src/auth.rs#L271-L347)

### 请求到数据的访问流

```mermaid
flowchart TD
    Request["HTTP 请求"] --> Public{"公开路径？"}
    Public -->|"是"| Next["继续处理"]
    Public -->|"否"| Bearer["提取 Authorization Bearer"]
    Bearer --> HasToken{"有令牌？"}
    HasToken -->|"否"| Unauthorized["返回 401 UNAUTHENTICATED"]
    HasToken -->|"是"| Resolve["resolve_token"]
    Resolve --> FixedOrSession{"固定服务账号或人类会话？"}
    FixedOrSession -->|"固定服务账号"| BuildFixed["load_fixed_actor + site_scope"]
    FixedOrSession -->|"会话"| SessionSql["qms_session_resolve"]
    SessionSql --> Parse["构建 AuthContext"]
    BuildFixed --> Parse
    Parse --> Headers{"是否存在 x-tenant-id 或 x-actor-id？"}
    Headers -->|"是"| CallerReject["返回 CALLER_CONTROLLED_IDENTITY_REJECTED"]
    Headers -->|"否"| MiddlewareNext["进入路由处理器"]
    MiddlewareNext --> TenantTx["begin_tenant + set app.tenant_id / allowed_sites"]
    TenantTx --> Postgres["SQL 执行"]
    Postgres --> Rls["RLS 策略逐行判断"]
    Rls --> Result{"行满足 tenant_id 与 allowed_sites？"}
    Result -->|"是"| Rows["返回本租户数据"]
    Result -->|"否"| Empty["返回 0 行或 NOT_FOUND"]
```

**图表来源**
- [middleware.rs:60-200](file://crates/qms-api/src/middleware.rs#L60-L200)
- [auth.rs:145-270](file://crates/qms-api/src/auth.rs#L145-L270)
- [db.rs:28-52](file://crates/qms-api/src/db.rs#L28-L52)

这个链路有三重拒绝点：

1. 未提供有效 Bearer 时，返回未认证。
2. 请求头试图声明 `x-tenant-id` 或 `x-actor-id` 时，被显式拒绝并记录安全审计。
3. 即使成功进入事务，PostgreSQL 仍会在每一行上再次判断 `tenant_id` 和 `qms_site_allowed`。

测试覆盖了最关键的几种情况：未设置租户上下文时全表为空；租户 A 不能读到租户 B 的数据；向另一租户写入会因 RLS 失败；API 层面同一 ID 在不同租户中返回 404。

**章节来源**
- [middleware.rs:60-200](file://crates/qms-api/src/middleware.rs#L60-L200)
- [rls_isolation.rs:25-200](file://crates/qms-api/tests/rls_isolation.rs#L25-L200)

### 误配风险清单

| 风险 | 原因 | 表现 | 推荐处置 |
|---|---|---|---|
| 忘记在 `begin_tenant` 中设置 `app.tenant_id` | 新业务分支未接入统一事务封装 | 所有表返回 0 行，出现业务上的“空数据”而非明显权限报错 | 确保每条写流程和多数读流程通过 `begin_tenant` |
| 直连数据库时仍带旧租户会话 | 长连接或连接池未刷新会话配置 | 下一个租户的请求误看到上一个租户数据 | 不要在共享连接上长期保留 `set_config`，或在隔离事务中明确设置 |
| 以 superuser 或直接拥有 bypassrls 的连接操作生产数据 | 连接角色具备绕过权限 | RLS 完全不生效，租户/站点隔离形同虚设 | 测试通过 `app_role_is_not_superuser_and_cannot_bypass_rls` 断言 |
| 新表缺少 RLS 启用语句或策略 | 新增实体未纳入批量启用列表 | 租户间数据可互相可见 | 新表需启用 RLS 并提供明确的 `*_tenant_isolation` 策略 |
| 子表缺少 `EXISTS parent` 判断 | 子表只有自身 `tenant_id` 检查 | 其他租户的父行下仍可能出现子记录 | 使用父行可见性推导 |
| `site_scope` 写入格式错误 | 数组元素中含未转义逗号 | 站点匹配把单个站点切分成多个无效值 | 统一在服务层或 ORM 中以数组形式绑定 |
| 迁移未按顺序执行 | 站点作用域迁移未包含 `site_scope` | 登录/会话函数返回的 Actor 字段缺失 | 始终使用迁移工具按序执行 |
| 超管直连修改数据 | 绕过中间件与审计 | 数据变更不可追踪且可绕过站点作用域 | 限制运维脚本的会话租户与对象访问面 |
| 跨租户写入仅传入了远端 `tenant_id` | 业务代码构造了错误的 INSERT | `WITH CHECK` 失败，返回 42501 类错误 | 从已认证 `AuthContext.tenant_id` 取值 |
| 使用 `object_contracts` 开放策略访问私有数据 | 该策略的 `USING/WITH CHECK` 条件为布尔常量 | 平台对象契约对所有登录用户可见 | 不应把租户隐私数据放入该平台元数据表 |

其中最重要的一条是：**`SECURITY DEFINER` 函数可以读取身份信息，但它不是租户隔离措施**。它能帮助系统在租户未知时找到正确的租户，但不能阻止已获取角色的会话跨租户读写业务表。真正的租户与站点隔离必须落在 `*_tenant_isolation` 策略上。

**章节来源**
- [rls_isolation.rs:63-120](file://crates/qms-api/tests/rls_isolation.rs#L63-L120)
- [platform_core.sql:350-500](file://migrations/20261205000001_platform_core.sql#L350-L500)
- [site_scope.sql:24-138](file://migrations/20261205000013_site_scope.sql#L24-L138)

### 调试与常见错误

#### 查看 RLS 策略

优先查询 PostgreSQL 的系统目录：

| 问题 | 建议查询思路 |
|---|---|
| 某表是否启用 RLS | 列出 `pg_class.relrowsecurity` 并筛选目标 schema |
| 表有多少条策略 | 统计 `pg_policies` 中指定 schema 与表名 |
| 策略名称是否与迁移一致 | 检查是否存在 `*_tenant_isolation` |
| 策略是否包含站点条件 | 查看 `policyqual` 中是否出现 `qms_site_allowed` |

测试用例也采用同样的技术路线：先枚举 `public` schema 下的真实表，跳过 `sqlx` 的迁移管理表，然后断言每张表都开启了 RLS 并至少有一条策略。这适合集成测试，但在诊断问题时可直接限定到具体表名。

#### 查看当前租户上下文

可在同一会话中使用 `SHOW app.tenant_id` 或 `SHOW app.allowed_sites`，也可以用 `current_setting('app.tenant_id', true)`。注意：

- `SHOW` 反映当前会话或当前事务的作用域配置。
- 若在连接上直接执行 `SET` 而不是 `set_config(..., true)`，值不会进入事务级配置视图的正确预期位置。
- 调试时应先确认 `app.tenant_id` 是否为目标租户，再确认 `app.allowed_sites` 是否符合预期 Actor 的 `site_scope`。

#### 常见错误

| 错误类型 | 典型含义 | 排查方向 |
|---|---|---|
| `permission denied for table ...` | 通常是 PostgreSQL 角色根本没有该对象的访问权，而不是 RLS 条件 | 检查迁移中授予给 `qms_app` 的 schema 与表权限 |
| `42501` | 自定义触发器阻止更新或删除，或某些资源访问被显式禁止 | 检查 `qms_append_only`、签名校验及 `SIGNATURE_PASSWORD_INVALID` 相关流程 |
| `UNAUTHENTICATED` | 令牌缺失、会话不存在或已过期 | 检查 `resolve_token` 和会话 TTL |
| `CALLER_CONTROLLED_IDENTITY_REJECTED` | 请求头尝试声明租户或 Actor 身份 | 移除 `x-tenant-id`、`x-actor-id` 等业务调用方不应设置的头 |
| `ACTOR_INACTIVE` | 已登录的 Actor 被标记为非活跃 | 检查 `actors.active` 及 `BEGIN TENANT` 前后的身份一致性 |
| `NOT_FOUND` 而不是空结果 | RLS 过滤掉了目标租户或目标站点的单行 | 检查该记录的 `tenant_id`、`site_id` 以及当前 `site_scope` |

`42501` 在这套系统中还承担了双重职责：既是通用权限类错误码空间的一部分，也是 append-only 表触发器的返回码。因此遇到该代码时，应先区分是表级追加保护、会话权限不足，还是租户/站点条件失败。

**章节来源**
- [rls_isolation.rs:25-120](file://crates/qms-api/tests/rls_isolation.rs#L25-L120)
- [platform_core.sql:20-31](file://migrations/20261205000001_platform_core.sql#L20-L31)
- [platform_core.sql:500-566](file://migrations/20261205000001_platform_core.sql#L500-L566)
- [auth.rs:228-347](file://crates/qms-api/src/auth.rs#L228-L347)
- [middleware.rs:120-180](file://crates/qms-api/src/middleware.rs#L120-L180)

### 迁移 SQL 引用

以下片段可作为新增实体时的模板参考。实际迁移应按仓库中的文件组织复制结构。

1. **启用 RLS 并创建基础租户策略：**  
   参见 [platform_core.sql:350-500](file://migrations/20261205000001_platform_core.sql#L350-L500)。新建表后需将其加入 RLS 启用列表，并创建 `tenant_id = qms_current_tenant()` 的基本策略。

2. **为带 `site_id` 的表增加站点作用域：**  
   参见 [site_scope.sql:24-48](file://migrations/20261205000013_site_scope.sql#L24-L48)。模式为“DROP POLICY IF EXISTS + CREATE POLICY”，并用 `qms_site_allowed(site_id)` 同时出现在 `USING` 与 `WITH CHECK` 中。

3. **为继承父行可见性的子表建立策略：**  
   参见 [site_scope.sql:56-124](file://migrations/20261205000013_site_scope.sql#L56-L124)。模式是 `EXISTS (SELECT 1 FROM 父表 WHERE 父表.id = 子表.fk AND 父表.tenant_id = 子表.tenant_id)`。

4. **维护 CAPA 的双态可见性：**  
   参见 [site_scope.sql:126-138](file://migrations/20261205000013_site_scope.sql#L126-L138)。空 `event_id` 保持租户级可见，非空时要求质量事件可见。

5. **重新定义需要携带 `site_scope` 的安全定义函数：**  
   参见 [site_scope.sql:140-190](file://migrations/20261205000013_site_scope.sql#L140-L190)。迁移还会按需向 `qms_app` 授予 `EXECUTE`。

6. **重置 `site_scope` 时应避免手工拼接 SQL 文本：**  
   参见 [site_scope.rs:28-42](file://crates/qms-api/tests/site_scope.rs#L28-L42)。测试直接把数组绑定到参数，有助于避免逗号或引号导致的站点分割问题。

7. **验证租户隔离的最小写法：**  
   参见 [rls_isolation.rs:90-120](file://crates/qms-api/tests/rls_isolation.rs#L90-L120)。可用 `set_config('app.tenant_id', $1, true)` 模拟 `begin_tenant` 的效果进行端到端验证。

**章节来源**
- [platform_core.sql:350-566](file://migrations/20261205000001_platform_core.sql#L350-L566)
- [site_scope.sql:24-190](file://migrations/20261205000013_site_scope.sql#L24-L190)
- [site_scope.rs:28-42](file://crates/qms-api/tests/site_scope.rs#L28-L42)
- [rls_isolation.rs:90-120](file://crates/qms-api/tests/rls_isolation.rs#L90-L120)

### 结论

这套租户与站点隔离方案的核心结论如下：

- 租户边界由 `app.tenant_id` 与 `*_tenant_isolation` 策略共同保证；空租户会话等于零可见行。
- 站点边界由 Actor 的 `site_scope` 经 `begin_tenant` 翻译为 `app.allowed_sites`，再经 `qms_site_allowed` 翻译为 SQL 约束。
- 空 `site_scope` 表示整租户，是默认兼容语义；非空 `site_scope` 是严格的站点白名单。
- 子类表通过 `EXISTS parent` 继承父行可见性，既减少重复校验，又能防止子记录绕过父记录的角色与站点限制。
- `SECURITY DEFINER` 函数只在登录和会话解析的租户未知阶段使用，返回值必须携带 `tenant_id` 与 `site_scope`，以便后续会话能正确施加 RLS。
- 真正安全的实践是把身份、租户、站点三者的赋值全部收敛到 `begin_tenant` 与 `resolve_token`，拒绝调用方通过 HTTP 头设置身份，并以非 superuser 角色访问数据库。
- 迁移、集成测试与系统目录查询共同构成诊断手段，可快速定位遗漏的策略、错误的租户上下文或超管直连带来的隐蔽缺陷。