## 使用的系统
本仓库采用**双重依赖管理策略**：
- Rust 后端（`crates/qms-api`、`crates/qms-kernel`）使用 **Cargo workspace**，集中声明版本并配合根目录的 `Cargo.lock` 锁定。
- 前端应用（`apps/web`）使用 **npm**，通过 `package.json` 与 `package-lock.json` 管理依赖。

两个子系统完全独立，没有跨语言的 shared dependency（Rust crate 与 Node 包之间无共享）。数据库迁移文件位于 `migrations/`，不包含任何语言级依赖清单。

## 关键文件
- `Cargo.toml`（workspace 根）—— 定义 workspace、`resolver = "2"`、workspace 成员、[workspace.package] 统一 version/edition/rust-version/license/publish、以及 [workspace.dependencies] 集中声明的版本。
- `Cargo.lock` —— Cargo 生成的确定性锁文件（未忽略），用于固定所有传递依赖。
- `crates/qms-api/Cargo.toml` —— 应用层二进制（qms-api、qms-admin、qms-outbox-worker）及其对 workspace crate `qms-kernel` 的路径引用与外部依赖。
- `crates/qms-kernel/Cargo.toml` —— 纯内核 lib，仅依赖 serde / uuid / chrono / sm3 等基础 crate。
- `apps/web/package.json` —— 前端运行期与 devDependencies 声明。
- `apps/web/package-lock.json` —— npm 生成的 lockfile。
- `.gitignore` —— 排除 node_modules；Cargo.lock 在仓库根未被忽略，会被检入。

## 架构与约定
1. **Workspace 集中式版本治理**：所有共享依赖在根 `[workspace.dependencies]` 中以语义化范围（如 `serde = { version = "1.0", features = [...] }`、`axum = "0.8"`、`sqlx = "0.8"`、`tokio = "1.42"`）声明，各 crate 仅以 `{ axum.workspace = true }` 引用，避免版本漂移。
2. **workspace.package 统一元信息**：`version = "0.1.0"`、`edition = "2021"`、`rust-version = "1.82"`、`license = "UNLICENSED"`、`publish = false` 由子 crate 通过 `version.workspace = true` 等字段透传，保证版本一致。
3. **内聚 crate 路径引用**：`qms-api` 通过 `qms-kernel = { path = "../qms-kernel" }` 引用同工作区内的库 crate，这是 workspace 的标准做法。
4. **本地 patch/vendoring**：根 `Cargo.toml` 使用了 `[patch.crates-io]` 将 `windows-link` 替换为仓库内 `vendor/windows-link`，用于绕过 rustup windows-gnu 工具链缺少 GNU assembler 的限制。这是唯一的 vendored 第三方代码位置。
5. **特性裁剪**：Axum、sqlx、tokio 均以 `default-features = false` + 显式 feature 列表方式引入，属于按构建产物最小化的依赖策略（见 `axum` 的 `http1/json/query/tokio/tracing`、`sqlx` 的 `runtime-tokio/postgres/uuid/chrono/json/macros/migrate`）。
6. **前端使用语义化版本前缀**：`apps/web/package.json` 中全部依赖使用 `^` 前缀（如 `"react": "^19.2.0"`），lockfile 负责固定到精确版本。

## 观察到的约定与约束
- **Workspace resolver 固定为 2**：根 `Cargo.toml` 显式设置 `resolver = "2"`，强制使用新版特征解析算法。
- **rust-version 下限声明**：`rust-version = "1.82"` 作为最低兼容版本要求出现在 workspace 层，并由各 crate 继承。
- **publish 被禁用**：`publish = false` 使 crate 不可发布到 crates.io，依赖来源仅限于内部 workspace 与公开 registry。
- **Cargo.lock 被纳入版本控制**：仓库根存在 `Cargo.lock`，且未见在 `.gitignore` 中排除，符合 workspace 工程应保持可复现构建的约定。
- **Node 模块目录被忽略**：`.gitignore` 忽略 `node_modules`，但 `package-lock.json` 应随仓库提交以保持依赖可复现。（注意：需确认 `package-lock.json` 是否实际被 git 跟踪；若未被跟踪，则 npm install 会产生非确定性结果。）
- **无私有注册表配置**：未发现 `.cargo/config.toml`、`Cargo.toml` 中的 `[registries]/[source]`、或 npm `./.npmrc` 等私有源声明；依赖来源均为 crates.io 与 public npm registry。
- **无 CI 层面的依赖更新自动化**：当前证据未显示 Dependabot Renovate bot 配置文件、GitHub Actions 依赖刷新任务或脚本，因此无法证实存在自动升级机制。

## 小结
本仓库的依赖管理以 Cargo workspace 为核心，辅以 npm + lockfile；通过 `[workspace.dependencies]` + `[workspace.package]` 实现 Rust 侧版本集中化，通过 `packages/app/*/Cargo.toml` 的最小依赖引用保持清晰边界，同时用 `[patch.crates-io]` + `vendor/` 处理了 Windows GNU toolchain 的特殊兼容问题。