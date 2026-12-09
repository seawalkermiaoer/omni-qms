# OMNI-QMS

面向食品等制造行业的质量管理系统：在 ERP / MES / WMS / LIMS 之上提供质量决策与证据层。

源系统拥有业务事实，QMS 不重建业务主账、不直连写源系统数据库；控制指令通过 Outbox 写回源系统业务 API，并以回执核对实际状态。方案真源为 `docs/feishu/omni-qms/05-最终方案.md`。

## 目录结构

```
crates/qms-kernel     领域内核：判定、门控、追溯、哈希链等纯逻辑（不含租户差异）
crates/qms-api        HTTP API：路由、鉴权、幂等、审计、Outbox 投递（axum + sqlx）
apps/web              前端工作台（React + TypeScript + Vite），中英文双语
migrations            PostgreSQL 迁移（所有租户表启用 RLS + tenant_isolation）
scripts               演示数据、e2e 验收脚本
docs                  方案文档与离线 HTML 汇报稿（已 gitignore）
run-dev.bat           本地一键启动：内置 PostgreSQL + API + Vite
```

## 本地开发（Windows）

前置：Rust 工具链、Node.js（本项目默认位于 `C:\Program Files\nodejs`，不在 Git Bash 的 PATH 上）。

```bat
run-dev.bat
```

启动后：

- PostgreSQL：`127.0.0.1:55432`（数据目录 `.tools\pgdata`，按 UTC 时区）
- API：`http://127.0.0.1:8080/health`
- 前端：`http://127.0.0.1:5173/`

`run-dev.bat` 会带上开发用的数据库连接、agent/source token 等环境变量。重新编译前需先停止 `qms-api`，否则二进制被占用无法覆盖。

## 测试

```bash
# Rust：单元 + 集成（需要可用的 PostgreSQL 超级用户）
export QMS_TEST_ADMIN_URL=postgres://qms@127.0.0.1:55432/postgres
cargo fmt --all -- --check
cargo clippy --workspace --all-targets
cargo test --workspace

# 前端
cd apps/web
npm run typecheck
npx vitest run
npm run build
```

集成测试会在同一实例上各自创建独立数据库（`qms_it_<uuid>`）并执行迁移，因此需要超级用户连接。`QMS_PG_BIN` 可指定 `pg_dump` 等客户端工具所在目录（备份恢复测试使用）。

端到端验收：

```bash
bash scripts/e2e-acceptance.sh
```

脚本同时跑 chromium 与 Pixel 7 两套 Playwright 规格，共用一个数据库，且每个 spec 需能在同一库上连续执行两遍。

## 持续集成

云效 Codeup 仓库 `qms/omni-qms`，main 分支推送自动触发 Flow 流水线「omni-qms CI」：

https://qms-cn-beijing.devops.aliyuncs.com/flow/pipelines/1412395

流水线在云效托管 Linux 构建机上执行 Rust 构建与工作区测试、前端类型检查/单测/构建；不包含 e2e、制品归档与部署。

## 设计约束

- 客户需求不进入 Rust 内核与基础表，只能在 FDE 层通过契约与 Trait 组装；行业差异沉淀在 L2。
- 所有租户表开启行级安全（RLS）与 `tenant_isolation` 策略。
- 写接口必须携带 `Idempotency-Key`；同一键同一载荷重放返回首结果，不同载荷拒绝并告警。幂等记录先占位、执行成功后回填，失败释放，保证回执不被重复应用。
- 发送或出队不等于已核实：写回源系统的指令必须取得回执并核对实际状态后才视为生效。

## 文档

- 最终方案：`docs/feishu/omni-qms/05-最终方案.md`
- 离线汇报稿：`docs/omni-qms-overview.html`、`docs/分层架构.html`、三份行业 CEO 销售稿
- 旧系统资料归档于 `docs/archive/`，不再开发
