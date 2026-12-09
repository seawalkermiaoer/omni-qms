# qms-admin CLI 与维护命令

<cite>
**本文档引用的文件**
- [qms-admin.rs](file://crates/qms-api/src/bin/qms-admin.rs)
- [seed.rs](file://crates/qms-api/src/seed.rs)
- [backup_restore.rs](file://crates/qms-api/tests/backup_restore.rs)
</cite>

## 目录

1. [定位与用途](#定位与用途)
2. [全部命令与语法](#全部命令与语法)
3. [参数、环境变量与解析优先级](#参数环境变量与解析优先级)
4. [幂等性与种子数据保护](#幂等性与种子数据保护)
5. [备份 Bundle 格式](#备份-bundle-格式)
6. [恢复流程与安全保障](#恢复流程与安全保障)
7. [组件关系与调用流程](#组件关系与调用流程)
8. [依赖外部工具与环境配置](#依赖外部工具与环境配置)
9. [常见故障排查](#常见故障排查)
10. [运维使用建议](#运维使用建议)

## 定位与用途

`qms-admin` 是一个面向运维人员的辅助二进制程序，不是生产运行时服务。它的主要职责有三类：

1. **准备 E2E 验收环境。** `migrate` 负责创建应用角色并执行数据库迁移；`seed` 向空租户表写入可复现实验的角色、认证凭证、租户与审计创世记录；`prepare` 是两者的组合入口。
2. **生成备份证据。** `backup` 把运行库的数据导出为自描述 Bundle，包括数据库 dump、内容寻址对象存储副本和 manifest。Bundle 中的每个文件都计算 SM3 摘要，并且记录每张基础表的行数，使后续还原能够证明“持有相同记录”。
3. **在隔离环境中恢复证据。** `restore` 先校验 bundle 完整性，再检查目标数据库不能已有记录，载入后再重查行数，从而支持验收门禁判定“原环境与还原环境记录一致”。

连接 URL 必须满足一个关键约束：**能创建 `qms_app` 角色、能创建数据库、能执行迁移**。因此该连接通常由 superuser 或具备同等权限的账号提供，而不是业务应用的普通应用账号。

```mermaid
flowchart LR
    Operator["运维人员"] --> Admin["qms-admin CLI"]
    Admin --> Migrate["migrate<br/>创建角色 + 执行迁移"]
    Admin --> Seed["seed<br/>写入 demo 租户与角色"]
    Admin --> Prepare["prepare = migrate + seed"]
    Admin --> Backup["backup<br/>数据库 dump + 对象副本 + manifest"]
    Admin --> Restore["restore<br/>校验 manifest + 拒绝非空目标 + 验证行数"]
    Migrate --> Database["PostgreSQL 数据库"]
    Seed --> Database
    Backup --> Database
    Backup --> Objects["内容寻址对象存储根目录"]
    Restore --> Database
    Restore --> Objects
```

**图表来源**
- [qms-admin.rs:1-26](file://crates/qms-api/src/bin/qms-admin.rs#L1-L26)
- [qms-admin.rs:215-256](file://crates/qms-api/src/bin/qms-admin.rs#L215-L256)
- [qms-admin.rs:374-510](file://crates/qms-api/src/bin/qms-admin.rs#L374-L510)
- [qms-admin.rs:540-640](file://crates/qms-api/src/bin/qms-admin.rs#L540-L640)

`qms-admin` 的 module 文档明确声明它是“为浏览器 E2E 套件准备数据库，并生成接受门禁所要求的备份与还原证据”。这意味着它的产出是**可审计证据**：不仅要把数据复制走，还要让第三方能够在没有原始服务的情况下独立证明记录未被篡改。

## 全部命令与语法

CLI 的命令由源码中的 `usage()` 输出驱动，形式如下：

| 命令 | 完整语法 | 主要作用 |
|---|---|---|
| `migrate` | `migrate [--database-url] [--create-database NAME]` | 确保 `qms_app` 角色存在并执行数据库迁移 |
| `seed` | `seed [--database-url]` | 向没有租户数据的数据库写入 demo 租户、角色、凭证与初始审计链 |
| `prepare` | `prepare [--database-url] [--create-database NAME]` | 先执行 `migrate`，再执行 `seed` |
| `backup` | `backup --database-url --output DIR [--object-store-root DIR]` | 生成包含数据库 dump、对象副本与 manifest 的备份 Bundle |
| `restore` | `restore --database-url --backup DIR [--create-database NAME] [--object-store-root DIR]` | 校验 Bundle 后恢复到干净的目标数据库 |

所有命令共享一组通用选项。`--help` 与 `-h` 会返回 `usage()` 帮助文本；未知标志会被拒绝；命令名最多只能出现一次。

### 命令行为对照表

| 命令 | 是否创建数据库 | 是否创建角色 | 是否执行迁移 | 是否写种子数据 | 是否要求目标为空 |
|---|---:|---:|---:|---:|---:|
| `migrate` | 仅当指定 `--create-database` | 是 | 是 | 否 | 否，但迁移可能要求数据库已存在 |
| `seed` | 否 | 否 | 否 | 是 | 是，`tenants` 必须为空 |
| `prepare` | 与 `migrate` 保持一致 | 是 | 是 | 是 | 是，因为最终会运行 `seed` |
| `backup` | 否 | 否 | 否 | 否 | 否，只读取源库 |
| `restore` | 仅当指定 `--create-database` | 否（但会确保 `qms_app`） | 否 | 否 | 是 |

`seed` 与 `prepare` 在启动阶段都会查询 `tenants` 表。若其中已有记录，则拒绝继续执行，并把错误返回给调用方。这个保护是防止重复初始化，例如自动化脚本反复执行同一套维护任务时不会覆盖已有租户。

**本节来源**
- [qms-admin.rs:37-57](file://crates/qms-api/src/bin/qms-admin.rs#L37-L57)
- [qms-admin.rs:59-93](file://crates/qms-api/src/bin/qms-admin.rs#L59-L93)
- [qms-admin.rs:95-158](file://crates/qms-api/src/bin/qms-admin.rs#L95-L158)
- [qms-admin.rs:215-256](file://crates/qms-api/src/bin/qms-admin.rs#L215-L256)

## 参数、环境变量与解析优先级

CLI 使用自定义参数解析器，不接受位置参数外的任意值，也不允许重复命令名。每个长选项都必须立即跟随值，否则会报告缺少值的错误。

### 数据库 URL 解析优先级

| 优先级 | 来源 | 说明 |
|---|---|---|
| 最高 | `--database-url` | 命令行显式指定，总是覆盖环境变量 |
| 中间 | `QMS_ADMIN_DATABASE_URL` | superuser 专用连接字符串 |
| 最低 | `QMS_DATABASE_URL` | 回退连接字符串 |
| 失败 | 三者均不存在或未通过空值过滤 | CLI 拒绝继续并提示需要提供数据库 URL |

三种取值都不会把空白字符串当作可用 URL。因此空的环境变量不会静默退化为合法地址，而是进入回退逻辑。

### 对象存储根目录解析优先级

| 优先级 | 来源 | 说明 |
|---|---|---|
| 最高 | `--object-store-root` | 命令行显式指定 |
| 最低 | `QMS_OBJECT_STORE_ROOT` | 不传时必须设置该环境变量 |
| 失败 | 两者均未提供或为空 | CLI 报告找不到对象存储根路径 |

`--object-store-root` 被转换为 `PathBuf`，而 `--database-url` 保持为字符串并在后续进行 URL 解析。

### `--create-database` 的作用

当命令需要新数据库时，`--create-database NAME` 会：

1. 连接到作为 base 的数据库连接；
2. 先保证 `qms_app` 角色存在；
3. 查询 `pg_database`；
4. 只在数据库不存在时执行 `CREATE DATABASE`；
5. 打印数据库已存在还是新创建的提示信息；
6. 关闭临时连接池。

需要注意的是，`create-database` 的语义与 `ensure_empty_target` 不同：前者创建命名数据库，后者用于确认“还原目标库中不能有任何 public schema 下的基础表”。两者都是为了防止误覆盖现有数据，只是适用的命令阶段不同。

```mermaid
flowchart TD
    Start(["解析命令"]) --> ParseArgs["解析参数"]
    ParseArgs --> HasDatabase{"是否提供<br/>--database-url"}
    HasDatabase -->|"是"| UseArg["使用命令行 URL"]
    HasDatabase -->|"否"| CheckAdmin["检查 QMS_ADMIN_DATABASE_URL"]
    CheckAdmin --> HasAdmin{"是否存在且非空"}
    HasAdmin -->|"是"| UseAdmin["使用该环境变量"]
    HasAdmin -->|"否"| CheckFallback["检查 QMS_DATABASE_URL"]
    CheckFallback --> HasFallback{"是否存在且非空"}
    HasFallback -->|"是"| UseFallback["使用该环境变量"]
    HasFallback -->|"否"| Fail["返回缺失数据库 URL 的错误"]
    UseArg --> Validate["URL 合法性校验"]
    UseAdmin --> Validate
    UseFallback --> Validate
    Validate --> CommandDispatch["分发到具体命令"]
```

**图表来源**
- [qms-admin.rs:95-158](file://crates/qms-api/src/bin/qms-admin.rs#L95-L158)

**本节来源**
- [qms-admin.rs:37-57](file://crates/qms-api/src/bin/qms-admin.rs#L37-L57)
- [qms-admin.rs:95-158](file://crates/qms-api/src/bin/qms-admin.rs#L95-L158)
- [qms-admin.rs:160-213](file://crates/qms-api/src/bin/qms-admin.rs#L160-L213)

## 幂等性与种子数据保护

`prepare` 的行为可以看作 `migrate` 与 `seed` 的组合。其幂等性并不是“两次执行完全等价”，而是在迁移阶段做幂等尝试、在种子阶段做严格保护。

| 操作 | 幂等语义 | 重复执行结果 |
|---|---|---|
| `migrate` | 迁移执行本身由下游迁移系统管理；命令层会再次确保 `qms_app` 角色存在 | 正常情况下可重复执行 |
| `seed` | 不允许对已含租户的库运行 | 返回错误并停止 |
| `prepare` | 迁移部分相对幂等，种子部分严格防护 | 已初始化库会停在种子阶段 |

`seed_database` 会在真正调用 `seed()` 之前执行保护检查。它使用最小连接数连接数据库，读取 `tenants` 表的行数，然后才决定是否注入 demo 数据。这一顺序非常重要：如果直接写入而没有前置检查，脚本重试可能导致重复插入或不可预期的应用状态。

`seed` 模块将生成的所有 actor 标记为 `is_demo = true`。该标记的用途是让生产模式拒绝这些合成身份，避免测试账号流入真实系统。它同时通过审计记录建立 tenant genesis 记录，并以 canonical SM3 摘要把创世节点纳入审计链。

```mermaid
flowchart TD
    Prepare(["执行 prepare"]) --> EnsureRole["确保 qms_app 角色存在"]
    EnsureRole --> RunMigrations["执行数据库迁移"]
    RunMigrations --> ReadTenants["查询 tenants 表行数"]
    ReadTenants --> IsEmpty{"tenants 是否为空"}
    IsEmpty -->|"否"| Reject["拒绝 seed：<br/>数据库已包含租户"]
    IsEmpty -->|"是"| BuildOptions["构造 SeedOptions"]
    BuildOptions --> SeedCore["调用 seed 函数"]
    SeedCore --> InsertActors["创建租户、actor、密码与系统白名单"]
    InsertActors --> Genesis["插入 tenant genesis 审计记录"]
    Genesis --> PrintCredentials["输出 demo 账号与 token"]
    Reject --> ErrorExit(["命令以失败退出"])
    PrintCredentials --> Success(["成功完成种子数据"])
```

**图表来源**
- [qms-admin.rs:215-256](file://crates/qms-api/src/bin/qms-admin.rs#L215-L256)
- [seed.rs:35-47](file://crates/qms-api/src/seed.rs#L35-L47)
- [seed.rs:78-127](file://crates/qms-api/src/seed.rs#L78-L127)
- [seed.rs:160-195](file://crates/qms-api/src/seed.rs#L160-L195)

**本节来源**
- [qms-admin.rs:215-256](file://crates/qms-api/src/bin/qms-admin.rs#L215-L256)
- [seed.rs:1-47](file://crates/qms-api/src/seed.rs#L1-L47)
- [seed.rs:78-195](file://crates/qms-api/src/seed.rs#L78-L195)

## 备份 Bundle 格式

`backup` 不会原地覆盖任何已有目录。只有当输出目录不存在时才会创建。若目录已经存在，会直接拒绝，这是重要的安全约定：防止某个异常流程把全新备份写入旧备份的位置。

Bundle 的固定结构如下：

| 文件或字段 | 类型 | 说明 |
|---|---|---|
| `manifest.json` | JSON | Bundle 的自描述清单 |
| `database.sql` | plain 格式 SQL dump | 通过 `pg_dump` 生成，不带 owner 和 tablespace |
| `objects/<tenant_id>/<content_hash>` | 对象副本 | 内容与文件名一致的内容寻址对象 |

manifest 使用固定格式标识符，当前定义为 `omni-qms-backup/1`。每次写入前都会用 `format` 字段判断是否可以继续加载；不同版本无法混用。

### manifest 核心字段

| 字段 | 含义 |
|---|---|
| `format` | Bundle 规范版本号 |
| `created_at` | 生成时间，采用 RFC 3339 UTC 格式 |
| `database` | 从备份连接的 URL 中提取的数据库名 |
| `dump.file` | 始终为 `database.sql` |
| `dump.bytes` | dump 文件的字节数 |
| `dump.sm3` | dump 文件的 SM3 十六进制摘要 |
| `objects` | 每个对象记录 `tenant_id`、`content_hash`、`bytes` |
| `row_counts` | 每张基础表的行数映射 |

对象收集过程只处理两层目录结构：根目录下的租户子目录，以及其中的文件。目录项跳过非目录，租户子目录内跳过非文件。这样即使对象存储中存在意外目录也不会导致类型断言失败。

dump 文件在写入后重新读取，并用同样的 SM3 实现计算摘要。`collect_objects` 会对结果排序，保证 manifest 的确定性，避免因文件系统遍历顺序不同而产生差异。

```mermaid
flowchart TD
    Start(["开始 backup"]) --> Exists{"输出目录是否已存在"}
    Exists -->|"是"| Refuse["拒绝：<br/>不覆盖现有备份"]
    Exists -->|"否"| CreateDir["创建输出目录"]
    CreateDir --> RowCounts["枚举 public 基础表并计数"]
    RowCounts --> Dump["调用 pg_dump 生成 database.sql"]
    Dump --> CollectObjects["扫描对象存储根目录"]
    CollectObjects --> CopyObjects["按 tenant/content_hash 复制到 bundle"]
    CopyObjects --> DigestDump["计算 dump 的 bytes 与 SM3"]
    DigestDump --> WriteManifest["写入 manifest.json"]
    WriteManifest --> Report(["输出数据库名、dump 大小、SM3、对象数、表数"])
    Refuse --> Error(["命令失败"])
```

**图表来源**
- [qms-admin.rs:318-373](file://crates/qms-api/src/bin/qms-admin.rs#L318-L373)
- [qms-admin.rs:409-481](file://crates/qms-api/src/bin/qms-admin.rs#L409-L481)
- [qms-admin.rs:540-640](file://crates/qms-api/src/bin/qms-admin.rs#L540-L640)

**本节来源**
- [qms-admin.rs:318-373](file://crates/qms-api/src/bin/qms-admin.rs#L318-L373)
- [qms-admin.rs:409-481](file://crates/qms-api/src/bin/qms-admin.rs#L409-L481)

## 恢复流程与安全保障

`restore` 的安全设计围绕一条基本原则：**manifest 就是可信基线，bundle 中的一切必须在修改目标环境前通过这条基线验证**。

### 恢复前置检查顺序

1. **读取并解析 manifest。** 文件缺失、JSON 无效或 `format` 不匹配都会直接拒绝。
2. **校验 dump。** 当前 `verify_bundle` 会重新计算 dump 的字节数与 SM3 摘要，并与 manifest 比较。
3. **列出 bundle 中对象目录下的实际文件。**
4. **双向比对对象集合。** manifest 中列出的对象必须全部存在于 bundle 里；bundle 里也不能有 manifest 未列出的对象。这样既能发现缺失证据，也能排除残留物污染。
5. **逐文件验证内容寻址一致性。** 每个对象的文件名必须等于其 SM3 摘要。
6. **检查目标数据库。** 若使用 `--create-database`，则确保该数据库不存在；若不创建，则检查当前数据库不能有 public schema 下的基础表。
7. **只有在全部校验通过后**，才执行 restore 的实际加载。

### 为什么恢复要求目标为空

`ensure_empty_target` 会统计 `information_schema.tables` 中 `public` schema 下类型为 `BASE TABLE` 的表数量。只要大于零，就返回“目标已包含表”的错误。这避免了两个风险：

- 把证据还原进正在使用的生产库；
- 让历史证据与现有业务表意外合并。

即使没有指定 `--create-database`，恢复也必须面对同一个约束：`restore` 默认连接到已有 URL 对应的库，而该库不能已有表。因此正常用法是把新的 `QMS_DATABASE_URL` 指向一个干净实例，或者配合 `--create-database` 指定全新数据库。

### 恢复后的行数验证

备份阶段会通过 `row_counts` 扫描 `public` schema 的全部基础表并记录行数。`row_counts` 会对表名做基本校验，只接受 ASCII 小写字母、数字和下划线组成的名称；不符合约定的表名会被拒绝。

这个保护避免了把未知架构或危险表名直接拼接到查询中。不过它仍属于输入形状校验，不代表 `SELECT count(*)` 一定安全。实际使用中应确保对象存储服务不可由攻击者写入任意 `information_schema` 元数据或表结构。

恢复完成后，验收测试会进一步通过 API 核对：

- 审计链仍然可以通过 `/api/v1/audit/verify`；
- 每条审计记录的 `record_hash`、`seq`、`prev_hash` 与备份前一致；
- 被修正的记录仍存在两个版本；
- 附件内容可通过下载接口取得相同字节；
- 附件导出标记为已校验；
- 租户隔离仍然存在；
- 其他租户无法看到另一租户的数据对象。

```mermaid
sequenceDiagram
    participant Operator as "运维人员"
    participant Admin as "qms-admin"
    participant Manifest as "manifest.json"
    participant Dump as "database.sql"
    participant Objects as "对象目录"
    participant Target as "目标 PostgreSQL"

    Operator->>Admin: restore --backup DIR
    Admin->>Manifest: 读取并解析 manifest
    Manifest-->>Admin: format、dump、objects、row_counts
    Admin->>Dump: 重算字节与 SM3 摘要
    Admin->>Manifest: 校验 dump 是否匹配
    Dump-->>Admin: digest 不匹配则拒绝
    Admin->>Objects: 列举实际对象
    Admin->>Manifest: 双向比对对象集合
    Objects-->>Admin: 缺失或不匹配则拒绝
    Admin->>Objects: 逐文件校验 content-hash 文件名
    Admin->>Target: 检查新建或已有库是否为空
    Target-->>Admin: 已有表则拒绝
    Admin->>Admin: 全部校验通过
    Admin->>Target: 加载 dump
    Admin->>Target: 重新统计各表行数
    Admin-->>Operator: 生成可证明的还原环境
```

**图表来源**
- [qms-admin.rs:483-537](file://crates/qms-api/src/bin/qms-admin.rs#L483-L537)
- [qms-admin.rs:540-640](file://crates/qms-api/src/bin/qms-admin.rs#L540-L640)
- [backup_restore.rs:200-270](file://crates/qms-api/tests/backup_restore.rs#L200-L270)
- [backup_restore.rs:272-335](file://crates/qms-api/tests/backup_restore.rs#L272-L335)
- [backup_restore.rs:337-434](file://crates/qms-api/tests/backup_restore.rs#L337-L434)

**本节来源**
- [qms-admin.rs:483-537](file://crates/qms-api/src/bin/qms-admin.rs#L483-L537)
- [qms-admin.rs:540-640](file://crates/qms-api/src/bin/qms-admin.rs#L540-L640)
- [backup_restore.rs:272-434](file://crates/qms-api/tests/backup_restore.rs#L272-L434)

## 组件关系与调用流程

`qms-admin` 位于 `crates/qms-api/src/bin/qms-admin.rs`，它依赖应用模块提供迁移和种子能力。

```mermaid
graph TB
    AdminBin["qms_admin 入口"]
    Args["命令行参数解析"]
    UrlResolver["数据库 URL 解析"]
    AppRole["qms_app 角色管理"]
    Migration["run_migrations"]
    Seeder["seed 模块"]
    Backup["backup / row_counts / verify_bundle"]
    Restore["create_empty_database / ensure_empty_target"]
    Kernel["qms_kernel::canonical::sm3_hex"]

    AdminBin --> Args
    Args --> UrlResolver
    UrlResolver --> Migration
    UrlResolver --> Seeder
    UrlResolver --> Backup
    UrlResolver --> Restore
    AppRole --> Migration
    AppRole --> Restore
    Seeder --> Kernel
    Backup --> Kernel
```

**图表来源**
- [qms-admin.rs:28-36](file://crates/qms-api/src/bin/qms-admin.rs#L28-L36)
- [qms-admin.rs:160-213](file://crates/qms-api/src/bin/qms-admin.rs#L160-L213)
- [qms-admin.rs:215-256](file://crates/qms-api/src/bin/qms-admin.rs#L215-L256)
- [qms-admin.rs:409-481](file://crates/qms-api/src/bin/qms-admin.rs#L409-L481)

### 核心数据结构

`Args` 是整个 CLI 的中央输入模型，把解析到的命令、数据库 URL、数据库名、输出目录、备份目录与对象存储根目录统一保存。后续所有命令分支都从这里取数据，而不是直接访问 `std::env`。

| 字段 | 类型 | 可选 | 用途 |
|---|---|---:|---|
| `command` | `String` | 否 | 五个有效命令之一 |
| `database_url` | `Option<String>` | 是 | 最终由 `resolve_url` 解析 |
| `create_database` | `Option<String>` | 是 | `migrate` 与 `restore` 使用 |
| `output` | `Option<String>` | 是 | `backup` 使用 |
| `backup` | `Option<String>` | 是 | `restore` 使用 |
| `object_store_root` | `Option<String>` | 是 | 由 `resolve_object_store_root` 转换 |

`SeedOptions` 则由 `seed.rs` 定义，负责把固定 test 常量组织成结构化数据传给 `seed()`。它包含租户 ID、各 actor 的 ID、邮箱、密码、允许的 source system 列表，以及多个 demo 身份的配置。

**本节来源**
- [qms-admin.rs:59-93](file://crates/qms-api/src/bin/qms-admin.rs#L59-L93)
- [qms-admin.rs:95-158](file://crates/qms-api/src/bin/qms-admin.rs#L95-L158)
- [seed.rs:35-47](file://crates/qms-api/src/seed.rs#L35-L47)
- [seed.rs:78-195](file://crates/qms-api/src/seed.rs#L78-L195)

## 依赖外部工具与环境配置

### pg_dump 与 psql

CLI 通过 `pg_tool(name)` 查找外部 PostgreSQL 工具。它会按照以下规则选择可执行文件：

1. 优先查找 `<QMS_PG_BIN>/<name>.exe`；
2. 再查找 `<QMS_PG_BIN>/<name>`；
3. 若设置了 `QMS_PG_BIN` 但未找到工具，则返回错误；
4. 若未设置 `QMS_PG_bin`，则直接调用裸命令 `name`，交由操作系统 PATH 搜索。

注意：Windows 上的测试代码会寻找 `.exe`，而 `pg_tool` 的实现也支持 `.exe` 后缀。若部署环境的工具名字与平台不一致，会表现为“找不到工具”而不是进程崩溃。

### 环境变量总览

| 变量 | 必需条件 | 影响范围 |
|---|---:|---|
| `QMS_ADMIN_DATABASE_URL` | 可选 | 若未传 `--database-url`，则作为 superuser 连接 |
| `QMS_DATABASE_URL` | 可选 | 更低的数据库 URL 回退 |
| `QMS_OBJECT_STORE_ROOT` | 对 `backup`/`restore` 常需设置 | 对象存储根目录 |
| `QMS_PG_BIN` | 可选 | 指定包含 `pg_dump` 与 `psql` 的目录 |
| `QMS_APP_ENV` | 应用侧决定 | `seed` 产生的账号在生产模式下被拒绝 |

`qms-admin` 帮助文本会把这四个变量列为用户可见配置入口。测试用例还会通过 `QMS_PG_BIN` 把 CLI 与本地 `.tools/postgres/pgsql/bin` 绑定，避免污染全局环境。

```mermaid
flowchart TD
    PGTool["pg_tool(name)"] --> HasVar{"是否设置<br/>QMS_PG_BIN"}
    HasVar -->|"是"| FindExe["查找 name.exe"]
    FindExe --> FoundExe{"是否找到"}
    FoundExe -->|"是"| UseExe["使用 .exe 可执行文件"]
    FoundExe -->|"否"| FindPlain["查找 name"]
    FindPlain --> FoundPlain{"是否找到"}
    FoundPlain -->|"是"| UsePlain["使用裸命令"]
    FoundPlain -->|"否"| Missing["返回找不到工具的错误"]
    HasVar -->|"否"| CallRaw["直接调用 OS PATH 中的命令"]
```

**图表来源**
- [qms-admin.rs:318-340](file://crates/qms-api/src/bin/qms-admin.rs#L318-L340)

**本节来源**
- [qms-admin.rs:37-57](file://crates/qms-api/src/bin/qms-admin.rs#L37-L57)
- [qms-admin.rs:318-340](file://crates/qms-api/src/bin/qms-admin.rs#L318-L340)
- [backup_restore.rs:24-35](file://crates/qms-api/tests/backup_restore.rs#L24-L35)

## 常见故障排查

### 找不到 `pg_dump` 或 `psql`

**典型现象：** 备份失败并提示对应工具在指定目录下不存在。

**原因分析：** `pg_tool` 找到了 `QMS_PG_BIN`，但没有在其中发现 `.exe` 或裸命令形式的工具。也可能 `QMS_PG_BIN` 指向了错误平台的路径。

**处理方法：**

1. 确认 `QMS_PG_BIN` 指向 PostgreSQL 客户端所在目录。
2. 确认目录中确实存在 `pg_dump.exe`、`pg_dump` 或等价可执行文件。
3. 如果希望直接使用 PATH 中的 `pg_dump`，不要设置 `QMS_PG_BIN`。
4. 检查 `backup` 错误输出中的 stdout/stderr；`run_tool` 会把外部命令的退出码、stdout 与 stderr 一起报告。

**本节来源**
- [qms-admin.rs:318-340](file://crates/qms-api/src/bin/qms-admin.rs#L318-L340)
- [qms-admin.rs:342-357](file://crates/qms-api/src/bin/qms-admin.rs#L342-L357)

### superuser 无法创建角色

**典型现象：** `ensure_app_role` 返回“无法创建 `qms_app` 角色”。

**原因分析：** 提供的连接不具备 `DO $$ ... CREATE ROLE ... END $$` 的执行权限，也不是超户连接。

**处理方法：**

1. 把 `--database-url` 指向具备超户或等效权限的连接。
2. 确认该账号有角色创建权。
3. 若仅需应用连接，请改用应用自身的 `QMS_DATABASE_URL` 与业务数据库，不要用同一超户连接承担应用流量。
4. `qms-admin` 每次迁移和恢复入口都会重试确保角色存在，因此短暂权限问题修复后可以重新执行。

**本节来源**
- [qms-admin.rs:160-195](file://crates/qms-api/src/bin/qms-admin.rs#L160-L195)
- [qms-admin.rs:196-213](file://crates/qms-api/src/bin/qms-admin.rs#L196-L213)

### 对象存储根路径不存在或不可写

**典型现象：**

- `backup` 无法创建对象目录；
- `backup` 扫描租户或对象时报告读取对象存储失败；
- `restore` 遇到 bundle 中的对象目录异常。

**原因分析：** `copy_file`、`collect_objects` 和对象目录扫描都需要能读取源对象目录，备份时也需要在 bundle 内写出对象副本。如果根路径不可读，扫描阶段失败；如果 bundle 目标目录不可写，对象写入失败。

**处理方法：**

1. 为 `--object-store-root` 传入有效的内容寻址存储根。
2. 确认当前用户对该根目录及其租户子目录可读。
3. 确认 `--output` 所在磁盘可写。
4. 若期望备份不包含任何对象，也应传递一个合法的根路径，哪怕它是空目录；`collect_objects` 会在目录不存在时返回空对象列表，但 `resolve_object_store_root` 要求参数本身提供。

**本节来源**
- [qms-admin.rs:374-407](file://crates/qms-api/src/bin/qms-admin.rs#L374-L407)
- [qms-admin.rs:409-481](file://crates/qms-api/src/bin/qms-admin.rs#L409-L481)
- [qms-admin.rs:483-537](file://crates/qms-api/src/bin/qms-admin.rs#L483-L537)

### manifest 校验失败

**典型现象：** `restore` 在接触目标数据库前就直接失败，错误中包含 digest 不匹配或缺失证据字样。

**可能原因与诊断方向：**

| 错误线索 | 含义 | 处置方式 |
|---|---|---|
| 不是 `omni-qms-backup/1` bundle | manifest 的 `format` 不正确或 manifest 损坏 | 重新执行 `backup`，不要手工编辑 manifest |
| dump 摘要或字节数不匹配 | `database.sql` 被修改或复制不完整 | 检查传输完整性，不使用压缩中间环节破坏文件边界 |
| 存储证据缺失于 bundle | manifest 列表中的对象不在 `objects` 目录 | 补齐缺失对象或删除不一致清单 |
| bundle 中有 manifest 未列出的对象 | bundle 残留了额外文件 | 清理 bundle 目录后重新生成 |
| 某对象文件名不等于自身 SM3 | 对象被重命名、重复制或被错误内容覆盖 | 重新备份，不要手动调整对象文件名 |

值得强调的是，`restore` 的 fail-fast 策略意味着**校验失败时不会创建数据库**。测试用例也明确断言：拒绝还原不应留下新建库，而且对已填充库的还原应保留原数据库不变。

```mermaid
stateDiagram-v2
    [*] --> 开始恢复
    开始恢复 --> 解析清单
    解析清单 --> 校验清单格式 : manifest.json 存在且合法
    解析清单 --> 失败_清单无效 : manifest 缺失或不是合法 JSON
    校验清单格式 --> 校验转储摘要 : format 匹配
    校验清单格式 --> 失败_清单格式不匹配 : format 不同
    校验转储摘要 --> 检查目标环境 : dump digest 与 bytes 匹配
    校验转储摘要 --> 失败_Digest 不匹配 : 摘要不一致
    检查目标环境 --> 检查对象集合 : 目标库允许为空
    检查目标环境 --> 失败_目标库已含表 : public schema 已有基础表
    检查对象集合 --> 恢复数据库 : 清单与对象目录双向一致
    检查对象集合 --> 失败_证据缺失 : bundle 缺对象
    检查对象集合 --> 失败_多余对象 : 清单未列出的对象
    恢复数据库 --> 恢复完成
    失败_清单无效 --> [*]
    失败_清单格式不匹配 --> [*]
    失败_Digest 不匹配 --> [*]
    失败_目标库已含表 --> [*]
    失败_证据缺失 --> [*]
    失败_多余对象 --> [*]
```

**图表来源**
- [qms-admin.rs:483-537](file://crates/qms-api/src/bin/qms-admin.rs#L483-L537)
- [qms-admin.rs:540-640](file://crates/qms-api/src/bin/qms-admin.rs#L540-L640)
- [backup_restore.rs:337-434](file://crates/qms-api/tests/backup_restore.rs#L337-L434)

**本节来源**
- [qms-admin.rs:483-537](file://crates/qms-api/src/bin/qms-admin.rs#L483-L537)
- [qms-admin.rs:540-640](file://crates/qms-api/src/bin/qms-admin.rs#L540-L640)
- [backup_restore.rs:337-434](file://crates/qms-api/tests/backup_restore.rs#L337-L434)

### seed 被拒绝

**典型现象：** `seed` 报错“数据库已包含租户，拒绝重复执行”。

**原因分析：** `tenants` 表中已经有行。这可能是上一次成功执行的结果，也可能是旧环境残留数据。

**处理方法：**

1. 若这是全新环境，确认没有遗留数据库实例。
2. 若确实是全新安装，先清空目标数据库或更换数据库名。
3. 不要为了绕过限制删除已有租户数据；这会影响业务连续性。
4. 记住 `is_demo` 标记，demo 账号在 `QMS_APP_ENV=production` 下会被应用层拒绝。

**本节来源**
- [qms-admin.rs:215-256](file://crates/qms-api/src/bin/qms-admin.rs#L215-L256)
- [seed.rs:78-127](file://crates/qms-api/src/seed.rs#L78-L127)

## 运维使用建议

### 推荐的最小实践

1. **准备环境时用 `prepare`。** 它比依次调用 `migrate` 和 `seed` 更清晰，并且把两个阶段的权限、URL 与数据库创建行为集中在一条命令中。
2. **验收前执行 `backup`。** 把源库、对象存储和 manifest 放在受控的临时目录中，再交给测试或评审流程。
3. **不要在已有数据库上直接恢复。** 要么指定全新的 `--create-database`，要么使用指向干净库的 `QMS_DATABASE_URL`。
4. **不要把备份 bundle 当作常规热备。** 它面向的是证据留存和隔离环境验证，重点在于内容不可变性和跨环境可证明性。
5. **保留 manifest。** 一旦 `database.sql` 或 `objects` 变动，manifest 立即失效，恢复会被拒绝。
6. **记录输出日志。** 每次 `backup` 都会打印数据库名、dump 字节数、SM3、对象数量和表数量，这些信息可以直接放入变更单。
7. **分离连接权限。** `qms-admin` 使用的 superuser URL 只应出现在部署流水线或运维工作站上，不应交给业务应用或服务账号。

### 验收门禁的断言要点

测试覆盖了以下可自动判定的事实：

| 断言目标 | 验证位置 | 意义 |
|---|---|---|
| 审计链可校验 | 恢复后用 `audit/verify` | 哈希链未被破坏 |
| 审计记录哈希不变 | 逐条比较 `record_hash`、`seq`、`prev_hash` | 记录级完整性 |
| 已废弃版本仍可读取 | 源记录版本数组长度为 2 | 变更记录不被覆盖 |
| 附件内容校验通过 | 附件下载接口的 `verified` 与 `content_hash` | 对象存储副本真实 |
| 导出仍携带证据 | attachment 与 source record 导出 | 还原后可拉出证据 |
| 租户隔离仍然成立 | B 租户无法读到 A 租户记录 | RLS 与数据边界在克隆中保持 |
| 非空库不被覆盖 | 针对已填充库执行 restore | 防误删与防污染 |
| tampered dump 被拒绝 | 向 dump 追加内容后恢复 | 防文件替换 |
| 缺失证据被拒绝 | 删除 bundle 中对象后恢复 | 防 bundle 残缺 |
| 拒绝还原不留残库 | 检查新建数据库不存在 | 失败不产生半成品环境 |

这些断言共同回答了验收门禁的核心问题：**能否在不信任目标环境的前提下，证明它持有备份时刻的相同记录。**

**本节来源**
- [backup_restore.rs:200-270](file://crates/qms-api/tests/backup_restore.rs#L200-L270)
- [backup_restore.rs:272-335](file://crates/qms-api/tests/backup_restore.rs#L272-L335)
- [backup_restore.rs:337-434](file://crates/qms-api/tests/backup_restore.rs#L337-L434)