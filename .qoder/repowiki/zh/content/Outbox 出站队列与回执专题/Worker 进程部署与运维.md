# Worker 进程部署与运维

<cite>
**本文引用的文件**
- [Cargo.toml](file://crates/qms-api/Cargo.toml)
- [qms-outbox-worker.rs](file://crates/qms-api/src/bin/qms-outbox-worker.rs)
- [outbox_worker.rs](file://crates/qms-api/src/outbox_worker.rs)
- [outbox_worker.rs](file://crates/qms-kernel/src/outbox_worker.rs)
- [outbox.rs](file://crates/qms-kernel/src/outbox.rs)
- [command.rs](file://crates/qms-kernel/src/command.rs)
- [routes_outbox.rs](file://crates/qms-api/src/routes/outbox.rs)
- [platform.rs](file://crates/qms-api/src/routes/platform.rs)
- [20261205000004_outbox_delivery.sql](file://migrations/20261205000004_outbox_delivery.sql)
- [20261205000007_outbox_worker.sql](file://migrations/20261205000007_outbox_worker.sql)
</cite>

## 目录

1. [概述](#概述)
2. [构建产物与三种运行形态](#构建产物与三种运行形态)
3. [Worker 独立进程的架构意义](#worker-独立进程的架构意义)
4. [环境变量与配置校验](#环境变量与配置校验)
5. [启动流程与控制流](#启动流程与控制流)
6. [消息领取、投递与状态转换](#消息领取投递与状态转换)
7. [数据库模型与多副本保护](#数据库模型与多副本保护)
8. [生产环境运行样例](#生产环境运行样例)
9. [健康检查与指标建议](#健康检查与指标建议)
10. [告警规则](#告警规则)
11. [优雅停机策略](#优雅停机策略)
12. [常见部署问题与排查清单](#常见部署问题与排查清单)
13. [结论](#结论)

## 概述

`qms-outbox-worker` 是 OMNI-QMS 的出表异步投递进程。它的职责是从当前租户的 `outbox_messages` 中领取处于待投递状态的命令，通过源系统的业务接口把控制命令写回源系统，再把结果记录到审计链和消息状态机。

它不是 HTTP 服务，也没有公开的 Web API：它直接读取应用角色所连数据库中的 `outbox_messages` 表，再向外发起纯明文 HTTP POST。这种设计让“平台是否可用”与“是否能投递源系统控制命令”互相解耦，也避免业务请求因为外部源系统慢、不可用而被阻塞。

## 构建产物与三种运行形态

在 `crates/qms-api/Cargo.toml` 中，同一个 `qms-api` crate 同时注册了三个二进制目标：一个是主 API 进程 `qms-api`，一个是管理入口 `qms-admin`，第三个是本文关注的 `qms-outbox-worker`。三者的区别只在于二进制入口不同，它们复用同一套库模块，例如 Outbox 工作逻辑集中在 `crates/qms-api/src/outbox_worker.rs`。

| 二进制名称 | Cargo 路径 | 主要用途 |
|---|---|---|
| `qms-api` | `src/main.rs` | Axum HTTP 路由、权限、RLS 会话、事务与审计写入 |
| `qms-admin` | `src/bin/qms-admin.rs` | 面向运维/管理员的管理型命令行入口 |
| `qms-outbox-worker` | `src/bin/qms-outbox-worker.rs` | 持续运行的 Outbox 投递进程 |

由于三者属于同一个 crate，发布工件通常以仓库级 manifest 统一处理；真正决定行为的是调用哪个二进制以及传入哪些环境变量。这一点在理解部署时很重要：**同一个编译单元可以产出 API 进程，也可以产出 Worker 进程**。

**本节来源**
- [Cargo.toml:1-44](file://crates/qms-api/Cargo.toml#L1-L44)
- [qms-outbox-worker.rs:1-12](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L1-L12)

## Worker 独立进程的架构意义

### 与 qms-api 分离的原因

Outbox 投递必须访问两个网络面：数据库和业务端点。如果投递逻辑放在请求响应线程内，源系统不可用就会拖慢用户请求，并且连接池、超时、重试和失败补偿会污染 API 层的语义。

Worker 作为独立进程后，`qms-api` 只负责：

1. 在事务里持久化 `cloudevent` 及初始状态；
2. 通过 row-level security 保证租户隔离；
3. 提供 `/api/v1/outbox` 查看、手动重放与审计查询能力。

真正的网络连接和幂等键只在 Worker 侧使用。`run_forever` 是一个事件循环：没有可领消息就睡眠 `QMS_OUTBOX_POLL_MS`，有消息就进入 `run_once` 批量领取并投递。

```mermaid
graph TB
    A["qms-api 业务进程"] --> B["事务写入<br/>outbox_messages"]
    B --> C["PostgreSQL<br/>行级安全租户隔离"]
    D["qms-outbox-worker"] --> C
    D --> E["源系统业务接口"]
    D --> F["审计链<br/>OUTBOX_DELIVERY_ATTEMPT"]
    E -. "HTTP 1.1 POST<br/>不允许直写源库" .-> D
    C -. "PENDING<br/>CLAIMED<br/>PUBLISHED<br/>DEAD_LETTER<br/>EXPIRED" .-> D
```

**图表来源**
- [qms-outbox-worker.rs:1-12](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L1-L12)
- [outbox_worker.rs:1-25](file://crates/qms-api/src/outbox_worker.rs#L1-L25)
- [platform.rs:30-66](file://crates/qms-api/src/routes/platform.rs#L30-L66)

### 水平多副本与不重复投递

多个 Worker 可以同时指向同一个数据库，但同一时刻每条 PENDING 消息最多被一个进程拥有：

- 选择候选时使用 `FOR UPDATE SKIP LOCKED` 在同一批内做排他性挑选；
- 领取后立即更新 `claimed_by`、`claimed_at`、`claim_expires_at`；
- 租约过期后另一份 Worker 仍可重新领取；
- 释放时机在 `record_outcome` 中统一完成，不依赖显式释放接口。

因此水平扩展时，租户维度由 `QMS_OUTBOX_TENANT_ID` 控制，而消息维度由数据库锁和租约保护。租户 ID 不匹配的消息会被 RLS 或 SQL 条件自动排除，不需要应用层实现复杂的分片。

**本节来源**
- [outbox_worker.rs:1-25](file://crates/qms-api/src/outbox_worker.rs#L1-L25)
- [outbox_worker.rs:212-305](file://crates/qms-api/src/outbox_worker.rs#L212-L305)
- [outbox.rs:1-31](file://crates/qms-kernel/src/outbox.rs#L1-L31)

## 环境变量与配置校验

### 必需变量

| 变量 | 是否必需 | 类型与格式 | 校验行为 |
|---|---|---|---|
| `QMS_DATABASE_URL` | 必需 | 应用角色连接字符串 | 未设置或非空检测失败时打印信息并以退出码 2 停止 |
| `QMS_OUTBOX_TENANT_ID` | 必需 | UUID | 解析失败时抛出 `WorkerError::Config("QMS_OUTBOX_TENANT_ID must be a tenant uuid")` |
| `QMS_OUTBOX_ENDPOINTS` | 必需 | `SYSTEM=url;SYSTEM=url` | 缺少分隔符、缺少 `=`、所有分段为空或全部 URL 无效时抛出 `WorkerError::Config` |

`QMS_OUTBOX_ENDPOINTS` 允许每个 `url` 带路径和查询串，例如 `WMS=http://127.0.0.1:9001/api/v1/commands;ERP=https://...`。注意最终生效的 `base_url` 只保留主机和端口；路径和查询部分被单独提取成 `path`。

### 可选变量

| 变量 | 默认值 | 作用 |
|---|---|---|
| `QMS_OUTBOX_WORKER_ID` | `qms-outbox-worker` | 写入 `claimed_by`，便于识别是哪一份进程持有租约 |
| `QMS_OUTBOX_LEASE_SECONDS` | 60 | 租约存活秒数；由内核函数约束为至少 1 |
| `QMS_OUTBOX_TIMEOUT_MS` | 10000 | 一次完整投递尝试的上限；转换为 `Duration` 前强制至少 1 毫秒 |
| `QMS_OUTBOX_BATCH_SIZE` | 10 | 单次 `run_once` 最多领取并投递的消息数；最小值为 1 |
| `QMS_OUTBOX_POLL_MS` | 1000 | 没有可投递消息时的轮询间隔；解析失败或被设为小于 50 毫秒时会取 50 毫秒 |
| `QMS_OUTBOX_ONCE` | 未设置 | 值为 `1` 时执行一次轮询并立刻退出，适合定时任务 |

### 配置项的结构关系

```mermaid
classDiagram
    class WorkerConfig {
        +Uuid tenant_id
        +String worker_id
        +BTreeMap~String, Endpoint~ endpoints
        +i64 lease_seconds
        +Duration request_timeout
        +i64 batch_size
        +from_env() Result
        +systems() Vec~String~
    }

    class Endpoint {
        +String base_url
        +String path
        +Option~String~ token
        +new(base_url, path) Self
        +with_token(token) Self
        +from_url(raw) Result
    }

    WorkerConfig --> Endpoint : "tenant 下的可用目标"
```

**图表来源**
- [outbox_worker.rs:31-105](file://crates/qms-api/src/outbox_worker.rs#L31-L105)
- [outbox_worker.rs:107-199](file://crates/qms-api/src/outbox_worker.rs#L107-L199)

### Endpoint 校验规则

`Endpoint::from_url` 依次进行以下检查：

1. 先调用 `assert_business_api_channel` 拒绝任何可能被解释为直写源数据库的通道；
2. 解析完整 URL；
3. 要求 scheme 必须是 `http`；
4. 要求存在 host；
5. 把 port 解析出来，缺失时使用 80；
6. 把路径和查询串保存到 `path`，`base_url` 仅保留 `http://host:port`。

任一环节失败都会包装为 `WorkerError::Config`，错误消息包含原始值，方便在日志中还原运维人员输入的 `QMS_OUTBOX_ENDPOINTS`。

| 错误场景 | 典型提示信息含义 |
|---|---|
| `assert_business_api_channel` 失败 | “不允许直写源库”，应改为源系统业务接口地址 |
| URL 无法解析 | 提示 “invalid endpoint url”，需要补全协议、主机或引号 |
| scheme 不是 `http` | 提示该 Worker 只支持明文 http |
| host 缺失 | 提示 “endpoint ... has no host” |

**本节来源**
- [qms-outbox-worker.rs:14-33](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L14-L33)
- [outbox_worker.rs:31-105](file://crates/qms-api/src/outbox_worker.rs#L31-L105)
- [outbox_worker.rs:130-199](file://crates/qms-api/src/outbox_worker.rs#L130-L199)
- [command.rs:180-220](file://crates/qms-kernel/src/command.rs#L180-L220)

## 启动流程与控制流

### main 的控制流

`main` 的健壮性主要体现在三处：

1. 配置解析失败立即打印错误并以非零码退出；
2. `QMS_DATABASE_URL` 未提供时同样快速失败；
3. 连接失败不会留下后台任务。

成功获取配置与连接池后，进程打印 worker id、租户 id 和已配置的系统列表。若设置了 `QMS_OUTBOX_ONCE=1`，则调用 `run_once`，打印 claimed、delivered、failed、dead-lettered 四项统计后关闭连接并退出。否则进入 `tokio::select!`：正常循环结束或收到 Ctrl+C 都会走到统一的关闭分支。

```mermaid
flowchart TD
    Start(["进程启动"]) --> LoadConfig["解析 WorkerConfig::from_env"]
    LoadConfig --> ConfigOK{"配置有效？"}
    ConfigOK -->|否| ExitCode2["输出配置错误<br/>返回退出码 2"]
    ConfigOK -->|是| LoadDb["读取 QMS_DATABASE_URL"]
    LoadDb --> DbOK{"URL 有效？"}
    DbOK -->|否| ExitCode2b["输出必填参数缺失<br/>返回退出码 2"]
    DbOK -->|是| Connect["建立 PgPool 最大连接数为 4"]
    Connect --> ConnectOK{"连接成功？"}
    ConnectOK -->|否| ExitFail["输出连接错误<br/>返回失败码"]
    ConnectOK -->|是| OnceCheck{"QMS_OUTBOX_ONCE 是否为 1？"}
    OnceCheck -->|是| RunOnce["运行 run_once 并打印统计"]
    OnceCheck -->|否| Loop["运行 run_forever"]
    RunOnce --> Stop(["关闭连接并退出"])
    Loop --> Stop
```

**图表来源**
- [qms-outbox-worker.rs:21-100](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L21-L100)
- [outbox_worker.rs:358-410](file://crates/qms-api/src/outbox_worker.rs#L358-L410)

### 关键常量与策略

内核中的 `DEFAULT_LEASE_SECONDS` 是 60 秒，`MAX_BACKOFF_SECONDS` 是 300 秒。`backoff_seconds` 使用位运算得到形如 1、2、4、8……的指数退避，但被钳制在 0 到 16 次尝试之间，并且不能超过 300 秒。`is_claimable` 要求消息仍处于 `Pending`、没有活跃租约或租约已过期，并且下次尝试时间已到。

这些常量决定了 Worker 的行为边界：

- 租约过短可能导致多次 Worker 频繁竞争同一消息；
- 租约过长会让崩溃 Worker 的消息长时间无人处理；
- 最大退避上限防止失败消息形成高频重试风暴。

**本节来源**
- [outbox_worker.rs:25-58](file://crates/qms-kernel/src/outbox_worker.rs#L25-L58)
- [qms-outbox-worker.rs:79-100](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L79-L100)

## 消息领取、投递与状态转换

### 单条消息生命周期

一条 Outbox 消息经历五个状态：

| 状态 | 含义 | 是否会被自动重新投递 |
|---|---|---|
| `PENDING` | 等待领取或等待下一次尝试 | 是 |
| `PUBLISHED` | 已通过业务接口投递 | 否 |
| `DEAD_LETTER` | 达到最大尝试次数，需人工干预 | 否，只能通过重放恢复 |
| `EXPIRED` | 命令已超过截止时间 | 否，应下发新命令 |

默认的 `DEFAULT_MAX_ATTEMPTS` 是 5。`record_attempt` 会根据当前状态、尝试次数和交付结果决定下一步状态。已发布的消息再次尝试会返回 `AlreadyDelivered`；死信消息不会被自动重试；已经过期的消息会返回 `Expired`；`max_attempts` 小于 1 则返回 `InvalidMaxAttempts`。

### 一次 claim → deliver → record 的流程

```mermaid
sequenceDiagram
    participant Main as "main"
    participant Worker as "run_once"
    participant DB as "PostgreSQL outbox_messages"
    participant Net as "源系统 HTTP 端点"
    participant Audit as "审计链"

    Main->>Worker: 传入 pool 与 config
    loop 直至达到 batch_size
        Worker->>DB: SELECT ... FOR UPDATE SKIP LOCKED
        DB-->>Worker: 无更多可领取消息
        Worker->>DB: UPDATE claimed_by / claim_expires_at
        Worker->>Net: POST cloudevent
        alt 响应 2xx
            Worker->>DB: 置为 PUBLISHED
        else 非 2xx 或网络异常
            Worker->>DB: attempts+1 并在必要时设 next_attempt_at
            DB->>Audit: OUTBOX_DELIVERY_ATTEMPT
        end
    end
    Worker-->>Main: DeliveryReport
```

**图表来源**
- [outbox_worker.rs:212-305](file://crates/qms-api/src/outbox_worker.rs#L212-L305)
- [outbox_worker.rs:307-356](file://crates/qms-api/src/outbox_worker.rs#L307-L356)
- [outbox_worker.rs:358-410](file://crates/qms-api/src/outbox_worker.rs#L358-L410)
- [outbox.rs:32-117](file://crates/qms-kernel/src/outbox.rs#L32-L117)

### 投递策略的重要约束

1. **不允许直写源库。** `assert_business_api_channel` 在解析 endpoint 时即完成拦截。这是安全红线，不能绕过。
2. **过期的命令不会发送。** `deliver` 会读取 CloudEvent 中的 `deadline_at`，再通过 `deadline_allows_delivery` 判断；即使网络可达也不代表应当继续执行业务动作。
3. **非 2xx 一律视为失败。** 只有 2xx 才标记为 `DELIVERED`；其余 HTTP 状态和连接、超时、读响应异常都写入 last_error 并可继续退避。
4. **ID 去重由客户端配合。** 请求头会携带 `Idempotency-Key`，优先取 `command_id`，其次取 CloudEvent 的 `id`。Worker 不会自行维护本地缓存。
5. **TLS 不是 Worker 的责任。** `Endpoint::from_url` 只接受 `http`，实际 TLS 应由 egress 代理承担。

**本节来源**
- [outbox_worker.rs:48-105](file://crates/qms-api/src/outbox_worker.rs#L48-L105)
- [outbox_worker.rs:307-356](file://crates/qms-api/src/outbox_worker.rs#L307-L356)
- [outbox.rs:74-117](file://crates/qms-kernel/src/outbox.rs#L74-L117)
- [command.rs:150-180](file://crates/qms-kernel/src/command.rs#L150-L180)

## 数据库模型与多副本保护

### 列迁移结构

`20261205000004_outbox_delivery.sql` 增加 `last_error` 与 `dead_lettered_at`，用于记录最后错误和到达死信的时间戳，使失败不再被无限重试掩盖。

`20261205000007_outbox_worker.sql` 增加四列：`claimed_by`、`claimed_at`、`claim_expires_at`、`next_attempt_at`，并为 PENDING 消息创建谓词索引。这个索引只包含尚未投递完成的行，使大量已完成消息不影响选取延迟消息的效率。

| 字段 | 用途 |
|---|---|
| `id` | 消息唯一标识 |
| `tenant_id` | 租户隔离键 |
| `status` | `PENDING`、`PUBLISHED`、`DEAD_LETTER`、`EXPIRED` |
| `attempts` | 已尝试次数 |
| `cloudevent` | 待投递负载 |
| `created_at` | 用于 PENDING 消息内的稳定性排序 |
| `published_at` | 首次成功投递的时间 |
| `last_error` | 最近一次失败的细节 |
| `dead_lettered_at` | 进入死信的时间 |
| `expired_at` | 超过命令截止时间的标志时间 |
| `claimed_by` | 目前持有租约的 worker_id |
| `claimed_at` | 领取时间 |
| `claim_expires_at` | 租约到期时间 |
| `next_attempt_at` | 下一次可重试时间 |

### 索引与并发安全性

`idx_outbox_messages_claimable` 使用 `(tenant_id, created_at)` 且带 `WHERE status = 'PENDING'`。配合 `claim_expires_at IS NULL OR claim_expires_at <= now()` 与 `next_attempt_at IS NULL OR next_attempt_at <= now()` 条件，Worker 能够直接命中 PENDING 且具备领取资格的消息，不需要扫描历史行。

```mermaid
erDiagram
  OUTBOX_MESSAGES {
    uuid id PK
    uuid tenant_id FK
    text status
    integer attempts
    jsonb cloudevent
    timestamp created_at
    timestamp published_at
    text last_error
    timestamp dead_lettered_at
    timestamp expired_at
    text claimed_by
    timestamp claimed_at
    timestamp claim_expires_at
    timestamp next_attempt_at
  }

  TENANT {
    uuid id PK
    string name
  }

  TENANT ||--o{ OUTBOX_MESSAGES : "row level security 过滤"
```

**图表来源**
- [20261205000004_outbox_delivery.sql:1-6](file://migrations/20261205000004_outbox_delivery.sql#L1-L6)
- [20261205000007_outbox_worker.sql:1-15](file://migrations/20261205000007_outbox_worker.sql#L1-L15)
- [routes_outbox.rs:13-56](file://crates/qms-api/src/routes/outbox.rs#L13-L56)

**本节来源**
- [20261205000004_outbox_delivery.sql:1-6](file://migrations/20261205000004_outbox_delivery.sql#L1-L6)
- [20261205000007_outbox_worker.sql:1-15](file://migrations/20261205000007_outbox_worker.sql#L1-L15)
- [outbox_worker.rs:221-245](file://crates/qms-api/src/outbox_worker.rs#L221-L245)

## 生产环境运行样例

下面给出一个最小可用的十进制部署描述。它不代表具体 IP，而是展示必要参数的组合方式。

### 运行前提

1. PostgreSQL 已迁移至包含 `outbox_messages` 及四个 Worker 字段的版本；
2. 数据库连接使用非超级用户的 application role；
3. 租户拥有合法 UUID；
4. 源系统 `WMS` 暴露 HTTP 1.1 JSON 接口，并接受 `Idempotency-Key`；
5. 若启用了 `QMS_OUTBOX_ONCE=1`，则该进程不应常驻，而应交由调度器反复调用。

### 环境变量清单

| 环境变量 | 示例值 | 说明 |
|---|---|---|
| `QMS_DATABASE_URL` | `postgres://qms_app@db.example.com:5432/qms_prod` | 应用角色连接字符串 |
| `QMS_OUTBOX_TENANT_ID` | `a1b2c3d4-e0f1-4a2b-b3c4-d5e6f7a8b9c0` | 本次只服务一个租户 |
| `QMS_OUTBOX_ENDPOINTS` | `WMS=http://wms.example.local:8080/api/v1/commands;ERP=http://erp.example.local:8443/inbound` | 多个目标以分号分隔 |
| `QMS_OUTBOX_WORKER_ID` | `outbox-wms-erp-01` | 便于在 `claimed_by` 中识别 |
| `QMS_OUTBOX_LEASE_SECONDS` | `60` | 租约时长 |
| `QMS_OUTBOX_TIMEOUT_MS` | `8000` | 单次投递上限 |
| `QMS_OUTBOX_BATCH_SIZE` | `10` | 每轮最多投递条数 |
| `QMS_OUTBOX_POLL_MS` | `1000` | 空闲轮询周期 |

如果需要一次性拉取并提交给编排工具，可以加入 `QMS_OUTBOX_ONCE=1`，进程会在完成一个批次的 claimed/delivered/failed/dead-lettered 统计后退出。此时退出码反映该批次是否出现错误，而非是否有待处理消息。

### 常用部署形态

| 形态 | 适用场景 | 注意事项 |
|---|---|---|
| 每租户一个实例 | 强隔离，易于按租户扩缩容 | 每个实例必须有不同 `QMS_OUTBOX_TENANT_ID` |
| 每个区域一组 Worker | 靠近源系统以降低网络延迟 | 同一组共享租户，需保证进程健康巡检 |
| 开发调试 | 使用 `QMS_OUTBOX_ONCE=1` | 不要把它当成常驻 Worker |
| 压测回放 | 重复调用 `QMS_OUTBOX_ONCE=1` | 原消息可能已 `PUBLISHED`，重复提交不会改变状态 |

**本节来源**
- [qms-outbox-worker.rs:35-100](file://crates/qms-api/src/bin/qms-out-box-worker.rs#L35-L100)
- [outbox_worker.rs:130-199](file://crates/qms-api/src/outbox_worker.rs#L130-L199)

## 健康检查与指标建议

### 平台 health 端点的限制

`GET /health` 会执行 `SELECT 1`，将数据库正常映射为 `ok`，失败映射为 `unavailable`，HTTP 状态根据结果在 `200 OK` 和 `503 Service Unavailable` 之间切换。JSON 中包含 `status`、`database`、`service` 和 `env`。

该检查只能证明 HTTP 服务与连接池能查到数据库，不能证明 Worker 正在消费 PENDING 消息。平台健康检查应作为前置条件，而不是 Worker 积压的唯一指标。

### 建议的检查方案

| 检查项 | 查询方向 | 判定阈值建议 | 告警级别 |
|---|---|---|---|
| Worker 存活 | 平台 health | 连续失败两次以上 | Warning |
| 出站 Worker 进程存活 | 操作系统进程监控 | 不存在预期 worker_id | Warning |
| PENDING 积压 | 统计 `status = 'PENDING'` | 超过 N 分钟无减少 | Warning |
| CLAIMED 长期存在 | 检查 `claim_expires_at < now()` 且仍被占用 | 超过租约倍数仍未释放 | Critical |
| DEAD_LETTER 累积 | 统计 `status = 'DEAD_LETTER'` | 新增 > 0 且持续积累 | Critical |
| 无进度消息 | 对比上一次检查时的 PENDING 计数 | N 分钟内不变 | Warning |
| Worker 退出码 | 观测进程退出码 | 非 0 或频繁重启 | Warning |
| 数据库连通性 | 调用 `/health` | unavailable | Critical |

推荐的采集方法是：

1. 平台侧定期调 `GET /health`；
2. 应用侧通过数据库查询统计 `outbox_messages` 各状态数量；
3. 把 `PENDING` 总数、`DEAD_LETTER` 总数、当前最大租约停留时间、最近一小时 failed 次数纳入 Prometheus 或平台监控；
4. 结合审计记录的 `OUTBOX_DELIVERY_ATTEMPT` 观察 Worker 是否仍在写入审计；
5. 在容器环境中同时检查进程状态、CPU 和内存，避免因 OOM 导致进程退出而 Worker 状态仍然显示在线。

**本节来源**
- [platform.rs:30-66](file://crates/qms-api/src/routes/platform.rs#L30-L66)
- [routes_outbox.rs:88-120](file://crates/qms-api/src/routes/outbox.rs#L88-L120)
- [outbox_worker.rs:221-245](file://crates/qms-api/src/outbox_worker.rs#L221-L245)

## 告警规则

### 1. DEAD_LETTER 累积

Dead Letter 表示消息达到了默认 5 次尝试上限。它不会自动恢复，也不会被 Worker 再次尝试。告警应覆盖：

- 新增 dead letter 速率大于 0；
- `DEAD_LETTER` 总数持续上升；
- 单个租户下死亡数量显著高于其他租户。

根因通常是：

1. 源系统业务接口返回非 2xx；
2. 源系统鉴权、网关或证书代理中断；
3. `QMS_OUTBOX_TIMEOUT_MS` 太短，上游短暂拥塞导致超时；
4. 目标 system 未在 `QMS_OUTBOX_ENDPOINTS` 中正确配置，导致 `no endpoint is configured for ...`；
5. 消息本身携带过期 `deadline_at`，从而被当作 `EXPIRED`，应发新命令而不是重投旧命令。

### 2. CLAIM 长期不释放

如果某行的 `claim_expires_at` 远早于当前时间，但 `claimed_by` 仍然存在，很可能说明持有租约的 Worker 进程已崩溃或未被健康检查捕获。

由于释放发生在 `record_outcome` 中，这种情况意味着 Worker 在执行 `record_outcome` 之前崩溃。另一份 Worker 会因为 `lease_deadline` 已过期而重新领取。排障重点是找出为什么 `record_outcome` 没有提交，而不是强行删除 `claimed_by`。

### 3. 长时间 no-progress 消息

若 PENDING 总数在 N 分钟或数十分钟内不变，可能的原因包括：

- 租户下没有可领取消息；
- 所有候选消息的 `target_source_system` 不在 `QMS_OUTBOX_ENDPOINTS` 中；
- 租户下消息都已进入 `PUBLISHED` 或 `DEAD_LETTER`；
- Worker 进程已退出；
- `QMS_OUTBOX_BATCH_SIZE` 或 `QMS_OUTBOX_POLL_MS` 与吞吐需求不匹配；
- 数据库连接耗尽或下游认证失败造成持续失败但没有告警。

**本节来源**
- [outbox.rs:32-117](file://crates/qms-kernel/src/outbox.rs#L32-L117)
- [outbox_worker.rs:307-356](file://crates/qms-api/src/outbox_worker.rs#L307-L356)
- [outbox_worker.rs:221-305](file://crates/qms-api/src/outbox_worker.rs#L221-L305)
- [routes_outbox.rs:88-120](file://crates/qms-api/src/routes/outbox.rs#L88-L120)

## 优雅停机策略

当前 Worker 没有实现 graceful-shutdown hook，也没有主动释放租约的方法。这是有意的工程取舍：

- 领取消息后会立即在事务中写入 `claim_expires_at`，这样即使进程随后崩溃，另一份 Worker 也能在租约过期后接管；
- 释放由 `record_outcome` 在成功提交时清空 `claimed_by`、`claimed_at`、`claim_expires_at`；
- `run_forever` 使用 `tokio::select!` 监听 Ctrl+C，但不强制回收；
- 进程退出时只会调用 `pool.close()` 清理本地连接资源。

因此，**优雅停机的实际语义是“不保证在退出瞬间完成当前消息”**。更准确的保障是：

1. 设置合理 `QMS_OUTBOX_LEASE_SECONDS`，使崩溃 Worker 的消息能在合理时间内被发现；
2. 通过滚动升级，先停掉一个 Worker，确认其残留 claim 被其他 Worker 接管后再继续扩容；
3. 不要对长事务或超大批量操作做硬截断；
4. 在 Kubernetes 中使用 `preStop` 阶段预留比租约更短的缓冲时间，避免 kill 时间刚好落在租约中间；
5. 把 `QMS_OUTBOX_ONCE=1` 作为手工收尾手段：当希望“处理完一批再退出”，应在关停期间改用一次性模式。

从数据一致性角度看，租约过期后的抢占比强制释放更安全：它避免了一个 Worker 误删另一个 Worker 的事务边界，也让数据库成为事实上的所有权仲裁者。

```mermaid
stateDiagram-v2
    [*] --> PENDING
    PENDING --> CLAIMED_BY_ONE_WORKER : "claim_next 更新 claim_expires_at"
    CLAIMED_BY_ONE_WORKER --> PUBLISHED : "HTTP 2xx 且 record_outcome 成功"
    CLAIMED_BY_ONE_WORKER --> PENDING : "失败并按 attempt 设置 next_attempt_at"
    PENDING --> DEAD_LETTER : "尝试次数用完"
    PENDING --> EXPIRED : "deadline 已过"
    PUBLISHED --> [*]
    DEAD_LETTER --> PENDING : "平台手动 replay 重置状态与尝试预算"
    EXPIRED --> PENDING : "重新下发新命令"
```

**图表来源**
- [outbox_worker.rs:212-305](file://crates/qms-api/src/outbox_worker.rs#L212-L305)
- [outbox_worker.rs:307-410](file://crates/qms-api/src/outbox_worker.rs#L307-L410)
- [routes_outbox.rs:121-200](file://crates/qms-api/src/routes/outbox.rs#L121-L200)
- [qms-outbox-worker.rs:79-100](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L79-L100)

**本节来源**
- [qms-outbox-worker.rs:79-100](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L79-L100)
- [outbox_worker.rs:358-410](file://crates/qms-api/src/outbox_worker.rs#L358-L410)

## 常见部署问题与排查清单

### 问题一：TENANT_ID 非法

**现象：** 进程启动后立即退出，错误消息含 `QMS_OUTBOX_TENANT_ID must be a tenant uuid`，退出码为 2。

**检查步骤：**

1. 确认值不是空字符串或空白字符；
2. 确认符合标准 UUID 文本格式；
3. 确认租户在数据库中真实存在；
4. 检查环境变量是否被引号包裹或在 shell 展开时被截断。

### 问题二：ENDPOINTS 缺少分号或包含空值

**现象：** 启动失败，提示 `endpoint ... is not a SYSTEM=url pair` 或 `QMS_OUTBOX_ENDPOINTS listed no endpoint`。

**检查步骤：**

1. 确认每个条目都是 `系统名=url`；
2. 多条之间用英文分号；
3. 不要在末尾多余分号；
4. 检查空格已被 trim；
5. 确保最终至少有一条有效的 endpoint。

### 问题三：url scheme 不是 http

**现象：** 提示 “only plaintext http endpoints are supported by this worker”。

**原因：** Worker 明确禁止直接使用 `https`。它通过裸 TCP 发送 HTTP/1.1 请求并期望平文响应。

**处理方式：** 在源系统前面放置 egress 代理，Worker 配置代理的 `http://...` 地址；或者把 TLS 终止位置移动到集群出口网关。

### 问题四：host 缺失

**现象：** 提示 “endpoint ... has no host”。

**检查步骤：**

1. 确认 URL 中有主机；
2. 不要把整个 `QMS_OUTBOX_ENDPOINTS` 整体当成一个 URL；
3. 检查系统名是否误写成 URL。

### 问题五：租户下无任何 PENDING 消息导致长轮询空转

**现象：** 进程一直运行，CPU 很低，没有任何 delivered。

**分析：** `run_forever` 在 `claim_next` 返回 None 时会睡眠 `QMS_OUTBOX_POLL_MS` 再继续。因此空转本身是正常行为，但需要确认真的没有待投递消息。

**检查步骤：**

1. 确认 `tenant_id` 是否正确；
2. 查询 `status = 'PENDING'` 的数量；
3. 如果 count > 0 却无进展，检查 `target_source_system` 是否在 `QMS_OUTBOX_ENDPOINTS` 中；
4. 检查是否存在大量 `DEAD_LETTER` 或 `EXPIRED` 消息；
5. 检查 Worker 是否真的在运行，还是只是配置文件被忽略；
6. 如果是 `QMS_OUTBOX_ONCE=1`，请确认返回值中的 claimed/delivered/failed/dead-lettered 四项。

### 问题六：source database 被直写被拒

**现象：** 启动时出现 “not a source business API; the platform never writes to a source database”。

**处理：** 这不是连接失败，而是安全策略。把 `QMS_OUTBOX_ENDPOINTS` 的 url 改成源系统的业务接口，而不是连接串、JDBC URL、SSH tunnel、gRPC 或其他数据库协议形式。

### 问题七：源系统返回非 2xx

**现象：** Worker 不断上报 failed 并在退避后重试；达到默认 5 次后消息变为 `DEAD_LETTER`。

**处理：** 检查源系统日志、网关认证、超时策略、请求体结构和 `Idempotency-Key` 策略。必要时先用 `replay` dry-run 验证 payload。

### 通用排障 Checklist

| 序号 | 检查项 | 预期结果 |
|---|---|---|
| 1 | `QMS_OUTBOX_TENANT_ID` 是否为合法 UUID | 启动无 `Config` 错误 |
| 2 | `QMS_DATABASE_URL` 是否已设置 | 进程可建连接 |
| 3 | `QMS_OUTBOX_ENDPOINTS` 是否包含有效 `SYSTEM=url` | 至少一条 endpoint |
| 4 | 每个 endpoint 的 scheme 是否为 http | 无 scheme 报错 |
| 5 | 每个 endpoint 是否含 host | 无 host 报错 |
| 6 | 目标系统是否出现在 endpoint map 中 | 不会出现 `no endpoint is configured` |
| 7 | 租户下是否存在 PENDING 消息 | 按需调整 batch_size 和 poll 间隔 |
| 8 | `PENDING` 数量是否随时间下降 | 若无下降需定位失败原因 |
| 9 | `DEAD_LETTER` 是否持续增长 | 需要人工 replay 或修复上游 |
| 10 | `claim_expires_at` 是否远早于当前时间 | 说明 Worker 崩溃，应有其他 Worker 接管 |
| 11 | 审计中是否仍写入 `OUTBOX_DELIVERY_ATTEMPT` | 证明 Worker 仍在处理事务 |
| 12 | 进程退出码是否稳定 | `QMS_OUTBOX_ONCE=1` 时应区分 success 与 failure |
| 13 | 升级时是否有残留 claim | 依赖 `lease_deadline` 自动交接 |
| 14 | 健康检查是否同时覆盖 process 和 db | `GET /health` 只代表数据库可达 |

**本节来源**
- [outbox_worker.rs:130-199](file://crates/qms-api/src/outbox_worker.rs#L130-L199)
- [outbox_worker.rs:221-356](file://crates/qms-api/src/outbox_worker.rs#L221-L356)
- [qms-outbox-worker.rs:21-100](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L21-L100)
- [routes_outbox.rs:88-200](file://crates/qms-api/src/routes/outbox.rs#L88-L200)

## 结论

`qms-outbox-worker` 的价值在于把 Outbox 投递与业务请求完全解耦，并用数据库级别的租约、退避和死信机制提供幂等、可靠且可观察的异步投递。

在生产部署中，最重要的是三点：

1. **配置要自描述。** `QMS_OUTBOX_TENANT_ID`、`QMS_OUTBOX_ENDPOINTS` 和 `QMS_DATABASE_URL` 的错误信息足够详细，启动失败时可以直接根据错误文本修正变量，不必看源码。
2. **可靠性交给数据库。** 租约过期即可抢占，无需显式释放。这使崩溃恢复天然具备容错能力，也让优雅停机保持简单。
3. **运维指标要覆盖投递链路两端。** `/health` 只能证明服务层和数据库可用；真正衡量 Worker 是否健康的是 `PENDING` 积压、`DEAD_LETTER` 增长、CLAIM 长期不释放和长时间 no-progress。

部署时应把 Worker 视为一个普通守护进程，而不是 HTTP 服务。让它通过租户 ID 隔离，通过租约防重，通过审计和死信保留可见性，再通过批量配置和退避上限控制对下游源系统的冲击。