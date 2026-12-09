## 概述

OMNI-QMS 没有引入外部配置库（如 `config`、`dotenv`、`toml_yaml`），后端与前端均采用**纯环境变量**驱动的配置方式，集中在少数几个文件中读取。

## 后端（Rust / Axum）

核心逻辑位于 `crates/qms-api/src/config.rs`，由 `AppConfig` struct 承载最终配置，并通过 `from_env()` 一次性从进程环境变量解析。

### 环境标识

- `QMS_APP_ENV`：取值 `development`/`dev`、`test`/`testing`、`production`/`prod`（不区分大小写），映射到内部枚举 `AppEnv`；未匹配时报 `ConfigError::Invalid("QMS_APP_ENV")`。生产模式下 `allow_seeded_demo = false`，测试模式默认回退为 `AppEnv::Test`。

### 必填项

- `QMS_DATABASE_URL`：缺省时 `from_env()` 返回 `ConfigError::Missing("QMS_DATABASE_URL")`。

### 可选字段（均为 `Option`，空串被过滤掉）

| 变量名 | 类型 | 说明 |
|---|---|---|
| `QMS_AGENT_TOKEN` | String | 代理令牌 |
| `QMS_AGENT_ACTOR_ID` | UUID | 代理 Actor ID |
| `QMS_AGENT_TENANT_ID` | UUID | 代理租户 |
| `QMS_SOURCE_TOKEN` | String | 源系统令牌 |
| `QMS_SOURCE_ACTOR_ID` | UUID | 源系统 Actor ID |
| `QMS_SOURCE_TENANT_ID` | UUID | 源系统租户 |
| `QMS_SOURCE_B_TOKEN` | String | 第二套源系统令牌（`source_b_*` 三件套） |
| `QMS_SOURCE_B_ACTOR_ID` | UUID | — |
| `QMS_SOURCE_B_TENANT_ID` | UUID | — |

### 默认值与计算字段

- `QMS_SESSION_TTL_SECONDS`：解析为 `i64 > 0`，否则默认为 `3600`。
- `QMS_OBJECT_STORE_ROOT`：缺失时回退到 OS 临时目录下的 `omni-qms-object-store`。
- `object_store_root`：使用 `std::env::temp_dir().join(...)` 作为最终兜底路径。

### 构建入口

- `AppConfig::from_env()`：生产/开发标准加载路径，失败则报错退出。
- `AppConfig::from_env_for_tests(database_url)`：集成测试专用，允许只传 `database_url`。
- `AppConfig::production(database_url)`：硬编码生产态常量，**不包含任何 agent/source-token 默认值**（代码注释明确要求生产默认中不得嵌入演示凭据）。

错误类型统一为 `ConfigError { Missing(name), Invalid(name) }`，实现 `Display` + `Error`，调用处直接 `.expect(...)` 终止启动。

### 其他二进制入口的引用方式

- `src/main.rs`、`src/outbox_worker.rs`、`bin/qms-admin.rs`、`bin/qms-outbox-worker.rs` 以及测试 `tests/common/mod.rs` 均通过同一 `AppConfig::from_env()` 加载。
- 脚本层也透传这些变量：`scripts/e2e-acceptance.sh`、`scripts/seed-demo-ivbag.mjs`、`apps/web/e2e/support/api.ts`、`run-dev.bat` 中直接使用 `QMS_DATABASE_URL` 等。

## 前端（Vite / React）

前端配置极为轻量，仅两处：

1. **构建期/服务期**：`apps/web/vite.config.ts` 中 `server.proxy` 依据 `E2E_API_BASE_URL` 决定是否把 `/api` 和 `/health` 代理到后端（默认 `http://127.0.0.1:8080`）。
2. **应用内 API 地址**：`apps/web/src/shared/api/wire.ts` 与 `objects.ts` 在请求时用 `QMS_API_BASE_URL` 拼接 URL，由运行时的 Node/Vite 环境变量注入。

前端无 `.env` 文件，所有地址通过进程环境变量或 Vite proxy 注入。

## 数据库迁移

`migrations/` 下是纯 SQL 文件，命名采用 `YYYYMMDDHHMMSS_描述.sql` 时间戳序列（例如 `20261205000001_platform_core.sql` … `20261206000025_versionless_source_change_identification.sql`），由 `sqlx migrate run` 按文件名顺序执行。

## 编排与依赖约定

根 `Cargo.toml` 声明 workspace 成员 `crates/qms-kernel`、`crates/qms-api`，并集中维护 `workspace.dependencies`（axum、tokio、sqlx、uuid、argon2、chrono 等）。版本策略为固定版本号 + `features` 白名单，不使用 `*` 通配。

## 约定与约束摘要

1. 环境变量名前缀统一为 `QMS_`（后端）与 `E2E_API_BASE_URL`/`QMS_API_BASE_URL`（前后端通信）。
2. 必须提供 `QMS_DATABASE_URL`，且 `QMS_APP_ENV` 必须能解析，否则服务启动即报错。
3. 字符串环境变量用空串视为 unset；UUID 字段若格式非法同样被忽略。
4. `session_ttl_seconds` 非正数时被静默换为 `3600`，不会报错。
5. 生产模式不允许 seeded demo credentials，agent/source token 在生产构造函数中被显式置为 `None`。
6. 对象存储根目录优先取 `QMS_OBJECT_STORE_ROOT`，回退到 `temp_dir()` 下的确定路径。
7. 数据库迁移严格依赖时间戳前缀的文件排序语义，新增迁移需保持递增序号。