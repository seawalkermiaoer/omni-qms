# API 集成测试

<cite>
**本文档引用的文件**
- [tests/common/mod.rs](file://crates/qms-api/tests/common/mod.rs)
- [tests/idempotency_and_dry_run.rs](file://crates/qms-api/tests/idempotency_and_dry_run.rs)
- [tests/outbox_delivery.rs](file://crates/qms-api/tests/outbox_delivery.rs)
- [tests/outbox_worker.rs](file://crates/qms-api/tests/outbox_worker.rs)
- [tests/golden_loop.rs](file://crates/qms-api/tests/golden_loop.rs)
- [tests/concurrency.rs](file://crates/qms-api/tests/concurrency.rs)
- [src/bin/qms-outbox-worker.rs](file://crates/qms-api/src/bin/qms-outbox-worker.rs)
- [src/outbox_worker.rs](file://crates/qms-api/src/outbox_worker.rs)
- [src/seed.rs](file://crates/qms-api/src/seed.rs)
- [Cargo.toml](file://crates/qms-api/Cargo.toml)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细<docs>
# API 集成测试

<cite>
**本文档引用的文件**
- [tests/common/mod.rs](file://crates/qms-api/tests/common/mod.rs)
- [tests/idempotency_and_dry_run.rs](file://crates/qms-api/tests/idempotency_and_dry_run.rs)
- [tests/outbox_delivery.rs](file://crates/qms-api/tests/outbox_delivery.rs)
- [tests/outbox_worker.rs](file://crates/qms-api/tests/outbox_worker.rs)
- [tests/golden_loop.rs](file://crates/qms-api/tests/golden_loop.rs)
- [tests/concurrency.rs](file://crates/qms-api/tests/concurrency.rs)
- [src/bin/qms-outbox-worker.rs](file://crates/qms-api/src/bin/qms-outbox-worker.rs)
- [src/outbox_worker.rs](file://crates/qms-api/src/outbox_worker.rs)
- [src/seed.rs](file://crates/qms-api/src/seed.rs)
- [Cargo.toml](file://crates/qms-api/Cargo.toml)
</cite>

## 目录
1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考虑](#性能考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 引言

`qms-api` 的集成测试使用 **真实的 PostgreSQL 数据库**（而非内存模拟器）驱动完整的 Axum 路由、认证、行级安全（RLS）、幂等键与审计写入链路。所有用例共享同一个 `tests/common/mod.rs` 测试骨架，它负责注入环境变量、创建隔离的租户数据库、执行 `sqlx::migrate!`、写入受控文档与角色、并暴露通用的请求构建器与断言辅助函数。

本规范的目标是：帮助新贡献者快速理解如何编写、运行与排查一条端到端（E2E）API 集成测试，包括固定数据（fixture）构造、请求发送、Outbox worker 模拟、幂等键指纹与 dry-run 双分支断言、以及并发场景下每用例独立 database name 的注意事项。

[本节不直接分析具体源码文件]

## 项目结构

`qms-api` 的集成测试集中在 `crates/qms-api/tests/` 下，按业务主题划分文件：`idempotency_and_dry_run.rs`、`outbox_delivery.rs`、`outbox_worker.rs`、`golden_loop.rs`、`concurrency.rs` 等。每个文件都以 `mod common;` 引入共享骨架，然后定义自己的 fixture 与断言。

```mermaid
graph TB
    subgraph "qms-api 集成测试"
        common["tests/common/mod.rs<br/>shared harness"]
        idem["tests/idempotency_and_dry_run.rs<br/>幂等 + dry-run"]
        delivery["tests/outbox_delivery.rs<br/>投递上限 / 死信"]
        worker["tests/outbox_worker.rs<br/>持久化 Outbox worker"]
        golden["tests/golden_loop.rs<br/>黄金闭环 A-F"]
        conc["tests/concurrency.rs<br/>冻结/发货竞态"]
    end

    subgraph "被测服务"
        router["Axum Router<br/>build_router(state)"]
        kernel["qms-kernel<br/>outbox/command/is idempotency"]
        db["PostgreSQL<br/>应用 role + RLS"]
    end

    common --> idem
    common --> delivery
    common --> worker
    common --> golden
    common --> conc

    idem --> router
    delivery --> router
    golden --> router

    router --> kernel
    router --> db
    common --> db
```

**图表来源**
- [tests/common/mod.rs:1-464](file://crates/qms-api/tests/common/mod.rs#L1-L464)
- [tests/idempotency_and_dry_run.rs:1-385](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L1-L385)
- [tests/outbox_worker.rs:1-621](file://crates/qms-api/tests/outbox_worker.rs#L1-L621)

**章节来源**
- [tests/common/mod.rs:1-20](file://crates/qms-api/tests/common/mod.rs#L1-L20)
- [Cargo.toml:1-44](file://crates/qms-api/Cargo.toml#L1-L44)

## 核心组件

### 共享骨架 `common`

`tests/common/mod.rs` 是全部集成测试的公共基础，对外暴露以下常量与能力：

| 类别 | 名称 | 作用 |
| --- | --- | --- |
| 租户常量 | `TENANT_A` / `TENANT_B` | 固定的租户 UUID（`0x1111...` / `0x2222...`），用于跨用例断言 RLS 隔离 |
| Actor 常量 | `QA_ACTOR_ID`、`AGENT_ACTOR_ID`、`SOURCE_ACTOR_ID`、`SOURCE_B_ACTOR_ID`、`DIRECTOR_ACTOR_ID`、`OPERATOR_ACTOR_ID`、`TENANT_B_ACTOR_ID` | 种子数据中预置的角色 ID |
| 凭据常量 | `QA_EMAIL` / `QA_PASSWORD`、`DIRECTOR_EMAIL` / `DIRECTOR_PASSWORD`、`OPERATOR_EMAIL` / `OPERATOR_PASSWORD` | 登录 fixture |
| 文档常量 | `DOC_EFFECTIVE_ID`、`DOC_SUPERSEDED_ID`、`DOC_DRAFT_ID`、`DOC_TENANT_B_ID` | 受控文档版本 fixture |
| Token 常量 | `AGENT_TOKEN`、`SOURCE_TOKEN`、`SOURCE_B_TOKEN` | 系统身份 token |
| 环境常量 | `APP_ROLE` = `"qms_app"` | 非超级用户的应用 role 名 |

**章节来源**
- [tests/common/mod.rs:20-45](file://crates/qms-api/tests/common/mod.rs#L20-L45)

#### `init_env()` 环境变量注入

`init_env()` 在首次调用时通过 `OnceLock` 只初始化一次，设置 `QMS_APP_ENV=test`，并为 agent、source、source_b 三个系统主体注入 `TOKEN` / `ACTOR_ID` / `TENANT_ID`，同时设置 `QMS_SESSION_TTL_SECONDS=3600`。这是后续 `AppConfig::from_env_for_tests()` 读取的基础。

**章节来源**
- [tests/common/mod.rs:47-75](file://crates/qms-api/tests/common/mod.rs#L47-L75)

#### `admin_url()` 与 `replace_database()`

`admin_url()` 从 `QMS_TEST_ADMIN_URL` 环境变量取值，指向一个能连接 PostgreSQL superuser 的连接串；若缺失则直接 panic。`replace_database(base, database)` 把该 URL 的路径替换为新的数据库名，避免在每个用例中手写连接串。

**章节来源**
- [tests/common/mod.rs:77-97](file://crates/qms-api/tests/common/mod.rs#L77-L97)

#### `TestApp::create_app()` — 真实 PostgreSQL + 迁移 + 种子

`create_app()` 的完整流程如下：

```mermaid
flowchart TD
    Start(["create_app"]) --> InitEnv["init_env()"]
    InitEnv --> GenDb["生成 qms_it_{uuid} 作为 database name"]
    GenDb --> ConnectAdmin["以 QMS_TEST_ADMIN_URL 连接管理员数据库"]
    ConnectAdmin --> EnsureRoles["ensure_roles() 串行创建 qms_app role"]
    EnsureRoles --> CreateDb["CREATE DATABASE qms_it_xxx"]
    CreateDb --> ConnectAsAdmin["连接新库"]
    ConnectAsAdmin --> Migrate["sqlx::migrate!(\"../../migrations\")"]
    Migrate --> Seed["seed(&pool, SeedOptions { tenant_a/b, qa/director/operator/source })"]
    Seed --> BuildRouter["build_router(AppState::new(config, pool))"]
    BuildRouter --> Return(["返回 TestApp"])
```

关键点：
- 每个用例一个唯一 database name（基于 v4 UUID），天然隔离。
- `ensure_roles()` 使用 `pg_advisory_xact_lock(hashtext('qms_app_role'))` 在事务内加 advisory lock，避免并行测试竞争 `pg_authid` 的唯一索引。
- 应用层通过 `QMS_TEST_ADMIN_URL` 指向的数据库管理连接串来创建/删除数据库，从而绕过 RLS。
- seed 会创建租户 A/B、QA/Director/Operator/Agent/Source/SourceB 角色与文档 `DDD0-...` 系列 fixture。

**章节来源**
- [tests/common/mod.rs:99-133](file://crates/qms-api/tests/common/mod.rs#L99-L133)
- [tests/common/mod.rs:135-200](file://crates/qms-api/tests/common/mod.rs#L135-L200)

#### `cleanup()` 与 `DROP DATABASE ... WITH (FORCE)`

`cleanup()` 会关闭 admin 与 app 两个 pool、删除临时对象存储目录，再重连到管理员数据库并执行 `DROP DATABASE IF EXISTS "name" WITH (FORCE)`，保证幂等的强清理。

**章节来源**
- [tests/common/mod.rs:99-113](file://crates/qms-api/tests/common/mod.rs#L99-L113)

#### `ensure_roles()` 防并行 race

`ensure_roles()` 在同一事务内先 `PERFORM pg_advisory_xact_lock(...)` 再加锁，然后判断 `pg_roles` 中是否存在 `qms_app`，不存在才 `CREATE ROLE`。注释明确说明测试二进制并行运行且共享集群，因此 check-then-create 必须串行化。

**章节来源**
- [tests/common/mod.rs:115-133](file://crates/qms-api/tests/common/mod.rs#L115-L133)

#### `app_for_database()` — 复用已存在数据库

`app_for_database(database, object_store_root)` 用于 backup/restore 测试：跳过建库与 migrate，仅建立连接、构造 AppState 与 Router。这保证恢复后的查询走相同路由、授权与 RLS 路径。

**章节来源**
- [tests/common/mod.rs:232-280](file://crates/qms-api/tests/common/mod.rs#L232-L280)

### 通用请求构建器 `Req` 与 `send()`

`Req` 是一个不可变结构体，封装 method、uri、token、Idempotency-Key、If-Match、extra_headers 与 JSON body。链式 API 包括：

| 方法 | 说明 |
| --- | --- |
| `get/post/patch/put(uri)` | 创建请求构造器 |
| `token(&str)` | 写入 `Authorization: Bearer` 头 |
| `idem(&str)` | 写入 `Idempotency-Key` 头 |
| `if_match(i64)` | 写入 `If-Match: "version"` |
| `header(name, value)` | 追加额外头 |
| `body(Value)` | 序列化为 JSON 并写入 Content-Type |

`send(app, req)` 将 `Req` 转为 Axum `Request`，通过 `router.clone().oneshot(request)` 直接命中内存中的路由器，无需启动监听端口。响应体最多读 8MB，空体返回 `null`，非 JSON 则 panic 并打印方法与 URI 以便定位问题。

**章节来源**
- [tests/common/mod.rs:281-336](file://crates/qms-api/tests/common/mod.rs#L281-L336)
- [tests/common/mod.rs:338-395](file://crates/qms-api/tests/common/mod.rs#L338-L395)

### 登录与错误断言辅助

- `login(app, email, password)` → `/api/v1/auth/login`，断言 OK 并返回 `token` 字段。
- `qa_token()` / `director_token()` / `tenant_b_token()` 便捷包装。
- `error_code(body)` 取 `code` 字段或返回 `<missing code>`。
- `assert_error_shape(body)` 断言 error envelope 包含 `code`、`message`、`details`、`request_id` 四个字段。
- `create_source_record()` 便捷创建带 `dry_run=false` 的 source record。

**章节来源**
- [tests/common/mod.rs:397-464](file://crates/qms-api/tests/common/mod.rs#L397-L464)

## 架构总览

测试侧的协作关系如下：测试代码通过 `common` 创建 `TestApp`，用 `send()` 打轴上的 Axum Router，被处理的逻辑最终落到真实 PostgreSQL，并通过 `app_pool`（应用 role）访问数据。Outbox worker 相关测试还会内联启动一个本地 TCP stub 充当源系统的业务 API。

```mermaid
graph TB
    T["集成测试用例<br/>tokio::test"]
    C["common/mod.rs<br/>Req + send + create_app"]
    A["被测 Router<br/>Axum build_router"]
    K["qms-kernel<br/>command / outbox / idempotency"]
    D["PostgreSQL<br/>qms_app role + RLS"]
    S["stub TcpListener<br/>模拟源系统业务 API"]

    T --> C
    C --> A
    A --> K
    A --> D
    C --> D
    K --> D
    A -.->|HTTP POST/GET| A
    S -.->|模拟目标系统| A
```

**图表来源**
- [tests/common/mod.rs:338-395](file://crates/qms-api/tests/common/mod.rs#L338-L395)
- [src/bin/qms-outbox-worker.rs:1-100](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L1-L100)

## 详细组件分析

### 组件一：幂等键与 dry-run（`idempotency_and_dry_run.rs`）

该文件聚焦两条关键语义：**同 key + 同 payload 重复请求不被二次写入**，以及 **dry_run 不写表也不记审计**。

#### 幂等键指纹与同一键不同 payload 冲突

`same_key_and_same_payload_is_replayed_without_a_second_write` 断言：
- 第一次 `POST /api/v1/source-records` 返回 `201 CREATED`；
- 第二次携带相同 `Idempotency-Key` 与相同 body 返回 `201 CREATED`，且 `first["id"] == second["id"]`、`first["version"] == second["version"]`；
- 列表查询中 `source_record_id` 匹配的行数恰好为 1。

`samed_key_with_a_different_payload_is_rejected_with_409` 断言相同 key 但修改了 `payload.value` 后返回 `409 CONFLICT`，错误码为 `IDEMPOTENCY_KEY_CONFLICT`，且 `details.existing_fingerprint` 与 `details.incoming_fingerprint` 均为字符串。

`a_key_reused_for_another_source_event_is_rejected_and_alarmed` 断言同一 key 用在不同 `source_record_id` 上也会冲突，错误详情含 `existing_source_event_scope` / `source_event_scope`，并在审计表中出现 `SECURITY_IDEMPOTENCY_PAYLOAD_MISMATCH` 告警（category 为 `SECURITY`，payload 中记录 key、path、scope）。

`a_replayed_request_raises_no_alarm` 断言忠实 replay 不会触发告警。

`idempotency_keys_are_scoped_per_tenant` 强调幂等键按 tenant 与作用域隔离；而本用例使用了 source token（属于 tenant A），因此在 tenant B 的视角下同样被拒绝，说明 fixed server-side actor 决定了归属租户。

**章节来源**
- [tests/idempotency_and_dry_run.rs:1-96](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L1-L96)
- [tests/idempotency_and_dry_run.rs:98-145](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L98-L145)
- [tests/idempotency_and_dry_run.rs:147-200](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L147-L200)
- [tests/idempotency_and_dry_run.rs:202-250](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L202-L250)
- [tests/idempotency_and_dry_run.rs:252-274](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L252-L274)

#### dry-run 双分支断言

`dry_run_creates_no_rows_and_no_audit_records`：把 body 中 `dry_run` 置为 `true` 提交后，接口返回 `200 OK` 且 `dry_run=true`、`payload_hash` 为字符串；同时 `source-record` 列表中没有该记录，审计行数前后相等。

`dry_run_does_not_consume_the_idempotency_key`：dry-run 不消耗幂等键，因此之后再用相同 key 提交同样的请求可以真正创建记录。

`dry_run_on_a_human_write_preview_returns_the_planned_result`：对 human 写的 recall 接口也支持 dry-run，返回列表长度为 0。

`validation_errors_use_the_consistent_error_envelope`：把 `source_system` 留空后期望 `422 UNPROCESSABLE_ENTITY` 且错误码为 `VALIDATION_FAILED`，并用 `assert_error_shape` 校验 envelope。

```mermaid
flowchart TD
    Entry(["收到 source-records 请求"]) --> DryRun{"dry_run == true?"}
    DryRun -->|是| Validate["校验 payload 结构"]
    Validate --> OkV{"校验通过?"}
    OkV -->|否| ErrorEnvelope["返回 422 + VALIDATION_FAILED envelope"]
    OkV -->|是| Preview["计算 payload_hash 但不落库"]
    Preview --> ReturnPreview["返回 200 + {dry_run:true, payload_hash}"]
    DryRun -->|否| IdemCheck{"存在相同 Idempotency-Key?"}
    IdemCheck -->|是且 payload 相同| Replay["返回已存在的记录"]
    IdemCheck -->|是但 payload 不同| Conflict["返回 409 + IDEMPOTENCY_KEY_CONFLICT + alarm"]
    IdemCheck -->|否| Persist["持久化 source record + 审计"]
    Persist --> ReturnCreated["返回 201 Created"]
```

**图表来源**
- [tests/idempotency_and_dry_run.rs:276-385](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L276-L385)

### 组件二：Outbox 投递上限与死信（`outbox_delivery.rs`）

`outbox_delivery.rs` 验证“投递保持持久化 checkpoint、重试有界、超限转死信”。

夹具方法：
- `source_fact(app, record_id)`：通过 source token 创建 source record，断言 `CREATED`。
- `undelivered_command(app, token, suffix)`：先创建 source record，再通过 `POST /api/v1/events/from-source` 创建事件，最后通过 `POST /api/v1/containment-actions` 发出 hold 命令，返回 `outbox_message_id`。
- `attempt(app, token, outbox_id, outcome)`：调用 `POST /api/v1/outbox/{id}/delivery-attempt`。

关键用例：
- `a_failed_delivery_is_bounded_and_the_message_is_dead_lettered`：连续 4 次 `FAILED` 后状态仍为 `PENDING`、`attempts` 递增且 `max_attempts=5`；第 5 次失败后变为 `DEAD_LETTER`；再次失败返回 `409 CONFLICT`，错误码 `OUTBOX_DEAD_LETTERED`。列表查询中消息 `last_error` 等于上次 detail。审计中至少有一条 `OUTBOX_DELIVERY_ATTEMPT`。
- `a_delivered_command_is_never_attempted_again`：一次 `DELIVERED` 后状态为 `PUBLISHED`，且有 `published_at`；再次尝试 `FAILED` 返回 `409` 错误码 `OUTBOX_ALREADY_PUBLISHED`。
- `a_human_replay_gives_a_dead_letter_a_fresh_budget`：dead letter 后经 `POST /api/v1/outbox/{id}/replay` 获得新重试预算（续读可看到 fresh budget 与 reason）。

**章节来源**
- [tests/outbox_delivery.rs:1-236](file://crates/qms-api/tests/outbox_delivery.rs#L1-L236)

### 组件三：Outbox Worker 真实进程与 HTTP stub（`outbox_worker.rs`）

该文件验证 persistent Outbox worker 的全部生命周期行为，并通过内联 `Stub`（基于 `TcpListener`）模拟下游源系统。

#### 内部 Stub 的实现要点

`Stub` 持有 base_url、请求日志 `Arc<Mutex<Vec<String>>>` 与 `JoinHandle`。`drop` 时中止 handle。`declared_length(raw, end)` 解析 `content-length` 头部长度；`stub(status, body, hang)` 绑定随机端口，循环 accept 连接，累计读取直到读到完整 HTTP 头与正文后才写出响应。`hang=true` 表示让连接挂起，用于覆盖超时分支。

```mermaid
classDiagram
    class Stub {
        -String base_url
        -Arc~Mutex~Vec~String~~ requests
        -JoinHandle handle
        +count() usize
        +last() String
    }
    class StubDrop {
        +drop() void
    }
    class HeaderParser {
        +header_end(raw) Option~usize~
        +declared_length(raw,end) usize
    }

    Stub --> HeaderParser : "解析头部"
    StubDrop --> Stub : "中止 task"
```

**图表来源**
- [tests/outbox_worker.rs:31-113](file://crates/qms-api/tests/outbox_worker.rs#L31-L113)

#### 夹具

- `config(base_url, system, worker_id)`：构造 `WorkerConfig`，注册 `system -> Endpoint(new(base_url, "/api/v1/commands"))`。
- `source_fact(app, record_id)`：与 outbox_delivery 一致的 source record fixture。
- `hold_command(app, token, suffix, system)`：创建 source → event → containment action，返回 `(action_id, outbox_message_id)`。
- `outbox_message(app, token, outbox_id)`：从 `/api/v1/outbox` 列表中查找消息。
- `fast_forward(app, outbox_id)`：把 `next_attempt_at` 回退到过去，使下一次 `run_once` 立即可选。

#### 关键用例矩阵

| 用例 | 验证点 |
| --- | --- |
| `a_command_is_delivered_through_the_source_system_business_api` | `claimed=delivered=1`，服务端收到 `POST /api/v1/commands`、`Content-Type: application/json`、CloudEvent 包含 `qms.containment.command_issued`，消息 status=`PUBLISHED`、`claimed_by=null<docs>
# API 集成测试

<cite>
**本文档引用的文件**
- [crates/qms-api/tests/common/mod.rs](file://crates/qms-api/tests/common/mod.rs)
- [crates/qms-api/tests/idempotency_and_dry_run.rs](file://crates/qms-api/tests/idempotency_and_dry_run.rs)
- [crates/qms-api/tests/outbox_delivery.rs](file://crates/qms-api/tests/outbox_delivery.rs)
- [crates/qms-api/tests/outbox_worker.rs](file://crates/qms-api/tests/outbox_worker.rs)
- [crates/qms-api/tests/golden_loop.rs](file://crates/qms-api/tests/golden_loop.rs)
- [crates/qms-api/tests/concurrency.rs](file://crates/qms-api/tests/concurrency.rs)
- [crates/qms-api/src/seed.rs](file://crates/qms-api/src/seed.rs)
- [crates/qms-api/src/outbox_worker.rs](file://crates/qms-api/src/outbox_worker.rs)
- [crates/qms-api/src/bin/qms-outbox-worker.rs](file://crates/qms-api/src/bin/qms-outbox-worker.rs)
- [crates/qms-api/Cargo.toml](file://crates/qms-api/Cargo.toml)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考虑](#性能考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介

OMNI-QMS 的 `qms-api` crate 使用一组面向真实 PostgreSQL 的 Rust 集成测试，用来验证整个 HTTP 路由、行级安全（RLS）、幂等键、Outbox 出站投递与审计链路的正确性。这些测试不使用内存替代物：每一个测试用例都会在自己的数据库实例上运行完整的迁移、种子数据注入与真实的 Axum Router。本文档聚焦 `tests/common/mod.rs` 提供的测试骨架，以及围绕幂等、dry-run、Outbox 投递/Worker 与端到端 golden loop 的测试范式与排障方法。

本项目的集成测试遵循“真实基础设施 + 隔离数据库”的原则，因此测试本身也充当了系统可部署性的回归验证：只要测试能在一套最小可用的 PostgreSQL 上通过，就说明数据库变更、迁移脚本、角色配置与 API 契约是同步的。

**Section sources**
- [crates/qms-api/tests/common/mod.rs:1-12](file://crates/qms-api/tests/common/mod.rs#L1-L12)

## 项目结构

`qms-api` crate 中所有集成测试都位于 `crates/qms-api/tests/` 下。其中 `common/mod.rs` 是唯一被其他测试模块 `mod common;` 引用的共享夹具层；其余 `.rs` 文件按业务主题组织为独立用例集：

| 文件 | 职责 |
| --- | --- |
| `tests/common/mod.rs` | 测试骨架：环境注入、应用创建/清理、请求构造器、鉴权令牌辅助 |
| `tests/idempotency_and_dry_run.rs` | 幂等键指纹 + dry-run 双分支断言 |
| `tests/outbox_delivery.rs` | 出站投递重试、死信与人工重放 |
| `tests/outbox_worker.rs` | Outbox Worker 进程行为（claim、超时、租户隔离、租约过期抢占） |
| `tests/golden_loop.rs` | 端到端闭环 A—F 数据流与 Auto-OQ 报告 |
| `tests/concurrency.rs` | 冻结/发货回执 race 的并发压力断言 |
| `src/bin/qms-outbox-worker.rs` | 真正的 Worker 可执行程序入口 |

```mermaid
graph TB
    subgraph "集成测试层"
        Common["tests/common/mod.rs<br/>TestApp / Req / send"]
        Idem["tests/idempotency_and_dry_run.rs"]
        OutDel["tests/outbox_delivery.rs"]
        OutWr["tests/outbox_worker.rs"]
        Gold["tests/golden_loop.rs"]
        Conc["tests/concurrency.rs"]
    end

    subgraph "被测系统"
        Router["Axum Router"]
        Auth["鉴权与 RLS"]
        Kernel["qms-kernel<br/>outbox / command / idempotency"]
    end

    subgraph "持久化层"
        PG[("PostgreSQL<br/>每用例一个 database")]
    end

    Common --> Idem
    Common --> OutDel
    Common --> OutWr
    Common --> Gold
    Common --> Conc

    Idem --> Router
    OutDel --> Router
    OutWr --> Router
    Gold --> Router
    Conc --> Router

    Router --> Auth
    Router --> Kernel
    Auth --> PG
    Kernel --> PG
```

**Diagram sources**
- [crates/qms-api/tests/common/mod.rs:135-260](file://crates/qms-api/tests/common/mod.rs#L135-L260)
- [crates/qms-api/tests/outbox_worker.rs:118-160](file://crates/qms-api/tests/outbox_worker.rs#L118-L160)
- [crates/qms-api/tests/golden_loop.rs:1-30](file://crates/qms-api/tests/golden_loop.rs#L1-L30)

**Section sources**
- [crates/qms-api/tests/common/mod.rs:1-20](file://crates/qms-api/tests/common/mod.rs#L1-L20)
- [crates/qms-api/Cargo.toml:1-44](file://crates/qms-api/Cargo.toml#L1-L44)

## 核心组件

### 测试骨架：`init_env()`

`init_env()` 在一个全局 `OnceLock` 上一次性写入测试环境变量。它设置：

- `QMS_APP_ENV=test`：标记当前为测试模式，使 seeded 行为可被生产环境拒绝；
- Agent 的 token、actor_id、tenant_id：`QMS_AGENT_TOKEN`、`QMS_AGENT_ACTOR_ID`、`QMS_AGENT_TENANT_ID`；
- Source（来源系统）三组连接参数：`QMS_SOURCE_*`、`QMS_SOURCE_B_*`，均指向租户 A；
- `QMS_SESSION_TTL_SECONDS=3600`：会话存活时间用于登录流程。

由于使用 `OnceLock::get_or_init`，该函数对后续调用直接返回已完成结果，不会产生重复的环境变量写入副作用。

**Section sources**
- [crates/qms-api/tests/common/mod.rs:44-66](file://crates/qms-api/tests/common/mod.rs#L44-L66)

### 应用创建：`TestApp::create_app()`

`create_app()` 是整个测试生态的核心构造器，其步骤如下：

1. 调用 `init_env()` 确保环境变量就绪；
2. 生成唯一库名 `qms_it_<uuid>`；
3. 以超户连接 `admin_url()`（由 `QMS_TEST_ADMIN_URL` 提供），先执行 `ensure_roles()` 保证 `qms_app` 角色存在；
4. 通过超级用户连接创建该 test database；
5. 切换到新建库的连接，执行 `sqlx::migrate!` 应用全部迁移（路径为仓库根 `../../migrations`）；
6. 调用 `seed()` 写入租户 A/B、QA/Director/Operator/Agent/Source/SourceB 六个 actor 与受控文档；
7. 以 `APP_ROLE` 用户名连接池作为应用连接；
8. 从 `AppConfig::from_env_for_tests` 构建配置并挂载到 `AppState`，最后用 `qms_api::build_router(state)` 装配完整路由。

测试结束后 `cleanup()` 会关闭两个连接池、删除临时对象存储目录，并再次以 superuser 连接执行 `DROP DATABASE IF EXISTS "<name>" WITH (FORCE)`，保证每次运行都是干净的空库，避免残留数据导致下游测试误判。

**Section sources**
- [crates/qms-api/tests/common/mod.rs:135-200](file://crates/qms-api/tests/common/mod.rs#L135-L200)
- [crates/qms-api/tests/common/mod.rs:99-113](file://crates/qms-api/tests/common/mod.rs#L99-L113)

### 并发安全的角色初始化：`ensure_roles()`

`ensure_roles()` 在同一个 advisory lock 事务 (`pg_advisory_xact_lock(hashtext('qms_app_role'))`) 内判断并创建角色。这是必要的——因为测试二进制可以并行启动并共享同一个集群，若不用 advisory lock 串行化 “check-then-create”，就会出现两个会话在 `pg_authid` 唯一索引上 race 的风险。

**Section sources**
- [crates/qms-api/tests/common/mod.rs:115-133](file://crates/qms-api/tests/common/mod.rs#L115-L133)

### 常量约定

`common/mod.rs` 集中定义所有跨用例引用的固定标识，便于单点修改与断言：

| 常量 | 用途 |
| --- | --- |
| `TENANT_A` / `TENANT_B` | 租户 A、B 的 UUID（`0x11..` / `0x22..`） |
| `QA_ACTOR_ID` / `DIRECTOR_ACTOR_ID` / `OPERATOR_ACTOR_ID` / `AGENT_ACTOR_ID` | 各角色 actor ID |
| `SOURCE_ACTOR_ID` / `SOURCE_B_ACTOR_ID` / `TENANT_B_ACTOR_ID` | 来源系统与租户 B actor |
| `QA_EMAIL` / `DIRECTOR_EMAIL` / `OPERATOR_EMAIL` | 各角色邮箱 |
| `QA_PASSWORD` / `DIRECTOR_PASSWORD` / `OPERATOR_PASSWORD` | 密码 |
| `DOC_EFFECTIVE_ID` / `DOC_SUPERSEDED_ID` / `DOC_DRAFT_ID` / `DOC_TENANT_B_ID` | 受控文档示例 UUID |
| `AGENT_TOKEN` / `SOURCE_TOKEN` / `SOURCE_B_TOKEN` | 各系统 bearer token |
| `APP_ROLE` | `"qms_app"` |

**Section sources**
- [crates/qms-api/tests/common/mod.rs:22-42](file://crates/qms-api/tests/common/mod.rs#L22-L42)

### 请求构造器：`Req` 与 `send()`

`Req` 是一个不可变请求描述结构体，支持链式构造：

- `get` / `post` / `patch` / `put`：选择方法与 URI；
- `token(&str)`：附加 `Authorization: Bearer <token>`；
- `idem(&str)`：附加自定义 `Idempotency-Key` 头；
- `if_match(i64)`：附加 `If-Match: "<version>"`；
- `header(name, value)`：附加额外头；
- `body(Value)`：序列化为 JSON 并设置 `Content-Type: application/json`。

`send(app, req)` 将请求经 Axum Router 的 `oneshot` 执行，读取响应体（上限 8 MiB），自动把空体解析为 `Value::Null`，非 JSON 体则抛出包含请求方法与 URI 的错误信息。返回 `(StatusCode, Value)` 供每个用例断言。

**Section sources**
- [crates/qms-api/tests/common/mod.rs:290-380](file://crates/qms-api/tests/common/mod.rs#L290-L380)

### 登录与令牌获取

- `login(app, email, password)`：调用 `/api/v1/auth/login` 并断言 `200 OK`，返回 token；
- `qa_token` / `director_token` / `tenant_b_token`：基于不同账号快捷获取；
- `error_code(&Value)` / `assert_error_shape(&Value)`：从错误响应中提取 `code` 字段并校验标准错误信封（必须含 `code`、`message`、`details`、`request_id`）。

此外还提供 `create_source_record(app, record_id, payload)` 封装标准的源记录创建请求，统一了 `dry_run: false`、`source_system: LIMS`、`object_type: QUALITY_EVENT` 等固定字段。

**Section sources**
- [crates/qms-api/tests/common/mod.rs:382-464](file://crates/qms-api/tests/common/mod.rs#L382-L464)

### `app_for_database()`：对已有数据库启动应用

`app_for_database(database, object_store_root)` 适用于“恢复后数据库”场景：不创建新库、不跑迁移、只装配路由。这保证恢复后的断言同样走相同的路由、鉴权与行级安全逻辑，与实际部署一致。

**Section sources**
- [crates/qms-api/tests/common/mod.rs:232-270](file://crates/qms-api/tests/common/mod.rs#L232-L270)

## 架构总览

下图展示一次典型的集成测试生命周期：测试驱动 → 真实 Axum 路由 → 事务/幂等锁 → PostgreSQL。

```mermaid
sequenceDiagram
    participant T as "测试用例"
    participant CA as "create_app()"
    participant AD as "PgPool(超户)"
    participant DB as "PostgreSQL"
    participant RA as "Router(测试态)"
    participant SD as "seed()"

    T->>CA: create_app()
    CA->>CA: init_env()
    CA->>AD: connect(QMS_TEST_ADMIN_URL)
    CA->>AD: ensure_roles()
    CA->>AD: CREATE DATABASE qms_it_uuid
    CA->>DB: 建库
    CA->>DB: sqlx::migrate!(../../migrations)
    CA->>SD: seed(tenant_a/b, actors, docs)
    SD->>DB: INSERT INTO actors / credentials / documents
    CA->>RA: build_router(AppState)
    T->>RA: send(Req::post(...).token().idem().body())
    RA->>DB: 事务 / 幂等锁 / RLS
    DB-->>RA: 结果
    RA-->>T: (StatusCode, Value)
    T->>CA: cleanup()
    CA->>AD: DROP DATABASE ... WITH (FORCE)
```

**Diagram sources**
- [crates/qms-api/tests/common/mod.rs:135-200](file://crates/qms-api/tests/common/mod.rs#L135-L200)
- [crates/qms-api/tests/common/mod.rs:99-113](file://crates/qms-api/tests/common/mod.rs#L99-L113)
- [crates/qms-api/tests/common/mod.rs:338-380](file://crates/qms-api/tests/common/mod.rs#L338-L380)

## 详细组件分析

### 组件一：幂等键指纹与 dry-run 双分支断言（`idempotency_and_dry_run.rs`）

本用例集演示了“幂等键指纹 + dry-run”的双分支行为，是理解整个 outbox 链路幂等语义的最佳起点。

#### 幂等键同键同载荷：重复提交应被去重

第一个用例创建一条 source record，然后使用完全相同的 `Idempotency-Key` 与 payload 再发一次。断言要点：

- 两次均返回 `201 Created`；
- 返回的 `id` 与 `version` 完全相同；
- 查询 `source-records` 列表时，匹配 `source_record_id` 的行数恰好为 1。

这说明幂等键命中时不会创建第二条记录，而是原样返回首写结果。

**Section sources**
- [crates/qms-api/tests/idempotency_and_dry_run.rs:30-80](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L30-L80)

#### 幂等键同键不同载荷：返回 409 冲突

第二个用例先用 key 成功写入，然后改 payload 中的 `value` 为另一值，再次以同一 key 提交。预期：

- 返回 `409 Conflict`；
- `code == "IDEMPOTENCY_KEY_CONFLICT"`；
- 错误信封满足 `assert_error_shape`；
- `details.existing_fingerprint` 与 `details.incoming_fingerprint` 均为字符串（即指纹已计算）。

这验证了“同一 key 对应不同业务内容时被拒绝”的安全策略。

**Section sources**
- [crates/qms-api/tests/idempotency_and_dry_run.rs:82-122](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L82-L122)

#### 幂等键复用至另一个 source event scope：告警

第三个用例验证幂等键作用域是“租户 + source event”。当同一 key 被用于另一个 `source_record_id`（形成新的 source event scope）时：

- 返回 `409 Conflict`；
- `details.existing_source_event_scope` 与 `details.source_event_scope` 分别显示旧值与新值；
- 审计表必有一条 `action == "SECURITY_IDEMPOTENCY_PAYLOAD_MISMATCH"` 且 `category == "SECURITY"` 的记录；
- 审计 payload 需带 `idempotency_key`、`path`、两个 source event scope。

**Section sources**
- [crates/qms-api/tests/idempotency_and_dry_run.rs:124-190](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L124-L190)

#### 忠实 replay 不产生告警

第四个用例断言：如果第二次提交的 payload 与第一次完全一致，则虽然仍返回 `201 Created`，但**不会**产生任何 `SECURITY_IDEMPOTENCY_PAYLOAD_MISMATCH` 审计条目。这说明 replay 是被允许的静默路径，只有 payload 变化才被视为异常。

**Section sources**
- [crates/qms-api/tests/idempotency_and_dry_run.rs:192-235](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L192-L235)

#### 幂等键按租户分片

第五个用例强调：租户 B 无法使用 SOURCE_TOKEN（因为服务端固定 actor 属于租户 A），因此即便尝试跨租户复用同一 key，也会被拒绝——幂等键的分片边界不仅由 key 构成，还受 tenant 上下文约束。

**Section sources**
- [crates/qms-api/tests/idempotency_and_dry_run.rs:237-267](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L237-L267)

#### dry-run：不落盘、不写审计、不消耗幂等键

本用例集提供了三个关于 dry-run 的断言：

1. **dry run 不创建任何行且不留审计记录**：携带 `dry_run: true` 的请求返回 `200 OK`，响应体中也有 `dry_run: true` 和 `payload_hash`；随后检查 `source-records` 列表中没有该 `source_record_id` 的记录，并且前后 audit 条目数量不变；
2. **dry run 不消耗幂等键**：dry-run 之后用同一 key 进行正常写入，应当成功返回 `201 Created`；
3. **人类写入的 dry run 预览返回计划结果**：对 `/api/v1/recalls` 的 dry-run POST 返回 `dry_run: true`，且 GET `recalls` 列表为空。

```mermaid
flowchart TD
    Start(["POST /api/v1/source-records"]) --> HasKey{"是否携带 Idempotency-Key?"}
    HasKey -->|否| Validate["校验请求体"]
    HasKey -->|是| Lookup["查幂等键指纹"]
    Lookup --> Found{"已命中?"}
    Found -->|是| SamePayload{"payload 是否与上次一致?"}
    SamePayload -->|是| ReturnOld["返回上次记录<br/>不写库"]
    SamePayload -->|否| Conflict["返回 409<br/>触发告警"]
    Found -->|否| DryRun{"dry_run 为真?"}
    DryRun -->|是| ReturnPreview["返回预测结果<br/>不落盘不审计"]
    DryRun -->|否| Write["写入记录并消费幂等键"]
    Validate --> DryRun
    Write --> ReturnNew["返回 201 Created"]
    ReturnNew --> End(["结束"])
    ReturnOld --> End
    Conflict --> End
    ReturnPreview --> End
```

**Diagram sources**
- [crates/qms-api/tests/idempotency_and_dry_run.rs:30-80](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L30-L80)
- [crates/qms-api/tests/idempotency_and_dry_run.rs:269-330](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L269-L330)

#### 错误信封一致性

最后一个用例用错误的 `source_system` 触发校验失败，断言状态码为 `422 Unprocessable Entity` 且错误信封符合 `assert_error_shape`、`code == "VALIDATION_FAILED"`。这意味着所有业务校验失败都应走统一的错误信封格式，便于上游消费方稳定处理。

**Section sources**
- [crates/qms-api/tests/idempotency_and_dry_run.rs:332-385](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L332-L385)

### 组件二：Outbox 投递与死信（`outbox_delivery.rs`）

该用例集验证“有界的出站投递、死信与重放”：投递保留持久检查点、重试次数有限、超限后转死信；被投递过的命令不会被再次尝试，死信也不会被自动重试，只有人工重放才会给新的重试预算。

#### 固定夹具

- `source_fact`：封装一次带幂等键的源事实写入，固定 `source_system: LIMS`、`source_version: "1"`、`unit: cfu_per_25g`；
- `undelivered_command`：先写一个 source fact，再调用 `events/from-source` 触发规则事件，最后发起 `containment-actions` 的 `LOT_HOLD` 指令，并返回 `outbox_message_id`；
- `attempt`：封装对 `/api/v1/outbox/{outbox_id}/delivery-attempt` 的 POST，附带 `outcome`（`FAILED` / `DELIVERED`）与 `detail`。

**Section sources**
- [crates/qms-api/tests/outbox_delivery.rs:12-115](file://crates/qms-api/tests/outbox_delivery.rs#L12-L115)

#### 失败投递会被限制重试并最终进入死信

用例循环 4 次调用 `delivery-attempt`，断言每次返回：

- `status == 200 OK`；
- `body.status == "PENDING"`；
- `attempts` 依次为 1..4；
- `max_attempts == 5`。

第 5 次失败后断言状态变为 `DEAD_LETTER`、`attempts == 5`。第 6 次再次失败时返回 `409 Conflict` 且 `code == "OUTBOX_DEAD_LETTERED"`——即死信之后的重试被明确拒绝。

此外还会检查 `/api/v1/outbox` 列表中该消息的状态、重试次数、`last_error`（应等于传入的 detail），以及审计表中是否存在 `OUTBOX_DELIVERY_ATTEMPT` 动作。

**Section sources**
- [crates/qms-api/tests/outbox_delivery.rs:117-176](file://crates/qms-api/tests/outbox_delivery.rs#L117-L176)

#### 成功的投递不会再被尝试

当 `delivery-attempt` 返回 `DELIVERED` 后：

- 状态变为 `PUBLISHED`，`attempts == 1`，`published_at` 有值；
- 再次提交失败会收到 `409 Conflict` 且 `code == "OUTBOX_ALREADY_PUBLISHED"`。

这证明了“成功投递永不重新投递”的不变量。

**Section sources**
- [crates/qms-api/tests/outbox_delivery.rs:178-195](file://crates/qms-api/tests/outbox_delivery.rs#L178-L195)

#### 人工重放给死信带来全新的预算

在 5 次失败后，调用 `/api/v1/outbox/{outbox_id}/replay`，并在请求体带上 `reason` 与 `dry_run`；断言重放成功（200 OK）。这个用例说明：死信是一条终态，必须由人主动介入才能重新获得重试机会。

**Section sources**
- [crates/qms-api/tests/outbox_delivery.rs:197-236](file://crates/qms-api/tests/outbox_delivery.rs#L197-L236)

### 组件三：真实 Outbox Worker 进程（`outbox_worker.rs`）

`outbox_worker.rs` 同时定义了被测代码 (`qms_api::outbox_worker`) 与针对它的集成测试。测试侧实现了一个轻量 TCP stub，模拟下游来源系统的业务接口。

#### Stub 服务端

Stub 通过 `TcpListener::bind("127.0.0.1:0")` 随机端口监听，读取原始请求字节，解析头部并解析 `Content-Length`。`stub(status, body, hang)` 有两种模式：

- `hang=false`：立即回写固定的 `HTTP/1.1 {status} STUB` 响应；
- `hang=true`：无限睡眠，从而让 worker 暴露超时逻辑。

请求体被收集到 `Arc<Mutex<Vec<String>>>` 中，可通过 `count()` 与 `last()` 观察发送内容与次数。

**Section sources**
- [crates/qms-api/tests/outbox_worker.rs:1-115](file://crates/qms-api/tests/outbox_worker.rs#L1-L115)

#### 夹具

- `config(base_url, system, worker_id)`：构造 `WorkerConfig`，把 `{system}` 映射到 `{base_url}/api/v1/commands`；
- `source_fact` / `hold_command`：复用 source record + event + containment-actions 流程，返回 `(action_id, outbox_message_id)`；
- `outbox_message(app, token, outbox_id)`：从 `/api/v1/outbox` 列表查出目标消息；
- `fast_forward(app, outbox_id)`：把 `outbox_messages.next_attempt_at` 改为过去 1 秒，从而跳过 backoff，让下一次 `run_once` 立刻可见下一轮重试；
- `hold_command_id(app)`：取出最近创建的 outbox message id。

**Section sources**
- [crates/qms-api/tests/outbox_worker.rs:118-245](file://crates/qms-api/tests/outbox_worker.rs#L118-L245)

#### 用例逐条梳理

| 用例 | 核心断言 |
| --- | --- |
| 命令经由来源系统业务 API 投递 | `claim_next`/`run_once` 的 claim=1、delivered=1；stub 收到一条 `POST /api/v1/commands`，Body 是完整的 CloudEvent 且含 `qms.containment.command_issued` 与幂等键；消息状态 `PUBLISHED`、`claimed_by` 为空、`next_attempt_at` 为空；审计中出现 `OUTBOX_DELIVERY_ATTEMPT` 且 `actor_kind=SYSTEM`、`outcome=DELIVERED`；持货动作仍是 `PENDING` 且 `verified_at` 为空 |
| 被拒绝的命令有限重试后死信 | 首次失败 status=`PENDING`、`attempts==1`、`last_error` 含错误码、`next_attempt_at` 有值；backoff 期间 `run_once` 的 claimed=0；之后每轮 fast_forward 后 attempts 递增至 5，最终 `DEAD_LETTER` 且 `dead_lettered` 计数为 1；stub 总请求数为 5；死信后再次 advance 仍不重试 |
| 活跃 claim 阻挡第二个工作者，过期 lease 可抢占 | 第一工作者优先 claim 成功后第二工作者 claim 返回 none；手动把 `claim_expires_at` 置为过去，第二工作者可抢占；抢占仅更新 claim，不实际投递；lease 过期的消息不应被占用 |
| 平台通知永不 claim | 只有命令才有投递目标；通知仍停留在 `PENDING`、`attempts==0`、`claimed_by` 为空 |
| 未配置的 target system 留给人工 | `claim_next` 返回 0，消息保持 `PENDING` |
| 超时是一次记录的失败而非静默成功 | `failed==1`、`published_at` 为空、`last_error` 包含 "timeout"、`claimed_by` 为空 |
| 不可达端点是已记录的失败 | 连接 `http://127.0.0.1:1` 时 failed=1 |
| 人工重放后立即可再次 claim | 5 次失败后 replay 成功，下次 `run_once` 即可 delivered |
| 被 claim 的命令不被两个工作者重复投递 | 第二工作者的 claim=0、stub 无请求 |
| Worker 只触碰自己的租户 | 把 worker 的 tenant_id 设为 `TENANT_B` 时 claimed=0 |

```mermaid
stateDiagram-v2
    [*] --> PENDING : "命令入队"
    PENDING --> CLAIMED : "claim_next 成功"
    CLAIMED --> PENDING : "超时 / 连接失败(释放租约)"
    CLAIMED --> PUBLISHED : "2xx 接收确认"
    PENDING --> PENDING : "重试, attempts++"
    PENDING --> DEAD_LETTER : "达到 max_attempts"
    PUBLISHED --> [*] : "终结"
    DEAD_LETTER --> CLAIMED : "人工 replay"
    PENDING --> PENDING : "租户/endpoint 不匹配, 留给人工"
```

**Diagram sources**
- [crates/qms-api/tests/outbox_worker.rs:201-330](file://crates/qms-api/tests/outbox_worker.rs#L201-L330)
- [crates/qms-api/src/outbox_worker.rs:1-60](file://crates/qms-api/src/outbox_worker.rs#L1-L60)

### 组件四：端到端 Golden Loop A—F（`golden_loop.rs`）

Golden Loop 测试实现了“技术黄金闭环 A—F 验证引用拒收、幂等、G3 拒绝、人签事务、篡改检出及自动测试报告”的全部六个步骤。每一步都在 Auto-OQ 报告中返回 name、self_test、measurements 与 result 字段。

#### 报告结构

`/api/v1/auto-oq/run` 返回一个报告，其中：

- `golden_loop` 数组必须依次包含步骤 `"A", "B", "C", "D", "E", "F"`；
- 每项需有非空的 `name`、非空的 `self_test`、`measurements` 对象、`result` 为 `PASS`；
- `golden_loop_total == 6`、`golden_loop_passed == 6`；
- `substitutes_for_customer_acceptance` 必须为 `false`，且 `golden_loop_note` 文本中包含 "does not substitute" 与 "section 9" 字样——声明技术证据不能替代客户的真实数据验收。

**Section sources**
- [crates/qms-api/tests/golden_loop.rs:100-160](file://crates/qms-api/tests/golden_loop.rs#L100-L160)

#### 六步语义与测量指标

| 步骤 | 被测行为 | 关键测量指标 |
| --- | --- | --- |
| A | Agent 草稿引用有效文档版本；不带引用的草稿被拒（`CITATION_REQUIRED`） | `ai_drafted_events >= 1`、`uncited_ai_drafts == 0` |
| B | 幂等键同键同载荷不去重为第二条；同键不同载荷返回 `IDEMPOTENCY_KEY_CONFLICT` | `idempotency_keys >= 1`、`unsettled_keys == 0`、`malformed_fingerprints == 0` |
| C | Agent 不得签名，被 G3 拒绝（`AGENT_G3_REJECTED`） | `agent_g3_rejections >= 1` |
| D | 人类签名写入签名与审计项于同一事务 | `signatures >= 1`、`non_human_signatures == 0`、`unbound_signatures == 0`、`orphan_signatures == 0` |
| E | 篡改检测 | `tampered_probe_detected == true` |
| F | 自检汇总 | `checks_total >= 5`、`checks_passed == checks_total` |

**Section sources**
- [crates/qms-api/tests/golden_loop.rs:162-300](file://crates/qms-api/tests/golden_loop.rs#L162-L300)

#### 故意破坏不变量的情形

最后一例刻意绕过正常路径直插一条“非人类签名”（`signer_kind = 'AGENT'`）到 `quality_events` 对应的 signature 行，断言 Step D 的 `result == "FAIL"`、`non_human_signatures == 1`、`unbound_signatures == 1`，并且整体 `golden_loop_passed` 小于 6。这说明 golden loop 的 PASS 是真断言，不会被脏数据蒙蔽。

**Section sources**
- [crates/qms-api/tests/golden_loop.rs:302-334](file://crates/qms-api/tests/golden_loop.rs#L302-L334)

### 组件五：并发 race 验证（`concurrency.rs`）

`concurrency.rs` 验证“冻结/发货 receipt race”的真实表现：8 个任务并发投递两个相反状态的 receipt（`VERIFIED` vs `ACCEPTED` 且 `actual_state == NOT_HELD`）。断言每个任务要么被应用、要么以 `CONTAINMENT_ALREADY_VERIFIED` 拒绝，绝不丢失；最终 hold 动作的 status 必须是 `VERIFIED`，即“已被验证实货位永远不会被竞态的 receipt 降级”。

该用例使用五连接 pool 上的任务真正重叠 read/write，因此它是 SQL 层并发正确性的最强验证。

**Section sources**
- [crates/qms-api/tests/concurrency.rs:1-200](file://crates/qms-api/tests/concurrency.rs#L1-L200)

## 依赖关系分析

```mermaid
graph LR
    Test["测试用例<br/>*.rs"] --> Common["common/mod.rs<br/>TestApp / Req / send"]
    Common --> Seed["seed.rs<br/>SeedOptions / seed()"]
    Common --> Kernel["qms-kernel<br/>idempotency / outbox"]
    Common --> Router["qms_api lib<br/>build_router"]
    Router --> Kernel
    Outworker["outbox_worker 测试"] --> OW["src/outbox_worker.rs"]
    OW --> Kernel
    Bin["bin/qms-outbox-worker.rs"] --> OW
    Bin --> SQLX["sqlx PgPool"]
    Seed --> SQLX
    Common --> SQLX
```

**Diagram sources**
- [crates/qms-api/tests/common/mod.rs:135-260](file://crates/qms-api/tests/common/mod.rs#L135-L260)
- [crates/qms-api/tests/outbox_worker.rs:1-115](file://crates/qms-api/tests/outbox_worker.rs#L1-L115)
- [crates/qms-api/src/bin/qms-outbox-worker.rs:1-100](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L1-L100)
- [crates/qms-api/Cargo.toml:1-44](file://crates/qms-api/Cargo.toml#L1-L44)

| 依赖方向 | 说明 |
| --- | --- |
| 测试 → `common/mod.rs` | 所有测试用例通过 `mod common;` 引用骨架 |
| `common/mod.rs` → `qms_api::seed` | `create_app()` 调用 `seed()` 写入 fixture |
| `common/mod.rs` → `qms_api::state::AppState` | 装配测试态与 Router |
| `common/mod.rs` → `sqlx` | 建库、迁移、角色管理、`DROP DATABASE` |
| 测试 → `qms_api::outbox_worker` | `outbox_worker.rs` 测试直接调用 `claim_next`、`run_once` |
| `src/bin/qms-outbox-worker.rs` → `qms_api::outbox_worker` | 可执行程序复用同一运行时内核 |
| `src/outbox_worker.rs` → `qms_kernel` | 借用 kernel 的 `DEFAULT_MAX_ATTEMPTS`、`DeliveryState`、`record_attempt` 等 |

**Section sources**
- [crates/qms-api/Cargo.toml:1-44](file://crates/qms-api/Cargo.toml#L1-L44)
- [crates/qms-api/tests/common/mod.rs:1-12](file://crates/qms-api/tests/common/mod.rs#L1-L12)

## 性能考虑

集成测试的性能主要取决于 PostgreSQL 的冷启与迁移开销，以下是几条实践建议：

1. **每个用例独立数据库名**：`create_app()` 使用 `qms_it_<uuid>` 命名，配合 `DROP DATABASE ... WITH (FORCE)` 保障强隔离。即使用例并发执行，也不会互相覆盖数据。
2. **`OnceLock` 避免重复初始化**：`init_env()` 只写一次环境变量，减少测试启动时的环境变量读写开销。
3. **`admin_pool` 连接数限制为 1**：建库与迁移阶段只用 1 连接，避免不必要的竞争；应用连接池分别使用 4~5 连接，足以支撑单次请求的并发路由与 SQL 调用。
4. **`DROP DATABASE ... WITH (FORCE)`**：强制终止所有现有连接后再删除，防止 `database is being accessed by other users` 导致的用例阻塞。
5. **Worker 侧 backoff 与 lease**：`next_attempt_at` 配合 `fast_forward` 直接更新时间戳，比真实等待更高效；lease 机制避免多 worker 争抢同一消息。
6. **`content-length` 精确解析的 stub**：TCP stub 只等到完整请求头+body 再落盘，避免部分读取造成的日志污染，适合快速连续压测。

[本节为通用指导，不直接分析具体源码文件，故不提供 Section sources]

## 故障排查指南

| 现象 | 可能原因 | 定位方式 |
| --- | --- | --- |
| 所有用例报 `QMS_TEST_ADMIN_URL must point at a PostgreSQL superuser database` | 未设置超户连接串 | 检查是否设置了 `QMS_TEST_ADMIN_URL` 环境变量，并确保其指向具备 `CREATE ROLE` / `CREATE DATABASE` 权限的数据库 |
| `create test database as admin` 或 `apply migrations` 失败 | 迁移路径或权限问题 | 确认 `sqlx::migrate!("../../migrations")` 相对路径能从 `cargo test` 的工作目录解析到 `migrations/`；检查 `qms_app` 角色是否有相应 schema 写入权限 |
| `response for {} {} was not JSON` | 某个路由返回了非 JSON 体（例如空体以外的 HTML 报错页） | 查看 `send()` 抛出的 panic 消息中的 `req.method` 与 `req.uri`，再查对应 route 是否返回了意外响应 |
| `a reused key with a different payload must raise an alarm` | 幂等指纹未区分 source event scope 或未写 audit | 核对 `idempotency_and_dry_run.rs` 中审计查找条件与 `SECURITY_IDEMPOTENCY_PAYLOAD_MISMATCH` 的 action 名称 |
| dry-run 后 `source-record` 仍有记录 | 幂等键被提前消费或 `dry_run` 未被短路 | 检查 dry-run 分支是否在消费幂等键之前就已落盘 |
| 死信后还能被重试 | 最大尝试数 > 5 或 replay 没有清零预算 | 核对 `DEFAULT_MAX_ATTEMPTS` 与 `attempts` 递增逻辑；人工 replay 后应重置为 1 |
| Worker 始终 claimed=0 | tenant 不匹配或 target system 未配置 | 确认 `config()` 中的 system 与 outbox 消息的 `target_system` 一致；tenant 必须与消息所属租户相同 |
| 并发用例出现“receipt 丢失” | 缺少串行化或乐观锁 | 该用例断言每个 receipt 要么 `OK` 要么 `CONFLICT(CONTAINMENT_ALREADY_VERIFIED)`，若出现其它状态说明并发模型已损坏 |

**Section sources**
- [crates/qms-api/tests/common/mod.rs:338-380](file://crates/qms-api/tests/common/mod.rs#L338-L380)
- [crates/qms-api/tests/common/mod.rs:99-113](file://crates/qms-api/tests/common/mod.rs#L99-L113)
- [crates/qms-api/tests/idempotency_and_dry_run.rs:124-190](file://crates/qms-api/tests/idempotency_and_dry_run.rs#L124-L190)
- [crates/qms-api/tests/outbox_worker.rs:330-430](file://crates/qms-api/tests/outbox_worker.rs#L330-L430)
- [crates/qms-api/tests/concurrency.rs:150-200](file://crates/qms-api/tests/concurrency.rs#L150-L200)

## 结论

这套集成测试体系以 `tests/common/mod.rs` 为中心，用“真实 PostgreSQL + 独立数据库”的方式覆盖了 OMNI-QMS 的关键质量属性：

- **幂等键**：以租户 + source event scope 为作用域，同键同载荷静默 replay、同键不同载荷 409 并告警、dry-run 不消耗键；
- **Outbox 投递**：最多 5 次有界重试、失败留 `last_error` 与 `next_attempt_at`、超时与不可达都被记录为非静默失败、死信只能人工重放；
- **Worker**：claim 租约、过期抢占、租户隔离、只投递自身 tenant 消息，且成功投递不会反向改持货状态；
- **Golden Loop**：A—F 六步全覆盖，每条测量都有确定断言，并且显式声明不替代客户的真实数据验收；
- **并发**：冻结/发货 receipt 的 race 被真实 8 路并发任务验证，保证 verified 不会被降级。

### 运行方式

在仓库根目录执行：

```powershell
cargo test -p qms-api --test <name>
```

其中 `<name>` 为 `tests/` 下的文件名（不含 `.rs`），例如 `idempotency_and_dry_run`、`outbox_delivery`、`outbox_worker`、`golden_loop`、`concurrency`。若要运行全部集成测试，可使用 `cargo test -p qms-api --test '*'`。

**并发注意事项：**
- 每个用例调用 `create_app()` 都会分配一个唯一的 `qms_it_<uuid>` 数据库，因此用例之间不会因同名数据库而互相干扰；
- `ensure_roles()` 通过 `pg_advisory_xact_lock(hashtext('qms_app_role'))` 串行化建角色，避免 `pg_authid` 唯一索引 race；
- 若需要让 Worker 用例更快通过，可以在 CI 环境把 `QMS_OUTBOX_POLL_MS` 调小，或使用 `QMS_OUTBOX_ONCE=1` 让 Worker 单次退出而非常驻轮询；
- 所有用例末尾都调用 `cleanup()` 以 `WITH (FORCE)` 删库，请确保 `QMS_TEST_ADMIN_URL` 指向的超户权限足够，否则会看到 drop 失败进而阻塞整个测试套件。

**Section sources**
- [crates/qms-api/tests/common/mod.rs:99-133](file://crates/qms-api/tests/common/mod.rs#L99-L133)
- [crates/qms-api/tests/common/mod.rs:135-200](file://crates/qms-api/tests/common/mod.rs#L135-L200)
- [crates/qms-api/src/bin/qms-outbox-worker.rs:60-100](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L60-L100)
- [crates/qms-api/Cargo.toml:1-44](file://crates/qms-api/Cargo.toml#L1-L44)