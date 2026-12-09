# Playwright 端到端验收

<cite>
**本文引用的文件**
- [scripts/e2e-acceptance.sh](file://scripts/e2e-acceptance.sh)
- [scripts/e2e-acceptance.test.mjs](file://scripts/e2e-acceptance.test.mjs)
- [run-dev.bat](file://run-dev.bat)
- [apps/web/package.json](file://apps/web/package.json)
- [apps/web/playwright.config.ts](file://apps/web/playwright.config.ts)
- [apps/web/e2e/support/api.ts](file://apps/web/e2e/support/api.ts)
- [apps/web/e2e/support/ui.ts](file://apps/web/e2e/support/ui.ts)
- [apps/web/e2e/acceptance-gates.spec.ts](file://apps/web/e2e/acceptance-gates.spec.ts)
- [apps/web/e2e/act-as-delegation.spec.ts](file://apps/web/e2e/act-as-delegation.spec.ts)
- [apps/web/e2e/ai-evidence.spec.ts](file://apps/web/e2e/ai-evidence.spec.ts)
- [apps/web/e2e/attachments.spec.ts](file://apps/web/e2e/attachments.spec.ts)
- [apps/web/e2e/capa-recall.spec.ts](file://apps/web/e2e/capa-recall.spec.ts)
- [apps/web/e2e/contract-manufacturing.spec.ts](file://apps/web/e2e/contract-manufacturing.spec.ts)
- [apps/web/e2e/delivery-package.spec.ts](file://apps/web/e2e/delivery-package.spec.ts)
- [apps/web/e2e/idempotency-scope.spec.ts](file://apps/web/e2e/idempotency-scope.spec.ts)
- [apps/web/e2e/manual-fallback.spec.ts](file://apps/web/e2e/manual-fallback.spec.ts)
- [apps/web/e2e/retention.spec.ts](file://apps/web/e2e/retention.spec.ts)
- [apps/web/e2e/sync-reconciliation.spec.ts](file://apps/web/e2e/sync-reconciliation.spec.ts)
- [apps/web/e2e/versionless-source.spec.ts](file://apps/web/e2e/versionless-source.spec.ts)
- [crates/qms-api/src/bin/qms-admin.rs](file://crates/qms-api/src/bin/qms-admin.rs)
</cite>

## 目录

1. [引言](#引言)
2. [执行入口与完整流程](#执行入口与完整流程)
3. [环境变量清单](#环境变量清单)
4. [Playwright 配置要点](#playwright-配置要点)
5. [会话登录与带幂等键的请求封装](#会话登录与带幂等键的请求封装)
6. [页面等待与导航助手](#页面等待与导航助手)
7. [验收用例分类](#验收用例分类)
8. [失败后的回归补充步骤](#失败后的回归补充步骤)
9. [稳定执行要求与安全约束](#稳定执行要求与安全约束)
10. [从开发环境开始的一整套命令](#从开发环境开始的一整套命令)
11. [结论](#结论)

## 引言

这套 Playwright 端到端验收不是单纯的界面点击脚本，而是对 OMNI-QMS 整体运行状态的闭环检查：数据库由 `qms-admin prepare` 重新准备，API、对象存储、outbox worker、源系统代理、委托授权和浏览器工作区被组装成一次可重复的环境，随后用两个 Playwright project 完成 UI 与 API 的组合断言，最后再回到数据库确认异步 outbox 消息已经消费。

理解这份文档的顺序建议如下：

- 先了解一键脚本做了什么，避免在手动启动时遗漏依赖；
- 再看环境变量，这是区分“开发与调试”以及“验收”的关键；
- 然后理解 Playwright 如何通过 `E2E_API_BASE_URL` 拿到同一套服务；
- 接着掌握 `support/api.ts` 和 `support/ui.ts` 提供的调用方式；
- 最后按业务分组定位验收用例，并学会失败后如何补断言。

```mermaid
flowchart TD
    Start(["执行 scripts/e2e-acceptance.sh"]) --> Env["解析 PostgreSQL、端口与数据库名"]
    Env --> ValidEnv{"参数与安全校验通过？"}
    ValidEnv -->|否| Abort["打印错误并退出"]
    ValidEnv -->|是| PortProbe["使用 Node 独占探测 QMS_HTTP_PORT"]
    PortProbe --> DbDrop["删除目标 qms_e2e 数据库"]
    DbDrop --> Prepare["qms-admin prepare 建库与迁移"]
    Prepare --> WorkerBuild["编译 qms-outbox-worker"]
    WorkerBuild --> ApiStart["以专用令牌与 object store 启动 qms-api"]
    ApiStart --> HealthLoop["最多轮询九十个 /health 直至就绪"]
    HealthLoop --> Playwright["设置 E2E_API_BASE_URL 并执行 Playwright"]
    Playwright --> CheckPending["查询 outbox_messages 中仍为 PENDING 的控制命令"]
    CheckPending --> Passed{"是否为零？"}
    Passed -->|否| Fail["报告残留待处理命令并退出"]
    Passed -->|是| Done(["验收通过"])
```

**图表来源**
- [scripts/e2e-acceptance.sh:1-178](file://scripts/e2e-acceptance.sh#L1-L178)
- [crates/qms-api/src/bin/qms-admin.rs:1-20](file://crates/qms-api/src/bin/qms-admin.rs#L1-L20)

### 执行入口与完整流程

`scripts/e2e-acceptance.sh` 是整个验收流程的单一入口，它把环境准备、进程控制、浏览器测试和最终一致性校验串联在一起。其核心责任可分为七阶段。

**第一阶段：构建 Windows 自包含工具链路径。** 脚本固定 `RUSTUP_HOME`、`CARGO_HOME`、`RUSTUP_TOOLCHAIN=stable-x86_64-pc-windows-gnu`，并把 node 可执行目录与本仓库 `.tools/cargo/bin` 加入 `PATH`。这使本地没有全局安装 Rust、Cargo 或 node 也能运行。Windows 打包的 GNU toolchain 不提供 GNU assembler，无法直接生成原始动态库导入库，因此脚本会把 self-contained lib 拷贝为 `lib<name>.dll.a` 别名，供链接期使用。

**第二阶段：读取并限制 PostgreSQL 参数。** `PGHOST`、`PGPORT`、`PGUSER` 分别以 `127.0.0.1`、`55432`、`qms` 作为默认值。脚本随后拒绝非大写环境变量名，确保实际指向的是本机的 bundled PostgreSQL。此外还要求 `PGHOST` 必须为 `127.0.0.1`、`PGUSER` 必须为 `qms`，且不能通过 `PGSERVICE`、`PGHOSTADDR` 绕过，否则视为不安全用法并提前失败。

**第三阶段：校验命名白名单与端口。** `QMS_E2E_DB` 必须匹配 `qms_e2e` 或 `qms_e2e_[a-z0-9_]+`，长度不超过六十三字节。`QMS_HTTP_PORT` 必须是有效端口整数，并且显式禁止 `8080`。这样开发服务的 `http://127.0.0.1:8080/health` 不会因为自动化脚本误用而被抢占。

**第四阶段：保护 object store。** `QMS_OBJECT_STORE_ROOT` 会被解析为绝对路径，并要求位于当前仓库的 `.tools` 目录下，目录名只能是 `e2e-object-store` 或以连字符加上字母、数字和下划线结尾的形式。解析成功但不受仓库 `.tools` 约束的路径会直接拒绝。这一步防止对象存储落入用户主目录或其他项目根，从而降低误删风险。

**第五阶段：创建隔离数据库并完成迁移。** 脚本使用 `DROP DATABASE IF EXISTS ... WITH (FORCE)` 清空历史数据，再以 `cargo run --bin qms-admin --prepare` 建立新库、执行迁移和 seed。`--create-database $DB` 让同一个脚本既能应对全新机器，也能在已有库上安全恢复。

**第六阶段：构建 worker 并启动 API。** 编译后的 outbox worker 输出到 `target/debug` 下的 `qms-outbox-worker.exe`，其可执行路径通过 `E2E_WORKER_BIN` 暴露给后续环境。API 则绑定 `QMS_HTTP_HOST=127.0.0.1`，并使用一组专用 agent、source、source-b 令牌及 actor_id、tenant_id。启动完成后，脚本最多轮询九十个健康检查，每次间隔一秒。如果进程中途退出，也会立即返回失败，而不是继续盲目驱动浏览器。

**第七阶段：执行 Playwright 并做终态断言。** 进入 `apps/web` 目录后，将 `E2E_API_BASE_URL` 设置为本次启动的 HTTP 地址，再执行 `npm run test:e2e`。Playwright 通过自身 `webServer` 启动前端服务，并通过注入变量拿到后端地址。测试结束后，脚本查询 `outbox_messages.status='PENDING'`，其中 `cloudevent->'data'->>'target_source_system' IS NOT NULL` 的消息数量必须为零。只要还有待控制的出队记录，验收就明确失败。

```mermaid
sequenceDiagram
    participant Operator as "开发者"
    participant Shell as "e2e-acceptance.sh"
    participant Postgres as "PostgreSQL"
    participant Admin as "qms-admin"
    participant Worker as "qms-outbox-worker"
    participant Api as "qms-api"
    participant PW as "Playwright"
    participant Frontend as "Vite Web Server"

    Operator->>Shell: "执行脚本"
    Shell->>Postgres: "校验 PGHOST/PGPORT/PGUSER 与命名白名单"
    Shell->>Postgres: "删除并重建 QMS_E2E_DB"
    Shell->>Admin: "qms-admin prepare"
    Admin->>Postgres: "创建数据库并执行迁移"
    Shell->>Worker: "编译 outbox worker"
    Shell->>Api: "以专用令牌与对象存储启动"
    loop "最多九十次"
        Shell->>Api: "GET /health"
        Api-->>Shell: "健康响应或尚未就绪"
    end
    Shell->>PW: "传递 E2E_API_BASE_URL"
    PW->>Frontend: "启动前端 webServer"
    PW->>Api: "发起认证、业务事件与附件请求"
    PW-->>Shell: "测试结果"
    Shell->>Postgres: "检查 outbox_messages.pending"
    Postgres-->>Shell: "零或非零计数"
    Shell-->>Operator: "通过或失败信息"
```

**图表来源**
- [scripts/e2e-acceptance.sh:1-178](file://scripts/e2e-acceptance.sh#L1-L178)
- [crates/qms-api/src/bin/qms-admin.rs:1-20](file://crates/qms-api/src/bin/qms-admin.rs#L1-L20)

**小节来源**
- [scripts/e2e-acceptance.sh:1-178](file://scripts/e2e-acceptance.sh#L1-L178)
- [crates/qms-api/src/bin/qms-admin.rs:1-20](file://crates/qms-api/src/bin/qms-admin.rs#L1-L20)

### 环境变量清单

验收脚本不直接使用 shell 中的全部环境变量，而是在内部构造一系列 `QMS_*` 变量传给 API。下表按作用域说明这些变量及其含义。

| 环境变量 | 位置与作用 | 默认值或约束 | 相关来源 |
|---|---|---:|---|
| `PGHOST` | 指定 PostgreSQL 主机，仅允许 `127.0.0.1` | `127.0.0.1` | [scripts/e2e-acceptance.sh:15-16](file://scripts/e2e-acceptance.sh#L15-L16)、[scripts/e2e-acceptance.sh:52-62](file://scripts/e2e-acceptance.sh#L52-L62) |
| `PGPORT` | PostgreSQL 端口，限一至六万五千五百三十五 | `55432` | [scripts/e2e-acceptance.sh:16](file://scripts/e2e-acceptance.sh#L16)、[scripts/e2e-acceptance.sh:64-73](file://scripts/e2e-acceptance.sh#L64-L73) |
| `PGUSER` | PostgreSQL 用户名，只能为 `qms` | `qms` | [scripts/e2e-acceptance.sh:17](file://scripts/e2e-acceptance.sh#L17)、[scripts/e2e-acceptance.sh:52-62](file://scripts/e2e-acceptance.sh#L52-L62) |
| `QMS_E2E_DB` | 验收专属数据库，匹配 `qms_e2e` 或 `qms_e2e_[a-z0-9_]+` | `qms_e2e` | [scripts/e2e-acceptance.sh:30](file://scripts/e2e-acceptance.sh#L30)、[scripts/e2e-acceptance.sh:80-83](file://scripts/e2e-acceptance.sh#L80-L83) |
| `QMS_HTTP_PORT` | API 监听端口，保留 `8080` 给开发服务 | 优先于默认 `8081` | [scripts/e2e-acceptance.sh:31](file://scripts/e2e-acceptance.sh#L31)、[scripts/e2e-acceptance.sh:85-92](file://scripts/e2e-acceptance.sh#L85-L92) |
| `QMS_OBJECT_STORE_ROOT` | 对象存储目录，必须在 `.tools` 下且名称符合 e2e 规则 | 仓库相对 `.tools/e2e-object-store` | [scripts/e2e-acceptance.sh:32](file://scripts/e2e-acceptance.sh#L32)、[scripts/e2e-acceptance.sh:96-108](file://scripts/e2e-acceptance.sh#L96-L108) |
| `QMS_AGENT_TOKEN` | Agent 服务令牌 | `test-agent-token-...` | [scripts/e2e-acceptance.sh:114-130](file://scripts/e2e-acceptance.sh#L114-L130) |
| `QMS_AGENT_ACTOR_ID` | Agent 身份标识 | `aaaa0000-...0002` | [scripts/e2e-acceptance.sh:109-130](file://scripts/e2e-acceptance.sh#L109-L130) |
| `QMS_AGENT_TENANT_ID` | Agent 所属租户 | `11111111-...1111` | [scripts/e2e-acceptance.sh:108-130](file://scripts/e2e-acceptance.sh#L108-L130) |
| `QMS_SOURCE_TOKEN` | 源系统 A 令牌 | `test-source-token-...` | [scripts/e2e-acceptance.sh:114-130](file://scripts/e2e-acceptance.sh#L114-L130) |
| `QMS_SOURCE_ACTOR_ID` | 源系统 A 身份标识 | `aaaa0000-...0003` | [scripts/e2e-acceptance.sh:109-130](file://scripts/e2e-acceptance.sh#L109-L130) |
| `QMS_SOURCE_TENANT_ID` | 源系统 A 所属租户 | 与 Agent 同租户 | [scripts/e2e-acceptance.sh:108-130](file://scripts/e2e-acceptance.sh#L108-L130) |
| `QMS_SOURCE_B_TOKEN` | 源系统 B 令牌 | `test-source-b-token-...` | [scripts/e2e-acceptance.sh:114-130](file://scripts/e2e-acceptance.sh#L114-L130) |
| `QMS_SOURCE_B_ACTOR_ID` | 源系统 B 身份标识 | `aaaa0000-...0006` | [scripts/e2e-acceptance.sh:109-130](file://scripts/e2e-acceptance.sh#L109-L130) |
| `QMS_SOURCE_B_TENANT_ID` | 源系统 B 所属租户 | 与 Agent 同租户 | [scripts/e2e-acceptance.sh:108-130](file://scripts/e2e-acceptance.sh#L108-L130) |
| `E2E_API_BASE_URL` | Playwright 与 `support/api.ts` 使用的后端根地址 | `http://127.0.0.1:8081` | [scripts/e2e-acceptance.sh:171](file://scripts/e2e-acceptance.sh#L171)、[apps/web/e2e/support/api.ts:14-26](file://apps/web/e2e/support/api.ts#L14-L26) |
| `E2E_QA_EMAIL` / `E2E_QA_PASSWORD` | QA 账号凭据，可在不同实例覆盖 | `qa@example.test`、`QaPass123!` | [apps/web/e2e/support/api.ts:37-43](file://apps/web/e2e/support/api.ts#L37-L43) |

注意几个容易被忽略的细节：

- 脚本对外暴露 `QMS_AGENT_TOKEN`、`QMS_SOURCE_TOKEN`、`QMS_SOURCE_B_TOKEN`，但明确要求这些值不得进入浏览器。浏览器只应驱动人类用户的登录界面，Agent 和 Source 身份必须从 Node 侧发起 API 调用。
- `E2E_API_BASE_URL` 不能包含凭据、查询字符串或哈希；Playwright 配置与 `support/api.ts` 都会把它当成严格格式校验。
- 开发启动器 `run-dev.bat` 把 `QMS_HTTP_PORT` 设为 `8080`，因此验收脚本主动排除该端口可以避免两类进程互相占用。
- `E2E_BASE_URL` 是前端地址，而验收脚本只传入 `E2E_API_BASE_URL`；Playwright 会自动把 `E2E_API_BASE_URL` 注入到自身 `webServer.env`。

**小节来源**
- [scripts/e2e-acceptance.sh:1-178](file://scripts/e2e-acceptance.sh#L1-L178)
- [apps/web/e2e/support/api.ts:1-60](file://apps/web/e2e/support/api.ts#L1-L60)
- [apps/web/playwright.config.ts:1-42](file://apps/web/playwright.config.ts#L1-L42)
- [run-dev.bat:1-35](file://run-dev.bat#L1-L35)

### Playwright 配置要点

`apps/web/playwright.config.ts` 的核心设计是把浏览器地址和 API 地址都变成强制校验输入，同时保证每个验收进程拥有自己的前端实例。

| 配置项 | 行为 |
|---:|---|
| `testDir` | 统一使用 `./e2e` |
| `fullyParallel` | 关闭完全并行，避免多个浏览器实例共享同一数据库资源 |
| `workers` | 固定为一 |
| `retries` | 归零，便于判断真实稳定性 |
| `reporter` | 使用列表输出与 HTML 报告，报告自动不打开 |
| `trace` | 只在失败时保留 trace |
| `screenshot` | 只在失败时截图 |
| `video` | 只在失败时保留视频 |
| `webServer.command` | 执行 `npm run dev`，使用 `--host`、`--port` 与 `--strictPort` |
| `webServer.url` | 校验前端根 URL |
| `webServer.reuseExistingServer` | 关闭复用，确保每次验收都是干净进程 |
| `webServer.env.E2E_API_BASE_URL` | 把 API 根地址传给被测前端 |
| `projects` | Chromium 桌面 Chrome 与 Pixel 7 移动两个 device |

**chromium headless 与设备模拟。** Playwright 通过 `devices['Desktop Chrome']` 与 `devices['Pixel 7']` 同时生成 desktop 与 mobile 两组上下文。虽然配置文件未直接声明 `headless`，但验收脚本没有启动交互式浏览器环境，因此在 CI 或控制台中运行时会以 headless chromium 执行。Pixel 7 项目会覆盖视口分辨率、user agent 与触摸语义，适合验证移动端菜单折叠、抽屉按钮和表单输入。

**为什么可以同时跑两遍。** Playwright 默认不使用并发 worker，两个 project 串行执行。同时它们共享同一个 `qms_e2e` 数据库，但因为以下原因仍可连续运行：

- 数据库在进入 Playwright 之前已被 `DROP DATABASE ... WITH (FORCE)` 重置；
- 所有业务引用号都由 `uniqueRef` 生成；
- 用例注释中明确说明，门禁等历史类断言是“继续上次记录”而非重复关闭；
- 同步对账项目通过 `test.info().project.name` 选择不同的源系统窗口，避免两个 project 抢占同一源系统 checkpoint。

`localHttpTarget` 函数是重要安全边界：URL 必须以 `http://`、回环地址和一位到五位的端口开头，不允许凭据、查询、哈希或开发端口占位，否则会直接抛出错误。这对防止测试意外指向外部服务很关键。

```mermaid
flowchart LR
    Env["环境变量<br/>E2E_BASE_URL、E2E_API_BASE_URL"] --> Validate["localHttpTarget 正则校验"]
    Validate --> OK{"格式合法？"}
    OK -->|否| Throw["抛出错误"]
    OK -->|是| Config["defineConfig"]
    Config --> Web["webServer 启动 Vite"]
    Config --> ProjectDesktop["chromium 桌面设备"]
    Config --> ProjectMobile["Pixel 7 移动设备"]
    Web --> Run["串行执行 apps/web/e2e/*.spec.ts"]
```

**图表来源**
- [apps/web/playwright.config.ts:1-42](file://apps/web/playwright.config.ts#L1-L42)

**小节来源**
- [apps/web/playwright.config.ts:1-42](file://apps/web/playwright.config.ts#L1-L42)
- [apps/web/package.json:1-38](file://apps/web/package.json#L1-L38)

### 会话登录与带幂等键的请求封装

`apps/web/e2e/support/api.ts` 提供两类能力。第一类是人类视角的业务登录，第二类是服务视角的无界面 API 调用。

**会话模型。** `loginApi(credentials)` 向 `/api/v1/auth/login` 发送用户名和密码，成功后解构出 `token`、`actor.id`、`actor.tenant_id`、`actor.kind` 和 `actor.display_name`，并封装为 `Session` 对象。业务用例通常需要保存这个 `Session`，再用它访问权限受控的资源。

**`CallOptions` 支持的字段：**

| 选项 | 类型 | 作用 |
|---:|---|---|
| `token` | `string` | 作为 `Authorization: Bearer` 头部 |
| `ifMatch` | `string` | 作为 `If-Match` 头，用于版本控制 |
| `idempotencyKey` | `string \| null` | 控制幂等键策略 |
| `body` | `unknown` | 以 `application/json` 发送 |
| `headers` | `Record<string,string>` | 额外透传请求头 |

**`call` 的行为：**

- GET 请求不会自动添加 `Idempotency-Key`；
- POST、PATCH、PUT 未显式传入 `null` 时自动插入随机 UUID；
- 响应的 `x-idempotent-replay` 会被转换为 `replayed` 布尔值；
- `must(result, expected, label)` 对期望状态码失败时抛出包含实际状态码与响应体的错误，便于定位问题。

**幂等性关键点：** `idempotencyKey === null` 表示“不发送幂等键”，可用于需要服务端每次都产生新结果的写入场景；而相同 key 的重复调用必须返回相同的 `id` 与 `version`，且 `replayed` 为 `true`。这在 `idempotency-scope.spec.ts` 中被用来确认源事件不可重复落库。

`loginAs` 以外的辅助方法，例如 `createSourceRecord`、`inspectionPayload`、`errorCode`、`uniqueRef`、`isoOffsetDays` 以及 `recordSimulatedDelivery`，都是为验收用例减少样板代码而存在的。特别注意：Agent、Source A、Source B 三个身份的服务令牌来自环境变量，不应出现在任何浏览器网络面板或截图内。

```mermaid
classDiagram
    class CallOptions {
        +string token
        +any body
        +string ifMatch
        +string idempotencyKey
        +Record~string,string~ headers
    }

    class ApiResult~T~ {
        +number status
        +T body
        +boolean replayed
    }

    class Session {
        +string token
        +string actorId
        +string tenantId
        +string actorType
        +string displayName
    }

    class SupportApi {
        +string apiBaseUrl
        +Credentials QA
        +Credentials DIRECTOR
        +Credentials TENANT_B_QA
        +Credentials OPERATOR
        +call(method, path, options) ApiResult
        +must(result, expected, label) T
        +loginApi(credentials) Promise~Session~
        +createSourceRecord(input, token) Promise~Record~
        +uniqueRef(prefix) string
    }

    SupportApi --> CallOptions : "使用"
    SupportApi --> ApiResult : "返回"
    SupportApi --> Session : "创建"
```

**图表来源**
- [apps/web/e2e/support/api.ts:1-200](file://apps/web/e2e/support/api.ts#L1-L200)

**小节来源**
- [apps/web/e2e/support/api.ts:1-200](file://apps/web/e2e/support/api.ts#L1-L200)
- [apps/web/e2e/idempotency-scope.spec.ts:1-60](file://apps/web/e2e/idempotency-scope.spec.ts#L1-L60)

### 页面等待与导航助手

`apps/web/e2e/support/ui.ts` 的职责是用稳定的无障碍标签完成页面交互，而不是依赖任意 CSS 选择器。

| 函数 | 输入 | 行为 |
|---:|---|---|
| `loginAs(page, credentials)` | Page 与可选 Credentials | 打开首页、填入邮箱密码、点击“登录质量工作台”，并断言“退出登录”按钮可见 |
| `openBusinessPage(page, name)` | Page 与菜单名称 | 桌面端展开菜单，移动端保持抽屉可用；按业务导航查找 link，点击后断言 hash 已跳转，再收起菜单 |
| `openEvent(page, title)` | Page 与事件标题 | 如当前不在事件列表，先回到质量事件页，再打开具体事件并断言二级标题可见 |
| `reloadAndOpen(page, title)` | Page 与事件标题 | 刷新后再次打开事件 |

这几个 helper 的重要原则是：

- 使用 `getByLabel`、`getByRole`、`getByNavigation`、`getByText` 等语义化查询；
- 对可能存在的中文和英文导航名称支持正则；
- 使用 `expect.poll` 等待 hash 真正更新；
- 不要直接拼接路由，而是依赖页面自身导航结果。

需要注意的是，UI 层只能表达人类操作；Agent、Source、Source-B 的身份和数据必须由 `support/api.ts` 驱动。两者分工清晰，才能准确模拟“人工复核”“委托授权”“审计回放”等跨通道流程。

```mermaid
flowchart TD
    Open(["打开被测页面"]) --> EnterLogin["填写邮箱和密码"]
    EnterLogin --> ClickLogin["点击登录质量工作台"]
    ClickLogin --> LogoutVisible{"退出登录按钮可见？"}
    LogoutVisible -->|是| Menu["根据视图决定是否展开菜单"]
    LogoutVisible -->|否| Fail["断言失败"]
    Menu --> FindLink["按业务导航查找链接"]
    FindLink --> ClickLink["点击链接"]
    ClickLink --> HashCheck{"URL hash 已变化？"}
    HashCheck -->|否| Poll["poll 等待导航完成"]
    HashCheck -->|是| Verify["验证标题或菜单收起状态"]
    Verify --> End(["页面就绪"])
```

**图表来源**
- [apps/web/e2e/support/ui.ts:1-38](file://apps/web/e2e/support/ui.ts#L1-L38)

**小节来源**
- [apps/web/e2e/support/ui.ts:1-38](file://apps/web/e2e/support/ui.ts#L1-L38)

### 验收用例分类

`apps/web/e2e` 下的每个 spec 文件对应一段端到端验收范围。为避免逐行解释全部文件，这里按业务分组列出主要职责与相关文件，并用表格汇总映射关系。

| 验收分组 | 代表性用例文件 | 主要断言目标 |
|---:|---|---|
| 门禁 | `acceptance-gates.spec.ts` | 五个准入门、缺陷、轮次、签核与证据闭包，不通过浏览器而是多会话 API 组合 |
| 委托 | `act-as-delegation.spec.ts` | Agent 基于服务端授权修改事件严重度，人工在界面受理，撤销后审计保留 |
| AI 证据 | `ai-evidence.spec.ts` | 缺少生成证据的起草被拒，留存模型/Prompt 版本，支持审计回放而不承诺逐字重算结果 |
| 附件 | `attachments.spec.ts` | 图片摘要、大小、内容一致性与审计链 |
| CAPA/召回 | `capa-recall.spec.ts` | 纠正预防措施与召回生命周期 |
| 合同制造 | `contract-manufacturing.spec.ts` | 合同制造相关的职责与状态流转 |
| 交付包 | `delivery-package.spec.ts` | 缺失源映射、差额、验收门、运行 SOP、告警责任人、数据出口 |
| 基因链 | `genealogy.spec.ts`、`duty-chain.spec.ts`、`quality-chain.spec.ts` | 来源追溯、职责链与质量链 |
| 幂等 | `idempotency-scope.spec.ts` | 同一幂等键重放返回相同 id/version，且 `replayed=true` |
| 手动回退 | `manual-fallback.spec.ts` | 人工回退后业务流程和审计的正确性 |
| 保留 | `retention.spec.ts` | 保留策略触发和到期状态 |
| 同步 reconcile | `sync-reconciliation.spec.ts` | 源系统 checkpoint、对账报告、gap 检测 |
| 版本无关 Source | `versionless-source.spec.ts` | 不含版本号的事件仍能正确进入工作流，并与有版本 Source 共存 |

**门禁验收的特殊性。** `acceptance-gates.spec.ts` 中没有浏览器操作，而是用多个 `Session` 模拟人类角色，直接断言 `DATA_INGESTION`、`QUALITY_EXECUTION`、`BUSINESS_CLOSURE`、`SECURITY_CONTINUITY`、`GO_LIVE_SIGNOFF` 的状态、阻断项、最新轮次与 `SIGN_OFF_ITEMS` 的签核项。其注释明确指出：多次运行同一数据库是安全的，因为历史记录是追加式的，已关闭的门只会断言关闭而不会被重复关闭。

**幂等与版本无关 Source 的关系。** `idempotency-scope.spec.ts` 强调 `Idempotency-Key` 应在“同一源事件范围”内生效，而 `versionless-source.spec.ts` 关注不包含 `source_version` 的数据能否正常入库。两者共同保证 Source 接入既有幂等保护，又不强制上游携带版本号。

**同步对账的双 project 影响。** `sync-reconciliation.spec.ts` 根据 `test.info().project.name` 切换 MES 或 WMS，因为两个 project 共享数据库，每个源系统的 sync checkpoint 必须分开。这一模式也可以复制到其他需要并列对比的 spec。

```mermaid
graph TB
    Gates["门禁验收"]
    Delegation["委托验收"]
    AiEvidence["AI 证据"]
    Attachments["附件"]
    CapaRecall["CAPA/召回"]
    ContractMfg["合同制造"]
    Delivery["交付包"]
    Chain["基因链与质量链"]
    Idem["幂等"]
    Manual["手动回退"]
    Retention["保留"]
    Sync["同步对账"]
    Versionless["版本无关 Source"]

    Gates --> Delivery
    Delegation --> Chain
    AiEvidence --> GateS
    Attachments --> GateS
    CapaRecall --> GateS
    ContractMfg --> Delivery
    Idem --> Versionless
    Sync --> Delivery
    Manual --> GateS
    Retention --> GateS
```

**图表来源**
- [apps/web/e2e/acceptance-gates.spec.ts:1-80](file://apps/web/e2e/acceptance-gates.spec.ts#L1-L80)
- [apps/web/e2e/delivery-package.spec.ts:1-75](file://apps/web/e2e/delivery-package.spec.ts#L1-L75)
- [apps/web/e2e/idempotency-scope.spec.ts:1-60](file://apps/web/e2e/idempotency-scope.spec.ts#L1-L60)
- [apps/web/e2e/versionless-source.spec.ts:1-30](file://apps/web/e2e/versionless-source.spec.ts#L1-L30)
- [apps/web/e2e/sync-reconciliation.spec.ts:1-40](file://apps/web/e2e/sync-reconciliation.spec.ts#L1-L40)

**小节来源**
- [apps/web/e2e/acceptance-gates.spec.ts:1-80](file://apps/web/e2e/acceptance-gates.spec.ts#L1-L80)
- [apps/web/e2e/act-as-delegation.spec.ts:1-70](file://apps/web/e2e/act-as-delegation.spec.ts#L1-L70)
- [apps/web/e2e/ai-evidence.spec.ts:1-60](file://apps/web/e2e/ai-evidence.spec.ts#L1-L60)
- [apps/web/e2e/attachments.spec.ts:1-70](file://apps/web/e2e/attachments.spec.ts#L1-L70)
- [apps/web/e2e/delivery-package.spec.ts:1-75](file://apps/web/e2e/delivery-package.spec.ts#L1-L75)
- [apps/web/e2e/idempotency-scope.spec.ts:1-60](file://apps/web/e2e/idempotency-scope.spec.ts#L1-L60)
- [apps/web/e2e/manual-fallback.spec.ts:1-30](file://apps/web/e2e/manual-fallback.spec.ts#L1-L30)
- [apps/web/e2e/retention.spec.ts:1-30](file://apps/web/e2e/retention.spec.ts#L1-L30)
- [apps/web/e2e/sync-reconciliation.spec.ts:1-40](file://apps/web/e2e/sync-reconciliation.spec.ts#L1-L40)
- [apps/web/e2e/versionless-source.spec.ts:1-30](file://apps/web/e2e/versionless-source.spec.ts#L1-L30)

### 失败后的回归补充步骤

当一套 acceptance 出现断言失败时，推荐按以下步骤收敛问题：

1. **找到失败的 `it` 或 `test`。** Playwright 的报告以单个浏览器项目为单位，先在 HTML 报告中定位具体文件。若两个 project 都失败，重点看更具体的那一个。
2. **阅读失败消息中的 `label`。** `support/api.ts` 的 `must` 会带上 `label`，例如登录邮箱、创建源记录、读取附件内容等描述。这条信息通常比浏览器截图更快说明是哪个 API 调用的结果异常。
3. **确认是否只是环境问题。** 如果是 `QMS_HTTP_PORT`、`QMS_OBJECT_STORE_ROOT` 或 `E2E_API_BASE_URL` 的问题，`e2e-acceptance.sh` 会在 Playwright 之前就失败，不需要分析 UI 日志。
4. **重新运行验收脚本复现。** 由于脚本会删除并重建 `qms_e2e` 数据库，第二次执行能消除上次用例留下的临时对象、源记录和对账 checkpoint。
5. **如果仍然失败，缩小到单个 spec。** 使用 Playwright 的命令传参能力，在当前仓库的 `apps/web` 目录传入 spec 文件名进行单测执行。
6. **把新增断言写进对应 spec。** 如果失败揭示了新的边界条件，应将其写成 `test('...', async () => {...})`，而不是只在本地 console 打印。必要时同时补齐 `api.ts` 的小工具。
7. **确认可在 `qms_e2e` 库下复现。** 如果涉及数据库状态，先用脚本新建环境后再运行用例，避免其他测试遗留的 `outbox_messages`、source-record 或 sync checkpoint 污染结果。
8. **最后再确认 outbox 终态。** 很多看似 UI 不一致的问题，实质是 `qms-outbox-worker` 尚未消费完事件。此时应观察 `qms_api` 日志和 outbox worker 日志，直到脚本末尾的 `status='PENDING' AND target_source_system IS NOT NULL` 检查通过。

```mermaid
flowchart TD
    Fail["Playwright 或验收脚本失败"] --> Category{"失败属于哪一类？"}
    Category -->|"环境变量或端口"| FixEnv["修正环境变量与端口"]
    Category -->|"API 状态码不符合"| LocateLabel["根据 must label 定位调用"]
    Category -->|"浏览器断言失败"| LocateTest["定位 toBeVisible、toHaveText 等断言"]
    Category -->|"outbox 仍有 PENDING"| InspectWorker["检查 outbox worker 与 API 日志"]
    FixEnv --> ReRun["重新执行验收脚本"]
    LocateLabel --> ReRun
    LocateTest --> AddAssert["补充或修复断言"]
    InspectWorker --> ReRun
    AddAssert --> ReRun
    ReRun --> Verified{"qms_e2e 下仍可复现？"}
    Verified -->|否| CleanData["清理环境与重新迁移"]
    Verified -->|是| Commit["提交用例与辅助函数改动"]
```

**小节来源**
- [apps/web/e2e/support/api.ts:84-120](file://apps/web/e2e/support/api.ts#L84-L120)
- [scripts/e2e-acceptance.sh:150-178](file://scripts/e2e-acceptance.sh#L150-L178)

### 稳定执行要求与安全约束

为保证验收能够在不同电脑和不同时间重复执行，以下几条约束需要特别遵守。

| 约束 | 原因 | 实现位置 |
|---:|---|---|
| 禁止删除开发数据库 | 验收脚本会对目标数据库执行强制 DROP，且只接受 `qms_e2e[_a-z0-9_]*` | [scripts/e2e-acceptance.sh:80-83](file://scripts/e2e-acceptance.sh#L80-L83)、[scripts/e2e-acceptance.sh:136-139](file://scripts/e2e-acceptance.sh#L136-L139) |
| object store 必须在 `.tools/` 下 | 避免把二进制附件散落到用户主目录或其他仓库 | [scripts/e2e-acceptance.sh:96-108](file://scripts/e2e-acceptance.sh#L96-L108) |
| 端口 `8080` 保留给开发服务 | `run-dev.bat` 使用 `QMS_HTTP_PORT=8080`，验收脚本排除该端口 | [scripts/e2e-acceptance.sh:85-92](file://scripts/e2e-acceptance.sh#L85-L92)、[run-dev.bat:21](file://run-dev.bat#L21) |
| PostgreSQL 必须指向本机 `qms` 用户 | `DROP DATABASE`、迁移与 worker 共享同一实例 | [scripts/e2e-acceptance.sh:52-73](file://scripts/e2e-acceptance.sh#L52-L73) |
| 禁止把服务令牌传入浏览器 | 人类会话由 `loginApi` 获取，服务令牌由 API helpers 使用 | [apps/web/e2e/support/api.ts:1-20](file://apps/web/e2e/support/api.ts#L1-L20) |
| 不重复使用现有 webServer | 防止上一个失败进程污染端口或会话 | [apps/web/playwright.config.ts:25-32](file://apps/web/playwright.config.ts#L25-L32) |
| 不启用重试 | 重试会掩盖顺序问题、幂等假设和 outbox 时序 | [apps/web/playwright.config.ts:8-9](file://apps/web/playwright.config.ts#L8-L9) |
| 关闭完全并行 | 多个 project 共用数据库时需避免竞争写入 | [apps/web/playwright.config.ts:7-9](file://apps/web/playwright.config.ts#L7-L9) |

Windows 环境的兼容点有三处：

1. PowerShell、Node 与 Cargo 必须通过脚本注入的 `PATH` 找到；
2. `*.exe` 后缀必须被识别，因此 worker bin 路径会回退为加 `.exe` 的形式；
3. self-contained 静态库需要 `.dll.a` 别名以满足链接器的原始导入需求。

`scripts/e2e-acceptance.test.mjs` 中还对 `E2E_BASE_URL`、`E2E_API_BASE_URL` 与 Playwright 配置的 `webServer.env` 做了契约级断言，这证明上述 URL 校验不是可有可无的开发习惯，而是脚本可验证的一部分。

**小节来源**
- [scripts/e2e-acceptance.sh:1-178](file://scripts/e2e-acceptance.sh#L1-L178)
- [apps/web/playwright.config.ts:1-42](file://apps/web/playwright.config.ts#L1-L42)
- [apps/web/e2e/support/api.ts:1-60](file://apps/web/e2e/support/api.ts#L1-L60)
- [run-dev.bat:1-35](file://run-dev.bat#L1-L35)
- [scripts/e2e-acceptance.test.mjs:1-280](file://scripts/e2e-acceptance.test.mjs#L1-L280)

### 从开发环境开始的一整套命令

对于初学者，可以把 `run-dev.bat` 视为“开发快速启动”，把 `scripts/e2e-acceptance.sh` 视为“完整验收”。下面给出从安装完毕到完成一整套 acceptance 的操作思路。

**第一步：准备本地依赖。** 确保 Windows 上已安装 node、Rust stable toolchain 和 Cargo。验收脚本会尝试使用 `node -p "process.execPath"` 附近的节点以及仓库内的 `.tools/cargo/bin`。如果没有 Rust 工具链，需要先完成 rustup 安装，并把 `stable-x86_64-pc-windows-gnu` 加入 PATH。

**第二步：启动开发栈（可选）。** 在仓库根目录执行 `run-dev.bat<docs>
# Playwright 端到端验收

<cite>
**本文档引用的文件**
- [scripts/e2e-acceptance.sh](file://scripts/e2e-acceptance.sh)
- [run-dev.bat](file://run-dev.bat)
- [apps/web/playwright.config.ts](file://apps/web/playwright.config.ts)
- [apps/web/package.json](file://apps/web/package.json)
- [apps/web/e2e/support/api.ts](file://apps/web/e2e/support/api.ts)
- [apps/web/e2e/support/ui.ts](file://apps/web/e2e/support/ui.ts)
- [apps/web/e2e/acceptance-gates.spec.ts](file://apps/web/e2e/acceptance-gates.spec.ts)
- [apps/web/e2e/act-as-delegation.spec.ts](file://apps/web/e2e/act-as-delegation.spec.ts)
- [apps/web/e2e/ai-evidence.spec.ts](file://apps/web/e2e/ai-evidence.spec.ts)
- [apps/web/e2e/attachments.spec.ts](file://apps/web/e2e/attachments.spec.ts)
- [apps/web/e2e/delivery-package.spec.ts](file://apps/web/e2e/delivery-package.spec.ts)
- [apps/web/e2e/idempotency-scope.spec.ts](file://apps/web/e2e/idempotency-scope.spec.ts)
- [crates/qms-api/src/bin/qms-admin.rs](file://crates/qms-api/src/bin/qms-admin.rs)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [一键验收入口流程](#一键验收入口流程)
4. [环境变量清单](#环境变量清单)
5. [Playwright 配置要点](#playwright-配置要点)
6. [辅助支持模块](#辅助支持模块)
7. [验收用例分类](#验收用例分类)
8. [失败后的回归补充步骤](#失败后的回归补充步骤)
9. [稳定执行要求与安全约束](#稳定执行要求与安全约束)
10. [从开发环境到完整验收的逐步命令](#从开发环境到完整验收的逐步命令)

## 简介

Playwright 端到端验收用于在真实数据库、Rust API、Vite Web 服务和 Chromium 浏览器之间，验证 OMNI-QMS 的关键业务流程。它不是单测，而是模拟 Agent、Source 系统以及 QA、Director、Operator 等多角色人工操作，覆盖数据接入、审批门限、委托授权、AI 证据、附件存储、交付包、幂等投递、版本无关 Source 等能力。

验收脚本负责安全准备测试环境并驱动整套 Playwright 用例；Playwright 启动 Web 开发服务，向 API 发起业务请求，同时用 Chrome 和 Pixel 7 移动视口执行页面断言；最后脚本检查 `outbox_messages` 中的控制命令是否全部被处理。

## 项目结构

验收相关代码主要分为四个部分：

| 层次 | 路径 | 职责 |
|---|---|---|
| 验收编排脚本 | `scripts/e2e-acceptance.sh` | 校验参数、建库迁移、构建 outbox worker、启动 API、等待就绪、执行 Playwright、校验出队结果 |
| Windows 开发栈 | `run-dev.bat` | 启动 bundled PostgreSQL、`qms-api` 与 Vite 前端，供日常开发与调试 |
| Playwright 配置 | `apps/web/playwright.config.ts` | 解析本地地址、禁用并行、创建 chromium 与 mobile 两个项目、注入 `E2E_API_BASE_URL` |
| 支持层 | `apps/web/e2e/support/api.ts` 与 `ui.ts` | API 会话、身份令牌、幂等请求封装、页面登录、菜单导航与事件打开 |
| 用例集 | `apps/web/e2e/*.spec.ts` | 按业务域分组的一站式验收场景 |

```mermaid
flowchart TB
    A["运行 scripts/e2e-acceptance.sh"] --> B["校验 PG 环境变量与端口"]
    B --> C["检查 QMS_HTTP_PORT 未被占用"]
    C --> D["删除旧数据库并重建 qms_e2e"]
    D --> E["qms-admin prepare 建库与迁移"]
    E --> F["构建 qms-outbox-worker"]
    F --> G["以隔离环境变量启动 qms-api"]
    G --> H["轮询 http://127.0.0.1/QMS_HTTP_PORT/health"]
    H --> I["传入 E2E_API_BASE_URL 运行 Playwright"]
    I --> J["Web 进程通过 playwright.config.ts 启动 Vite"]
    J --> K["API 会话、UI 登录与业务交互"]
    K --> L["校验 outbox_messages.status='PENDING' 为零"]
```

**图表来源**
- [scripts/e2e-acceptance.sh:1-178](file://scripts/e2e-acceptance.sh#L1-L178)
- [apps/web/playwright.config.ts:1-42](file://apps/web/playwright.config.ts#L1-L42)

**小节来源**
- [scripts/e2e-acceptance.sh:1-178](file://scripts/e2e-acceptance.sh#L1-L178)
- [run-dev.bat:1-35](file://run-dev.bat#L1-L35)
- [apps/web/playwright.config.ts:1-42](file://apps/web/playwright.config.ts#L1-L42)
- [apps/web/package.json:1-38](file://apps/web/package.json#L1-L38)

## 一键验收入口流程

`scripts/e2e-acceptance.sh` 是一个幂等性受保护的一次性入口。它通过 `set -euo pipefail` 在任何错误、未定义变量或管道失败时立即退出，避免留下半启动的服务。

### 第一步：准备工具链和基础路径

脚本先计算仓库根目录，并把 Node.js、`.tools/cargo/bin`、`.tools/rustup/bin` 加入 PATH，再固定 Rust toolchain。随后把 bundled Postgres 客户端放入 `PSQL` 变量，并默认设置：

| 环境变量 | 默认值 | 作用 |
|---|---:|---|
| `PGHOST` | `127.0.0.1` | 只允许本机的 PostgreSQL |
| `PGPORT` | `55432` | bundled PostgreSQL 端口 |
| `PGUSER` | `qms` | 迁移与删库使用的管理用户 |
| `QMS_E2E_DB` | `qms_e2e` | 独占的测试数据库名 |
| `QMS_HTTP_PORT` | `8081` | API 对外监听端口 |
| `QMS_OBJECT_STORE_ROOT` | `.tools/e2e-object-store` | object store 所在目录 |

### 第二步：修复 Windows self-contained 链接问题

Windows-gnu 自带 toolchain 没有 GNU as，raw-dylib 无法生成原始导入库。脚本遍历 `self-contained` 静态库，为缺少 `.dll.a` 别名的每个库复制一份别名，使 `std` 与链接器对 `kernel32.dll` 的引用可以继续工作。

### 第三步：强制 PostgreSQL 环境变量白名单

Bash 本身区分大小写，但 libpq 的环境变量不区分。脚本使用 `compgen -e` 遍历当前环境，把所有大写的 `PGHOST`、`PGPORT`、`PGUSER`、`PGDATABASE`、`PGSERVICE`、`PGSERVICEFILE`、`PGOPTIONS` 之外的变量视为非规范输入并直接拒绝。这样可防止 `pghost=localhost`、`PgUser=...` 之类的小写形式误改连接行为。

### 第四步：限制迁移目标

脚本要求：

1. `PGHOST` 必须是 `127.0.0.1`。
2. `PGHOSTADDR` 必须为空或也指向 `127.0.0.1`。
3. `PGUSER` 必须是 `qms`。
4. `PGSERVICE`、`PGSERVICEFILE`、`PGOPTIONS` 必须未设置。
5. `PGPORT` 必须匹配 `[0-9]{1,5}`，且取值范围是 1 到 65535。
6. `QMS_EE_DB` 必须符合 `qms_e2e` 或 `qms_e2e_[a-z0-9_]+`，最多 63 字节。
7. `QMS_HTTP_PORT` 不得等于 8080，因为 8080 保留给开发服务。

这些约束把“误删远程库”“连到其他开发库”“把验收脚本接到 8080”都提前阻断。

### 第五步：校验 object store 安全位置

脚本调用 realpath 解析 `QMS_OBJECT_STORE_ROOT`，并断言它必须落在仓库 `.tools` 下，目录名只能是 `e2e-object-store` 或 `e2e-object-store-[a-zA-Z0-9_-]+`。任何符号链接跳出仓库、或使用 `/tmp`、用户主目录下的任意路径都会被拒绝。

### 第六步：检测端口占用

脚本启动一个 Node net server，以 `exclusive: true` 在 `127.0.0.1` 上监听目标端口。如果 `listen` 触发 error，会打印端口不可用的原因并将退出码设为 1。这避免了多个验收进程重复抢占 8081。

### 第七步：导出 Actor 身份

脚本把三个 actor_id 和对应 token 放入环境变量：

| 标识 | actor_id | Token |
|---|---|---|
| Agent | `aaaa0000-0000-0000-0000-000000000002` | `test-agent-token-000000000001` |
| Source | `aaaa0000-0000-0000-0000-000000000003` | `test-source-token-000000000001` |
| Source-B | `aaaa0000-0000-0000-0000-000000000006` | `test-source-b-token-00000000001` |

所有三个 actor 共享租户 ID `11111111-1111-1111-1111-111111111111`。

### 第八步：重置数据库并删除 object store

脚本连接到 `postgres` 库，强制删除 `QMS_E2E_DB` 对应的数据库，然后递归删除 object store 目录。这意味着每一轮验收都从零开始，不会继承上一轮的 Outbox、附件或同步 checkpoint。

### 第九步：运行 `qms-admin prepare`

迁移由 Rust 二进制 `qms-admin` 完成。Prepare 组合 migrate 与 seed，其中 schema 迁移具备幂等性，seed 则在数据库不存在时创建 `QMS_E2E_DB`。脚本将 `SUPERUSER_URL` 和 `--create-database $DB` 传入，确保迁移始终落在同一数据库实例上。

### 第十步：构建 outbox worker

验收需要独立进程消费 Outbox 消息，因此脚本通过 cargo 编译 `qms-outbox-worker`，并通过 `CARGO_TARGET_DIR` 定位产物。随后暴露以下变量：

| 环境变量 | 含义 |
|---|---|
| `E2E_WORKER_BIN` | 本地 outbox worker 可执行文件 |
| `E2E_WORKER_DATABASE_URL` | 指向当前 `QMS_E2E_DB` 的应用账号连接串 |
| `E2E_TENANT_A` | 测试租户 UUID |

### 第十一步：启动 qms-api

脚本以后台方式启动 `qms-api`，使用应用账号连接 `QMS_E2E_DB`，HTTP 监听 `127.0.0.1:QMS_HTTP_PORT`，并带上 agent、source、source_b 三组 token 与 actor_id、tenant_id。会话 TTL 设置为 3600 秒，object store root 指向专属目录。

脚本用 shell trap 在退出时对 API PID 执行 kill，避免后台进程残留。

### 第十二步：轮询健康检查

脚本最多循环 90 次、每次间隔 1 秒：

1. 若进程已退出，立刻报告 acceptance API 尚未就绪。
2. 若 `curl -fsS "${API_BASE_URL}/health"` 成功，则跳出循环。
3. 否则等待 1 秒重试。

循环结束后再次尝试一次健康请求，并在最后一次查询后仍检测进程存活。这种双重检查避免“healthy 后 API 马上崩溃”的竞争条件。

### 第十三步：执行 Playwright

脚本进入 `apps/web`，设置 `E2E_API_BASE_URL=http://127.0.0.1:QMS_HTTP_PORT`，再调用 `npm run test:e2e --`。Playwright 随后加载自身配置文件，启动本地 Web 服务并运行 `e2e` 目录下的全部 spec。

### 第十四步：校验 Outbox PENDING 命令

用例运行完成后，脚本查询：

- `outbox_messages.status = 'PENDING'`
- 且 `cloudevent->'data'->>'target_source_system'` 不为空

如果计数不是 `0`，脚本会把剩余条数打印到标准错误并终止。这个断言保证本轮测试没有在异步投递中留下未完成的外部指令。

```mermaid
sequenceDiagram
    participant Dev as "开发者"
    participant Script as "scripts/e2e-acceptance.sh"
    participant PSQL as "PostgreSQL"
    participant Admin as "qms-admin"
    participant API as "qms-api"
    participant PW as "Playwright"
    participant Web as "Vite dev 服务"

    Dev->>Script: bash scripts/e2e-acceptance.sh
    Script->>PSQL: DROP DATABASE IF EXISTS QMS_E2E_DB
    Script->>Admin: prepare --database-url SUPERUSER_URL --create-database DB
    Admin-->>Script: migration 与 seed 完成
    Script->>Script: build qms-outbox-worker
    Script->>API: cargo run qms-api (后台)
    loop 最多 90 秒
      Script->>API: GET /health
      API-->>Script: HTTP 200
    end
    Script->>PW: 设置 E2E_API_BASE_URL 并运行 playwright test
    PW->>Web: 启动 Vite 并读取 playwright.config.ts
    Web-->>PW: baseURL 可用
    PW->>API: 会话登录、源记录、事件、附件等业务调用
    API-->>PW: 状态、审计与响应体
    PW-->>Script: 测试报告
    Script->>PSQL: SELECT count(outbox_messages WHERE status='PENDING')
    PSQL-->>Script: 必须返回 0
```

**图表来源**
- [scripts/e2e-acceptance.sh:58-178](file://scripts/e2e-acceptance.sh#L58-L178)
- [crates/qms-api/src/bin/qms-admin.rs:1-16](file://crates/qms-api/src/bin/qms-admin.rs#L1-L16)
- [crates/qms-api/src/bin/qms-admin.rs:62-110](file://crates/qms-api/src/bin/qms-admin.rs#L62-L110)

**小节来源**
- [scripts/e2e-acceptance.sh:1-178](file://scripts/e2e-acceptance.sh#L1-L178)
- [crates/qms-api/src/bin/qms-admin.rs:1-16](file://crates/qms-api/src/bin/qms-admin.rs#L1-L16)
- [crates/qms-api/src/bin/qms-admin.rs:62-110](file://crates/qms-api/src/bin/qms-admin.rs#L62-L110)

## 环境变量清单

### 基础连接与对象存储

| 变量 | 必填 | 示例 | 说明 |
|---|---|---|---|
| `PGHOST` | 推荐 | `127.0.0.1` | 只接受 `127.0.0.1`；不接受远程主机 |
| `PGPORT` | 推荐 | `55432` | 必须为 1–65535，并被正则与范围双重检查 |
| `PGUSER` | 推荐 | `qms` | 仅允许该用户名进行 prepare 与清理 |
| `QMS_E2E_DB` | 可选 | `qms_e2e` | 必须以 `qms_e2e` 开头，可附加 `[a-z0-9_]+`，不超过 63 字节 |
| `QMS_HTTP_PORT` | 可选 | `8081` | API 端口，不允许 `8080` |
| `QMS_OBJECT_STORE_ROOT` | 可选 | `.tools/e2e-object-store` | 必须解析到仓库 `.tools` 内，名称符合 `e2e-object-store` 命名模式 |
| `QMS_SESSION_TTL_SECONDS` | API 启动参数 | `3600` | 本次验收的 Web 会话有效期 |
| `QMS_APP_ENV` | API 启动参数 | `development` | API 应用环境 |
| `QMS_HTTP_HOST` | API 启动参数 | `127.0.0.1` | 只绑定本机，不接受外网访问 |
| `QMS_DATABASE_URL` | API 启动参数 | 包含 `QMS_E2E_DB` | 应用账号写入验收库 |

### 认证与 Actor

| 变量 | 示例 | 用途 |
|---|---|---|
| `QMS_AGENT_TOKEN` | `test-agent-token-000000000001` | Agent 作为服务端主体调用 API |
| `QMS_AGENT_ACTOR_ID` | `aaaa0000-0000-0000-0000-000000000002` | Agent 的用户级 Actor |
| `QMS_AGENT_TENANT_ID` | `11111111-1111-1111-1111-111111111111` | Agent 所属租户 |
| `QMS_SOURCE_TOKEN` | `test-source-token-000000000001` | 源系统提交质量记录 |
| `QMS_SOURCE_ACTOR_ID` | `aaaa0000-0000-0000-0000-000000000003` | 源系统 Actor |
| `QMS_SOURCE_TENANT_ID` | `11111111-1111-1111-1111-111111111111` | 源系统租户 |
| `QMS_SOURCE_B_TOKEN` | `test-source-b-token-00000000001` | 第二个源系统的标识 |
| `QMS_SOURCE_B_ACTOR_ID` | `aaaa0000-0000-0000-0000-000000000006` | 第二源系统 Actor |
| `QMS_SOURCE_B_TENANT_ID` | `11111111-1111-1111-1111-111111111111` | 第二源系统租户 |
| `E2E_API_BASE_URL` | `http://127.0.0.1:8081` | Playwright 侧调用的 API 根地址 |
| `E2E_BASE_URL` | `http://127.0.0.1:5174` | Playwright 侧 Web 根地址 |
| `E2E_QA_EMAIL`、`E2E_QA_PASSWORD` | `qa@example.test` | 登录身份 |
| `E2E_DIRECTOR_EMAIL`、`E2E_DIRECTOR_PASSWORD` | `director@example.test` | Director 审核身份 |
| `E2E_OPERATOR_EMAIL`、`E2E_OPERATOR_PASSWORD` | `operator@example.test` | Operator 操作身份 |

`api.ts` 中的每个账号都可通过同名环境变量覆盖，包括邮箱和密码。这使同一套用例可以在不同机器或不同账号策略下执行，而不必修改源码。

### Windows 自包含库兼容

Windows 自带的 `x86_64-pc-windows-gnu` toolchain 缺少 GNU as，`dlltool` 不能为 raw-dylib 生成原始导入库。因此：

1. `export PATH` 中加入 `$ROOT/.tools/cargo/bin`。
2. `RUSTUP_HOME` 指向 `$ROOT/.tools/rustup`。
3. `CARGO_HOME` 指向 `$ROOT/.tools/cargo`。
4. `RUSTUP_TOOLCHAIN` 固定为 `stable-x86_64-pc-windows-gnu`。
5. 脚本为缺失的 `*.dll.a` 生成别名拷贝。
6. 构建成功后，`cargo target/debug/qms-outbox-worker.exe` 可被后续外部进程查找。

这些设置让 Rust 依赖、链接期 kernel32 导入和 Postgres 客户端都可在不安装额外全局编译器的前提下工作。

**小节来源**
- [scripts/e2e-acceptance.sh:1-57](file://scripts/e2e-acceptance.sh#L1-L57)
- [scripts/e2e-acceptance.sh:58-121](file://scripts/e2e-acceptance.sh#L58-L121)
- [scripts/e2e-acceptance.sh:122-178](file://scripts/e2e-acceptance.sh#L122-L178)
- [apps/web/e2e/support/api.ts:1-50](file://apps/web/e2e/support/api.ts#L1-L50)

## Playwright 配置要点

`apps/web/playwright.config.ts` 定义了验收运行的浏览器、端口和行为。

| 配置项 | 值 | 作用 |
|---|---|---|
| `testDir` | `./e2e` | 指定用例目录 |
| `fullyParallel` | `false` | 关闭全用例并行，降低跨用例竞争 |
| `workers` | `1` | 每进程只运行一个 worker，便于观察顺序 |
| `retries` | `0` | 不自动重试失败用例，避免静默掩盖真实问题 |
| `reporter` | list + html | 终端列表式输出，并生成 HTML 报告但不自动打开 |
| `trace` | `retain-on-failure` | 失败时保留 trace |
| `screenshot` | `only-on-failure` | 失败截图 |
| `video` | `retain-on-failure` | 失败时保留视频 |
| `webServer.command` | `npm run dev` | Playwright 启动前拉起 Vite |
| `webServer.url` | 由 `localHttpTarget` 解析 | 等待 Web 就绪 |
| `projects` | chromium 与 mobile | Desktop Chrome 与 Pixel 7 |

### Headless Chromium 与移动视口

配置中的 desktop 项目继承 `devices['Desktop Chrome']`，mobile 项目继承 `devices['Pixel 7']`。同一份 spec 会在桌面布局与移动端抽屉布局各跑一次。对含导航栏的界面尤为关键：`support/ui.ts` 会同时识别“菜单”按钮与“Menu”按钮，并用 `aria-expanded` 判断移动 drawer 的状态。

### 端口校验

`localHttpTarget` 要求 URL 格式为 `http://(127.0.0.1\|localhost|\[::1\]):端口号`，端口必须在 1 到 65535 之间，并且不允许复用开发端口 5173 和 8080。这是为了杜绝用例意外连接到生产、CI 代理或其他人的开发服务。

### 为什么同一数据库可以连续跑两遍

同一个数据库中同时运行 desktop 与 mobile 两个 Playwright project，而它们共用 `QMS_E2E_DB`。脚本保证这种行为安全的原因包括：

1. 用例使用 `uniqueRef()` 生成批次、同步 run、源记录标识，避免不同项目撞键。
2. 幂等用例显式传递 `Idempotency-Key`，第二次调用返回 `x-idempotent-replay=true`，而非插入新记录。
3. 准入门限用例对已经关闭的门做“已关闭”断言，而不是重复关闭。
4. 交付包、sync reconciliation 这类带时间窗的用例按当前日期向后推下一窗口。
5. 验收脚本在本轮开始时会 `DROP DATABASE`，因此“连续两遍”实际指的是同一轮 desktop/mobile 之间的并行隔离，而不是多轮共享脏数据。

需要注意的是，`idempotency-scope`、`delivery-package` 等文件注释明确提示两个 project 共享数据库，因此它们的断言必须基于唯一 ID，而不是假设表中只有一行。

**小节来源**
- [apps/web/playwright.config.ts:1-42](file://apps/web/playwright.config.ts#L1-L42)
- [apps/web/package.json:1-38](file://apps/web/package.json#L1-L38)
- [apps/web/e2e/support/ui.ts:1-38](file://apps/web/e2e/support/ui.ts#L1-L38)
- [apps/web/e2e/delivery-package.spec.ts:1-75](file://apps/web/e2e/delivery-package.spec.ts#L1-L75)
- [apps/web/e2e/idempotency-scope.spec.ts:1-60](file://apps/web/e2e/idempotency-scope.spec.ts#L1-L60)
- [apps/web/e2e/acceptance-gates.spec.ts:1-40](file://apps/web/e2e/acceptance-gates.spec.ts#L1-L40)

## 辅助支持模块

### API 支持模块

`apps/web/e2e/support/api.ts` 承担三类责任：身份凭证、会话登录、资源构造。

#### 地址与令牌校验

`validateApiBaseUrl` 与 `apiBaseUrl` 在模块加载时就检查 `E2E_API_BASE_URL`。若值为空、端口非法或指向 8080，会以 throw 的方式快速失败。`AGENT_TOKEN`、`SOURCE_TOKEN`、`SOURCE_B_TOKEN` 同样来自 `QMS_*_TOKEN` 环境变量，未设置时使用空字符串。

#### 会话登录

`loginApi(credentials)` 调用 `/api/v1/auth/login`，取得 `token`、`actor.id`、`actor.tenant_id`、`actor.kind` 和 `display_name`，封装成 Session 对象。它被登录类、委托类、幂等类等多处复用，不再在每个用例里拼接 login 请求。

#### 带 idempotency-key 的请求

核心函数是 `call(method, path, options)`：

| 选项 | 默认行为 |
|---|---|
| `token` | 添加 `Authorization: Bearer` |
| `ifMatch` | 添加 `If-Match` |
| `idempotencyKey` | 非 GET 请求时，未提供则自动生成 UUID；传入 `null` 则不发送此头 |
| `headers` | 透传自定义头，如 `X-Act-As-Delegation` |
| `body` | 自动设置 `Content-Type: application/json` |

返回对象包括 `status`、`body` 和 `replayed`。`replayed` 由响应头 `x-idempotent-replay` 推导，这让幂等用例不必自己比较响应体即可获得服务器幂等语义。

#### 其他辅助

| 函数 | 用途 |
|---|---|
| `must(result, expected, label)` | 状态不符时抛出带标签的错误 |
| `errorCode(body)` | 提取错误信封中的 `code` |
| `uniqueRef(prefix)` | 生成唯一业务参考号 |
| `isoOffsetDays(days)` | 生成未来偏移日期 |
| `createSourceRecord(input, token)` | 构造 source-records 并提交 |
| `inspectionPayload(status, value)` | 构造检验结果负载 |

**小节来源**
- [apps/web/e2e/support/api.ts:1-120](file://apps/web/e2e/support/api.ts#L1-L120)
- [apps/web/e2e/support/api.ts:121-200](file://apps/web/e2e/support/api.ts#L121-L200)

### UI 支持模块

`apps/web/e2e/support/ui.ts` 面向人类操作：

| 函数 | 行为 |
|---|---|
| `loginAs(page, credentials)` | 进入首页、填写邮箱与密码、点击“登录质量工作台”，并确认出现“退出登录”按钮 |
| `openBusinessPage(page, name)` | 在移动端展开菜单，找到业务导航中的精确 link，点击后断言路由 hash 一致，最后收起 drawer |
| `openEvent(page, title)` | 若非事件页则先切回质量事件，再通过标题按钮打开事件，并等待 h2 可见 |
| `reloadAndOpen(page, title)` | 刷新后再打开同一事件 |

这套方法刻意使用可翻译文本与语义化 role，以便国际化页面仍可稳定定位元素。

```mermaid
classDiagram
    class ApiSupport {
        +apiBaseUrl string
        +AGENT_TOKEN string
        +SOURCE_TOKEN string
        +SOURCE_B_TOKEN string
        +QA Credentials
        +DIRECTOR Credentials
        +TENANT_B_QA Credentials
        +OPERATOR Credentials
        +call(method, path, options) Promise
        +must(result, expected, label) any
        +loginApi(credentials) Promise
        +createSourceRecord(input, token) Promise
        +errorCode(body) string
        +uniqueRef(prefix) string
    }

    class UiSupport {
        +loginAs(page, credentials) void
        +openBusinessPage(page, name) void
        +openEvent(page, title) void
        +reloadAndOpen(page, title) void
    }

    class SpecFile {
        +test() void
    }

    SpecFile --> ApiSupport : "API 身份与资源"
    SpecFile --> UiSupport : "浏览器交互"
    UiSupport --> ApiSupport : "使用 Credentials"
```

**图表来源**
- [apps/web/e2e/support/api.ts:1-200](file://apps/web/e2e/support/api.ts#L1-L200)
- [apps/web/e2e/support/ui.ts:1-38](file://apps/web/e2e/support/ui.ts#L1-L38)

## 验收用例分类

验收用例按业务边界拆分到 `apps/web/e2e/*.spec.ts`。每个 spec 描述最终方案中的一个验收面。

### 门禁 acceptance-gates

`acceptance-gates.spec.ts` 覆盖五条真实数据门禁：

1. `DATA_INGESTION`
2. `QUALITY_EXECUTION`
3. `BUSINESS_CLOSURE`
4. `SECURITY_CONTINUITY`
5. `GO_LIVE_SIGNOFF`

它还覆盖批准项，例如预期用途、适用法规、验证范围、运行 SOP、故障升级、保留策略和验收报告。断言既检查最新轮次的 verdict，也检查历史轮次、阻塞项、缺陷和签署人。该文件注释明确指出：没有浏览器入口的验收门由 QA 和 Director 各自登录后的 API 会话驱动，多次运行同一数据库不会重复关闭已有门禁。

### 委托 act-as-delegation

`act-as-delegation.spec.ts` 验证委托是服务端授权。Agent 引用已存在的授权编号，其身份仍来自自己的服务令牌；授予和撤销由 QA 会话完成；Agent 动作走 API，人工复核走界面。它对 delegation 草案、受理、修订、审计条目和有效文档均做断言。

### AI 证据 ai-evidence

`ai-evidence.spec.ts` 要求生成式内容必须留存输入、实际输出、模型或 Prompt 版本及 RAG 切片，并支持审计回放。用例特别强调“缺少生成证据的起草不可接受”。回放只读取留存的证据，并不声明重新推理一定逐字相同。

### 附件 attachments

`attachments.spec.ts` 先创建一个 `SOURCE_RECORD`，再上传 PNG 类型附件，然后断言 `size_bytes`、`content_hash` 长度为 64 字符、`captured_by_actor_id` 正确。最后读取附件内容，断言 `verified=true`、摘要相等，并反序列化 base64 与原字节一致。

### CAPA 召回 capa-recall

`capa-recall.spec.ts` 覆盖纠正预防措施、法定召回及其他召回流程。它与事件流、严重度、审计链条和出口机制关联，属于需要事件、责任和证据协同的场景。

### 合同制造 contract-manufacturing

`contract-manufacturing.spec.ts` 针对外包生产活动，验证供应商、受托方、质量约定与变更。它通常需要结合交付包、同步与责任角色来形成闭环。

### 交付包 delivery-package

`delivery-package.spec.ts` 校验 `/api/v1/delivery/package` 的输出，包括：

| 交付物 | 关注点 |
|---|---|
| 源映射 | 未映射的源系统应成为阻断项 |
| 测试证据 | 无证据的验收门应阻止交付包通过 |
| 对账报告 | 同步 gap、checkpoint 与实际边界 |
| 运行 SOP | 必须有已批准的运行说明 |
| 告警责任人 | 不能存在无人可告警的断流 |
| 数据出口 | object types、human-only、audited |

它同时验证阻塞项带有 `deliverable`、`message`、`source_system`、`status` 等字段。

### 基因链 genealogy

`genealogy.spec.ts` 校验质量对象的父辈、子辈和同族关系。它关注源记录、事件、批号与实体之间的图谱一致性。

### 幂等 idempotency-scope

`idempotency-scope.spec.ts` 对同一源事件两次提交相同的 Idempotency-Key。第一次返回 `replayed=false`；第二次返回 `replayed=true`，且 `id` 与 `version` 不变；列表端点也不应出现第二条记录。这个用例直接依赖 `call()` 生成的 `Idempotency-Key` 和服务器返回的 `x-idempotent-replay`。

### 手动回退 manual-fallback

`manual-fallback.spec.ts` 覆盖因外部系统失效而回到人工处理的分支。它与事件流转、责任人变更和审计链相关联，通常同时使用 API 推进和 UI 完成最终确认。

### 保留 retention

`retention.spec.ts` 校验生命周期到期后可见性、保留策略和归档相关逻辑，同时验证历史数据和审计元数据不会被破坏性更新。

### 同步 reconcile sync-reconciliation

`sync-reconciliation.spec.ts` 校验同步窗口、checkpoint 和对齐结果。它利用 `test.info().project.name === 'mobile' ? 'WMS' : 'MES'` 在两个项目间选择不同源系统，使 desktop 与 mobile 分别写入各自的 day window，从而在同一数据库内互不冲突。

### 版本无关 Source versionless-source

`versionless-source.spec.ts` 测试不带 version 的 Source 与变更标识之间的关系。注释指出该用例独占某个源系统的契约和记录，两个 project 共用数据库，因此每个用例只能在一个 system 上下文内操作。

除上述主要分类外，仓库还包含事件审计、资格管控、并发、拦截、责任归属、退订、导出、站点范围、数据契约和 outage 恢复等 spec，共同构成完整的端到端覆盖面。

```mermaid
graph TB
    subgraph "人机协作验收"
        G["acceptance-gates<br/>五道门禁"]
        D["act-as-delegation<br/>Agent 与服务令牌的边界"]
        M["manual-fallback<br/>手动回退"]
        R["retention<br/>保留生命周期"]
    end

    subgraph "数据与集成验收"
        I["idempotency-scope<br/>幂等键"]
        V["versionless-source<br/>版本无关 Source"]
        S["sync-reconciliation<br/>同步对齐"]
        L["genealogy<br/>基因链"]
    end

    subgraph "质量与合规验收"
        A["ai-evidence<br/>AI 生成证据"]
        T["attachments<br/>附件完整性"]
        C["capa-recall<br/>CAPA 与召回"]
        CM["contract-manufacturing<br/>合同制造"]
        DP["delivery-package<br/>交付包"]
    end

    A --- T
    G --- DP
    I --- V
    S --- V
    D --- M
    CM --- DP
```

[本图为概念归类，无需源码映射]

**小节来源**
- [apps/web/e2e/acceptance-gates.spec.ts:1-80](file://apps/web/e2e/acceptance-gates.spec.ts#L1-L80)
- [apps/web/e2e/act-as-delegation.spec.ts:1-70](file://apps/web/e2e/act-as-delegation.spec.ts#L1-L70)
- [apps/web/e2e/ai-evidence.spec.ts:1-60](file://apps/web/e2e/ai-evidence.spec.ts#L1-L60)
- [apps/web/e2e/attachments.spec.ts:1-70](file://apps/web/e2e/attachments.spec.ts#L1-L70)
- [apps/web/e2e/delivery-package.spec.ts:1-75](file://apps/web/e2e/delivery-package.spec.ts#L1-L75)
- [apps/web/e2e/idempotency-scope.spec.ts:1-60](file://apps/web/e2e/idempotency-scope.spec.ts#L1-L60)

## 失败后的回归补充步骤

当验收失败时，优先按照以下步骤复现和补录，而不是盲目重新跑完整套件。

### 第一步：用 Playwright 报告定位具体用例

HTML reporter 和 terminal list 输出会显示失败的 `it` 名称。若同时失败的是 desktop 与 mobile 两个 project，优先看 browser-specific 差异；若只有其中一个失败，优先排查 `devices['Pixel 7']` 的布局、drawer 状态或导航。

### 第二步：确认问题是否在 `it` 或浏览器交互层

若 Playwright 报告中能定位到具体的 step，先看它是：

- 页面等待超时，例如菜单未展开、事件标题未渲染；
- API 状态不正确，例如 `must()` 收到非期望 HTTP 状态；
- 资源唯一性冲突，例如 `uniqueRef()` 重复或未携带 sync_run_id；
- Outbox 投递残留，导致最后阶段 `PENDING` 计数不为零。

对于页面问题，优先改用 `support/ui.ts` 中的 `openEvent` 或 `openBusinessPage`，而不是硬编码 `page.click`。

### 第三步：在 `qms_e2e` 下手工复现

由于脚本会 `DROP DATABASE IF EXISTS QMS_E2E_DB WITH (FORCE)`，每次运行都会得到干净状态。复现时建议：

1. 只运行报错 spec，例如追加 Playwright filter 参数。
2. 保持 `PGHOST`、`PGPORT`、`PGUSER` 不变，确保仍指向 bundled PostgreSQL。
3. 不改动 `QMS_E2E_DB`，让它继续落到 `qms_e2e`。
4. 不要手动删除 `.tools/e2e-object-store` 以外的路径，以免破坏对象存储安全约束。
5. 使用 `E2E_QA_EMAIL`、`E2E_QA_PASSWORD` 等变量，而不是直接改 `QA` 默认值。

### 第四步：补充断言而非只修复表象

如果 failure 是由缺失的业务断言引起，应把断言添加到对应 `it` 中。常见需要补强的内容包括：

- API 返回的 `id`、`version`、`captured_by_actor_id`、`content_hash`。
- 幂等调用的 `x-idempotent-replay` 或 `replayed`。
- 审计表中新增条目。
- 对象 store 中新出现的摘要与尺寸。
- Outbox 中的 PENDING 数量。
- 门禁是否真的 closed 而非仅仅没有报错。

### 第五步：确认可在同一数据库连续跑一遍

补完断言后，应至少连续运行该 spec 两次。如果出现“第二次报已存在”“版本冲突”或“PENDING 残留”，说明用例还没有完全幂等或状态边界不清晰。此时应在 `uniqueRef()`、`Idempotency-Key`、`sync_run_id` 或事件标题层面补齐隔离策略。

**小节来源**
- [scripts/e2e-acceptance.sh:157-178](file://scripts/e2e-acceptance.sh#L157-L178)
- [apps/web/e2e/support/api.ts:1-120](file://apps/web/e2e/support/api.ts#L1-L120)
- [apps/web/e2e/support/ui.ts:1-38](file://apps/web/e2e/support/ui.ts#L1-L38)
- [apps/web/e2e/idempotency-scope.spec.ts:1-60](file://apps/web/e2e/idempotency-scope.spec.ts#L1-L60)
- [apps/web/e2e/delivery-package.spec.ts:1-75](file://apps/web/e2e/delivery-package.spec.ts#L1-L75)

## 稳定执行要求与安全约束

### 禁止删除开发数据库

`run-dev.bat` 默认使用 `qms` 数据库和 `8080` 端口，并附带 `test-qms` 风格的管理员账户。验收脚本中的 `PGUSER`、`PGHOST`、`PGPORT` 都是严格白名单，正常情况下不会命中开发库。但如果手动把 `PGUSER` 改成 `qms_app` 或把 `PGHOST` 改成 `localhost`，就可能影响正在运行的开发环境。

### object store 必须在 .tools 下

`QMS_OBJECT_STORE_ROOT` 会经过 realpath 校验，并必须满足：

- 父目录等于仓库绝对路径下的 `.tools`。
- 目录名符合 `e2e-object-store` 或 `e2e-object-store-[a-zA-Z0-9_-]+`。

脚本还会在验收开始时 `rm -rf` 该目录。若把它改到磁盘根目录、用户主目录或临时目录，不仅可能误删其它工作区数据，也会绕过仓库的清理保障。

### 端口 8080 保留给开发服务

开发栈的 API 默认 `QMS_HTTP_PORT=8080`，Playwright 的 `localHttpTarget` 会把 8080 视为开发端口并拒绝。验收脚本进一步要求 `QMS_HTTP_PORT` 不能是 8080。如果需要复用现有开发端口，应当停止正在运行的 `qms-api`，而不是直接把验收指向 8080。

### 网络与权限约束

| 约束 | 规则 |
|---|---|
| 后端主机 | `qms-api` 绑定 `127.0.0.1` |
| Playwright 基址 | 必须是以 `127.0.0.1`、`localhost` 或 `::1` 开头的本地 http URL |
| 端口范围 | 1 到 65535，且排除 8080 |
| PostgreSQL | 必须通过 bundled `.tools/postgres/pgsql` 访问 |
| Rust 工具链 | 使用仓库内的 `RUSTUP_HOME` 与 `CARGO_HOME` |
| object store | 必须在仓库 `.tools/e2e-object-store*` 下 |
| 失败策略 | `set -euo pipefail`、`workers: 1`、`retries: 0`，不做静默重试 |

### 性能与稳定性建议

1. 不要开启 `fullyParallel`。多个项目间的唯一性隔离已由 `uniqueRef` 和 `sync_run_id` 处理，但并行会放大时间窗口竞争。
2. 不要在 CI 外频繁切换 `QMS_E2E_DB`，除非你清楚每个名字会创建新的隔离数据库。
3. 若 API 启动慢，不要把健康检查上限压得过低；脚本默认提供 90 秒等待，通常足够。
4. 失败时优先查看 HTML report、trace 和 video，再决定是否需要清空数据库重新运行。
5. 如果 outbox worker 需要在外部单独调试，使用 `E2E_WORKER_BIN` 和 `E2E_WORKER_DATABASE_URL`，不要把验收库指针指到非测试实例。

**小节来源**
- [run-dev.bat:1-35](file://run-dev.bat#L1-L35)
- [scripts/e2e-acceptance.sh:44-95](file://scripts/e2e-acceptance.sh#L44-L95)
- [scripts/e2e-acceptance.sh:157-178](file://scripts/e2e-acceptance.sh#L157-L178)
- [apps/web/playwright.config.ts:1-42](file://apps/web/playwright.config.ts#L1-L42)
- [apps/web/e2e/support/api.ts:1-25](file://apps/web/e2e/support/api.ts#L1-L25)

## 从开发环境到完整验收的逐步命令

下面给出面向初学者的操作步骤。每一步都建立在 `run-dev.bat` 所创建的本地 PostgreSQL 之上。

### 前置准备

1. 确认仓库根目录下存在 `.tools/postgres/pgsql`、`.tools/cargo`、`.tools/rustup` 与 `.tools/pgdata`。
2. 确认 Node.js 已加入系统 PATH。
3. 首次运行时先在 `apps/web` 中安装依赖：

   ```text
   cd apps\web
   npm ci
   ```

4. 初次运行前先构建 Rust API：

   ```text
   cargo build --quiet -p qms-api --bin qms-api
   cargo build --quiet -p qms-api --bin qms-outbox-worker
   ```

### 第一步：启动开发栈

在命令行运行：

```text
run-dev.bat
```

它会：

- 检查 `.tools/pgdata` 中的 PostgreSQL 状态；
- 以 `55432` 和本地监听启动数据库；
- 使用 `target/debug/qms-api.exe` 启动 API；
- 启动 Vite web 服务；
- 输出 `http://127.0.0.1:8080/health` 和 `http://127.0.0.1:5173/`。

这一步主要用于开发和调试。请勿把它与 `scripts/e2e-acceptance.sh` 同时指向同一端口。

### 第二步：验证开发 API 可访问

打开浏览器或命令行访问：

```text
curl http://127.0.0.1:8080/health
```

如果返回正常，说明 bundled Postgres、API 二进制和 Vite 开发服务基本可用。

### 第三步：选择验收端口和测试库

默认情况下，验收脚本使用：

| 名称 | 默认值 |
|---|---|
| `QMS_E2E_DB` | `qms_e2e` |
| `PGHOST` | `127.0.0.1` |
| `PGPORT` | `55432` |
| `PGUSER` | `qms` |
| `QMS_HTTP_PORT` | `8081` |

如需自定义测试库，请仅设置形如 `qms_e2e_xxx` 的名称。

### 第四步：执行整体验收

```text
scripts\e2e-acceptance.sh
```

Windows PowerShell 可直接执行；CMD 环境下建议以 PowerShell 运行，或通过 Git Bash 执行。脚本会依次执行以下内容：

1. 校验 `PGHOST`、`PGPORT`、`PGUSER` 和端口格式。
2. 禁止使用 `8080`。
3. 校验 `QMS_OBJECT_STORE_ROOT` 必须落在 `.tools/e2e-object-store*`。
4. 检测 `QMS_HTTP_PORT` 是否已被占用。
5. 删除旧的 `qms_e2e` 数据库和 object store。
6. 用 `qms-admin prepare` 建库和迁移。
7. 构建 `qms-outbox-worker`。
8. 启动 `qms-api`。
9. 轮询 `/health` 直到成功。
10. 传入 `E2E_API_BASE_URL` 运行 Playwright。
11. 校验 `outbox_messages.status='PENDING'` 计数为零。

### 第五步：查看失败详情

如果用例失败，Playwright 已生成 HTML reporter。打开 `apps/web/report.html` 或终端输出的 URL，按项目查看 chromium 与 mobile 的差异。若需要视频或 trace，确认 `retain-on-failure` 未被关闭。

### 第六步：修复后回归

1. 修正 `support/api.ts`、`support/ui.ts` 或对应 `*.spec.ts`。
2. 只运行受影响的项目或文件名，减少全量回归成本。
3. 在 `qms_e2e` 数据库下确认同一场景仍能复现。
4. 再次执行完整脚本，确保 `outbox_messages.status='PENDING'` 仍然为 `0`。

### 常见入口对照

| 场景 | 入口 |
|---|---|
| 本地开发 | `run-dev.bat` |
| 单元和组件测试 | `npm run test` |
| 端到端验收 | `scripts\e2e-acceptance.sh` |
| 单文件验收 | Playwright 命令后追加 spec 文件名或 `it` 名称 |

**小节来源**
- [run-dev.bat:1-35](file://run-dev.bat#L1-L35)
- [scripts/e2e-acceptance.sh:1-178](file://scripts/e2e-acceptance.sh#L1-L178)
- [apps/web/package.json:1-38](file://apps/web/package.json#L1-L38)