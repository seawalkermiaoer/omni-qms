# OMNI-QMS 项目规则

## 0. 每个任务先选技能

开工前先浏览已安装技能列表，命中的用 Skill 工具先调用，再动手；没有匹配的就直接做，不要为凑数调用无关技能。

| 任务类型 | 技能 |
| --- | --- |
| Rust 内核 / API / SQLx / 迁移 | `rust-pro` |
| React / TypeScript 前端 | `afrexai-react-production`、`frontend-development` |
| 界面与视觉设计 | `ui-ux-pro-max`、`frontend-design`、`forge-team:frontend-design-implementation` |
| HTML 汇报稿 / 演示页 | `ui-ux-pro-max-skill:slides`、`frontend-design` |
| 浏览器验证、截图、性能、无障碍 | `chrome-devtools-mcp:chrome-devtools`、`chrome-devtools-mcp:a11y-debugging`、`in-app-browser:skills` |
| 飞书文档 / 知识库 / 表格 / 多维表格 | `lark:lark-doc`、`lark:lark-wiki`、`lark:lark-sheets`、`lark:lark-base` |
| 云效代码库 / 流水线 | `alibabacloud-devops:alibabacloud-devops` |
| PPT / Word / Excel | `Presentations:pptx`、`office-docx:docx`、`office-excel:excel` |
| 交互图解、仪表盘 | `qoder-canvas:canvas` |
| 复杂多步任务规划 | `planning-with-files` |
| 找不到合适技能 | `find-skills`、`qoder-find-extensions:find-extensions` |

## 1. 目标与真源

- OMNI-QMS 是唯一目标系统；旧系统已归档至 `docs/archive/`，不再开发。
- 方案真源：`docs/feishu/omni-qms/05-最终方案.md`。代码、文档、销售材料与之冲突时以它为准。
- 商业目标：第一年 5 个客户 50 万，第二年 200 万，第三年 500 万；食品为首个种子行业。设计要经得起政府检查视角的审视——帮企业真正管好质量，而不是做演示。

## 2. 架构边界（不可违反）

- 平台是 ERP/MES/WMS/LIMS 等之上的质量决策与证据层。QMS 数据来自其他系统，源系统拥有事实；不重建业务主账，不直连写源系统数据库。
- 客户需求绝不写进 Rust 内核（`crates/qms-kernel`）与基础表；只能通过四大契约 + Trait 在 FDE 层组装。
- 行业差异沉淀在 L2，客户差异留在 L3 FDE。前线经验走「发现 → 复盘 → 升格沉淀」飞轮回收到 L2/L1。
- 控制指令经 Outbox 写回源系统业务 API。发送或出队不等于已核实，必须取得回执并核对实际状态。
- 所有租户表开启 RLS 与 `tenant_isolation` 策略。

## 3. 开发流程

- TDD：先写失败测试（kernel / api 集成 / vitest），再实现，最后补 Playwright e2e（`apps/web/e2e`）。
- 交付前全绿才算完成：
  1. `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets`、`cargo test --workspace`
  2. `apps/web` 下 `npm run typecheck`、`npx vitest run`、`npm run build`
  3. `bash scripts/e2e-acceptance.sh`（chromium + Pixel 7 各跑一遍，共用一个库）
- e2e spec 必须能在同一数据库上连跑两遍：使用独占的源系统，不留待消费的 outbox 消息。
- 汇报只写实跑结果，如实列出剩余缺口；有红灯不得宣称完成。
- 前端保留按业务分组的传统菜单，且必须国际化（菜单、表单、校验、状态都走中英文切换）；智能工作台仍是默认入口与迭代重点。

## 4. 本地环境（Windows）

- `run-dev.bat` 启动内置 PostgreSQL（`.tools\postgres`，55432）、API（8080）、Vite（5173）。
- Node 在 `C:\Program Files\nodejs`，不在 Bash PATH 上，需每条命令前 `export PATH`。没有 python / make。
- API 运行时二进制被锁，重编前先停 API；验收脚本启动期间不要跑 cargo。

## 5. 文档与销售材料

- 离线 HTML 放在 `docs/`（已 gitignore），所有汇报稿沿用同一套深蓝 + 青绿风格。
- 内容按行业真实定制，符合中国法规，法规引用写明出处与生效日期。
- 不得夸大：不写具名客户、不编造 ROI、不承诺必过检查或审核、不宣称 AI 已就绪或秒级追溯。
- 交付前在浏览器检查电脑端与手机端显示。

## 6. 协作与安全

- 能自己查清的不要问用户；只问必须由用户决定或提供的事项，且合并成一次提问。
- 推送、建 PR、改流水线、删除文件等共享或不可逆操作仍需确认。云效 CI/CD 暂停，待开发完成后由用户恢复。
- 绝不记录、复述或提交 token、cookie、密钥；`.env` 不入库。用户若在对话中贴出密钥，提醒其作废重建。
- 不修改用户的数据文件；需要测试数据时用验收脚本自建的 `qms_e2e` 库。
