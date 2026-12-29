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

## 独立部署（Docker Compose）

每套部署服务一个企业，支持单工厂或集团多工厂；不开放自助注册，也没有套餐计费。Nginx 提供前端静态文件并代理 API，数据库仅在内部网络开放。API/Worker 使用无超级用户和无 BYPASSRLS 权限的 `qms_app`，管理命令使用独立管理员连接。

1. 将 `deploy/.env.example` 复制为 `deploy/.env`，设置两组数据库密码、初始管理员密码及加密密钥。数据库密码建议用 `openssl rand -hex 24` 生成（必须能安全放进连接 URL），加密密钥用 `openssl rand -base64 32` 生成。不要提交或公开 `.env`。
2. 设置 `QMS_PUBLIC_BASE_URL` 为用户和 SSO 平台可达的地址；生产环境须在前置反向代理配置 HTTPS。默认 Web 仅绑定本机，需远程访问时明确设置 `QMS_BIND_HOST`。不要将数据库/API 直接发布到公网。
3. 首次初始化（只允许空实例，不会注入演示数据）：

   ```bash
   bash deploy/scripts/init.sh "企业名称" COMPANY "admin@example.com" "管理员" MAIN "主工厂"
   ```

4. 管理员登录后进入「企业设置」：配置显示名称/简称/副标题，维护工厂、预建账号、角色和工厂范围，配置钉钉/飞书或 Lark（选择区域）/企业微信应用。初始管理员只有 G0 + TENANT_ADMIN，不自动获得质量审批权限；质量角色须明确授权。工厂范围为空表示集团全部工厂，非空表示仅指定工厂。无工厂归属的对象为集团共享记录。
5. 将管理页显示的回调地址登记到对应企业应用；申请企业邮箱/用户信息权限。首登仅允许匹配预建账号的企业邮箱，未知用户拒绝并审计；可手动绑定/解绑外部唯一身份。SSO 密钥采用 AES-256-GCM 加密保存，必须随备份单独安全保管原加密密钥，不能直接换密钥而不重配各平台密钥。SSO 用户首次设置独立 G3 签名口令须在登录后 15 分钟内完成。

日常启动和升级在 `deploy/` 下执行 `docker compose up -d --build`；升级前先备份并在隔离环境演练迁移与恢复。`QMS_OUTBOX_ENDPOINTS` 按 `SYSTEM=url` 配置源系统业务 API，配置后执行 `docker compose --profile connectors up -d worker` 启用投递。未配置时 Worker 默认不启动，不要发出源系统控制指令。

备份会短暂停 API/Worker 以取得数据库与证据文件一致的备份包，结束后重启；恢复默认只进入新数据库和独立对象卷，不修改当前生产库：

```bash
bash deploy/scripts/backup.sh /existing/backup-parent
bash deploy/scripts/restore.sh /existing/backup-parent/qms-TIMESTAMP qms_restore_drill
```

备份包包括数据库 dump、证据文件和 SM3 清单；恢复拒绝非空目标并复核完整性。恢复切换及删除旧卷必须另行人工审批，禁止直接运行 `docker compose down -v`。初始化成功后从 `.env` 清除初始账号密码，后续维护通过临时环境变量注入。配置包含密钥时只执行 `docker compose config -q`，不要输出完整 Compose 配置。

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

云效 CI/CD 当前暂停，待开发完成后由用户恢复；本部署包不修改或启用流水线。恢复前仍须在本地执行上述 Rust、前端与端到端验收检查。

## 设计约束

- 客户需求不进入 Rust 内核与基础表，只能在 FDE 层通过契约与 Trait 组装；行业差异沉淀在 L2。
- 所有租户表开启行级安全（RLS）与 `tenant_isolation` 策略。
- 写接口必须携带 `Idempotency-Key`；同一键同一载荷重放返回首结果，不同载荷拒绝并告警。幂等记录先占位、执行成功后回填，失败释放，保证回执不被重复应用。
- 发送或出队不等于已核实：写回源系统的指令必须取得回执并核对实际状态后才视为生效。

## 文档

- 最终方案：`docs/feishu/omni-qms/05-最终方案.md`
- 离线汇报稿：`docs/omni-qms-overview.html`、`docs/分层架构.html`、三份行业 CEO 销售稿
- 旧系统资料归档于 `docs/archive/`，不再开发
