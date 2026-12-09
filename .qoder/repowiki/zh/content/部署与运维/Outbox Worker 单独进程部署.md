# Outbox Worker 单独进程部署

<cite>
**本文档引用的文件**   
- [qms-outbox-worker.rs](file://crates/qms-api/src/bin/qms-outbox-worker.rs)
- [outbox_worker.rs](file://crates/qms-api/src/outbox_worker.rs)
- [kernel outbox_worker.rs](file://crates/qms-kernel/src/outbox_worker.rs)
- [outbox 路由](file://crates/qms-api/src/routes/outbox.rs)
- [outbox worker 表迁移](file://migrations/20261205000007_outbox_worker.sql)
- [出队投递 E2E 用例](file://apps/web/e2e/outbox-delivery.spec.ts)
- [Outbox Worker E2E 用例](file://apps/web/e2e/outbox-worker.spec.ts)
</cite>

## 目录

1. [文档目的与定位](#文档目的与定位)
2. [二进制用途与运行假设](#二进制用途与运行假设)
3. [环境变量速览](#环境变量速览)
4. [WorkerConfig 与环境解析](#workerconfig-与环境解析)
5. [URL scheme 校验与安全边界](#url-scheme-校验与安全边界)
6. [启动流程与控制流](#启动流程与控制流)
7. [租约、批处理与重试策略](#租约批处理与重试策略)
8. [典型部署形态](#典型部署形态)
9. [排障要点](#排障要点)
10. [审计链与“已投递 ≠ 已生效”](#审计链与已投递--已生效)
11. [监控建议](#监控建议)
12. [结论](#结论)

## 文档目的与定位

`qms-outbox-worker` 是 QMS 平台中负责把控制命令从数据库出队、经源系统业务 API 写回并记录投递结果的长期运行进程。它不应被视为一次性脚本，而应作为由容器编排或宿主进程管理器维护的常驻工作进程。

该进程的部署文档重点回答三个问题：

| 问题 | 实际行为 |
|---|---|
| 为什么需要独立进程？ | 投递操作必须长时间、受控且可观察；失败后通过持久检查点恢复，而不是让主服务器承担投递循环。 |
| 为什么明文 `http://` 是唯一接受的端点协议？ | 此 worker 未引入出站 TLS 客户端依赖，TLS 需在出站代理处终止；`https://` 会被显式拒绝，避免静默降级。 |
| 为什么消息出队不等于已经生效？ | 投递成功只表示源系统接受请求；业务隔离状态仍为待确认，直到收到后续回执并通过审计验证。 |

本文不重复解释完整平台架构，仅聚焦 worker 的二进制入口、配置模型、网络输出、数据库检查点以及运维排障路径。

## 二进制用途与运行假设

### 入口职责

`qms-outbox-worker` 主程序负责三件事：读取环境、建立数据库连接池、选择单次批处理或永久轮询模式。

```mermaid
flowchart TD
    Start["qms-outbox-worker 启动"] --> ParseEnv["解析 WorkerConfig"]
    ParseEnv --> ConfigOk{"解析成功？"}
    ConfigOk -->|"否"| ExitCode2a["打印错误并退出码 2"]
    ConfigOk -->|"是"| CheckDbUrl["校验 QMS_DATABASE_URL"]
    CheckDbUrl --> DbOk{"非空？"}
    DbOk -->|"否"| ExitCode2b["打印错误并退出码 2"]
    DbOk -->|"是"| Pool["构建 PgPool<br/>最大连接数 4"]
    Pool --> ConnectOk{"连接成功？"}
    ConnectOk -->|"否"| ExitFailure["打印错误并退出码失败"]
    ConnectOk -->|"是"| PrintBanner["打印 worker_id、tenant_id、目标系统"]
    PrintBanner --> OnceCheck{"QMS_OUTBOX_ONCE=1？"}
    OnceCheck -->|"是"| RunOnce["run_once 单次批处理"]
    RunOnce --> ReportOnce["打印 claimed/delivered/failed/dead-lettered"]
    ReportOnce --> CloseOnce["关闭连接池并退出"]
    OnceCheck -->|"否"| Forever["run_forever + ctrl_c 等待停止信号"]
    Forever --> SignalOrDone{"完成或被 Ctrl+C 中断"}
    SignalOrDone --> CloseForever["关闭连接池并计算退出码"]
```

**图表来源** 

- [qms-outbox-worker.rs:22-100](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L22-L100)
- [outbox_worker.rs:387-602](file://crates/qms-api/src/outbox_worker.rs#L387-L602)

### 二进制关键实现特征

| 阶段 | 代码位置 | 行为 |
|---|---|---|
| 解析配置 | [qms-outbox-worker.rs:25-32](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L25-L32) | `WorkerConfig::from_env` 失败时直接以退出码 `2` 结束。 |
| 校验数据库 URL | [qms-outbox-worker.rs:34-42](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L34-L42) | 环境变量为空或全空白时返回退出码 `2`。 |
| 连接池 | [qms-outbox-worker.rs:44-57](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L44-L57) | 固定 `max_connections(4)`；连接失败返回 `ExitCode::FAILURE`。 |
| 日志横幅 | [qms-outbox-worker.rs:59-63](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L59-L63) | 输出 worker 标识、租户和可交付的系统集合。 |
| 单次模式 | [qms-outbox-worker.rs:65-86](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L65-L86) | 执行一次批处理后打印统计并立即关闭连接池。 |
| 常驻模式 | [qms-outbox-worker.rs:88-100](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L88-L100) | 使用 `tokio::signal::ctrl_c()` 优雅停止，最终统一关闭连接池。 |

**章节来源** 

- [qms-outbox-worker.rs:1-100](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L1-L100)

## 环境变量速览

| 变量 | 是否必需 | 默认值 | 说明 |
|---|---:|---:|---|
| `QMS_DATABASE_URL` | 是 | 无 | 应用角色连接字符串；为空时退出码 2。 |
| `QMS_OUTBOX_TENANT_ID` | 是 | 无 | 租户 UUID，解析失败时报错。 |
| `QMS_OUTBOX_ENDPOINTS` | 是 | 无 | `SYSTEM=url` 配对，按分号分隔。 |
| `QMS_OUTBOX_WORKER_ID` | 否 | `qms-outbox-worker` | 认领标识，便于区分不同进程。 |
| `QMS_OUTBOX_LEASE_SECONDS` | 否 | `DEFAULT_LEASE_SECONDS`，即 60 | 租约保护时长。 |
| `QMS_OUTBOX_TIMEOUT_MS` | 否 | 10000 | 整次投递的连接、发送与响应超时。 |
| `QMS_OUTBOX_BATCH_SIZE` | 否 | 10 | 一次轮询最多认领的消息数。 |
| `QMS_OUTBOX_POLL_MS` | 否 | 1000 | 无可用消息时的轮询间隔，不低于 50 毫秒。 |
| `QMS_OUTBOX_ONCE` | 否 | 关闭 | 设为 `1` 后执行一轮批处理并退出。 |

注意：`QMS_OUTBOX_ONCE=1` 用于健康检查、迁移后验证或测试报告；生产常驻部署不要依赖它作为唯一生命周期机制。

**章节来源** 

- [outbox_worker.rs:93-190](file://crates/qms-api/src/outbox_worker.rs#L93-L190)
- [qms-outbox-worker.rs:22-100](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L22-L100)

## WorkerConfig 与环境解析

`WorkerConfig` 是 worker 的全部运行时上下文：租户、进程标识、系统到端点的映射、租约长度、请求超时和批量上限。

| 字段 | 类型 | 默认值 | 用途 |
|---|---|---:|---|
| `tenant_id` | `Uuid` | 无默认，必填 | 锁定 RLS 范围内的行。 |
| `worker_id` | `String` | `qms-outbox-worker` | 写入 `claimed_by`，用于追踪是谁持有租约。 |
| `endpoints` | `BTreeMap<String, Endpoint>` | 必填且非空 | 源系统名到出站地址的映射。 |
| `lease_seconds` | `i64` | `60` | 一个 worker 独占消息的保护时间。 |
| `request_timeout` | `Duration` | `10s` | 单个 HTTP 投递的整体超时。 |
| `batch_size` | `i64` | `10` | 一次认领上限，最小被归一为 1。 |

`from_env` 的解析顺序非常关键：

1. 读取 `QMS_OUTBOX_TENANT_ID`，用 `Uuid::parse_str` 校验。
2. 读取 `QMS_OUTBOX_ENDPOINTS`，用分号分割。
3. 对每个 `=` 片段做拆分并插入 `BTreeMap`。
4. 如果所有配对都无效，则报错“没有列出任何 endpoint”。
5. 填充可选的 `worker_id`、租约秒数、请求超时与批量大小。

```mermaid
flowchart TD
    FromEnv["WorkerConfig::from_env"] --> Tenant["解析 QMS_OUTBOX_TENANT_ID"]
    Tenant --> TenantValid{"合法 UUID？"}
    TenantValid -->|"否"| TenantError["Config: tenant id 不是合法 UUID"]
    TenantValid -->|"是"| EndpointsRaw["读取 QMS_OUTBOX_ENDPOINTS"]
    EndpointsRaw --> EmptyEndpoints{"存在可用条目？"}
    EmptyEndpoints -->|"否"| EndpointsError["Config: endpoints 缺少 SYSTEM=url"]
    EmptyEndpoints -->|"是"| Split["按分号切分并按等号配对"]
    Split --> ParseEndpoint["Endpoint::from_url 逐个校验"]
    ParseEndpoint --> UrlScheme{"scheme 是否为 http？"}
    UrlScheme -->|"否"| SchemeError["Config: 只支持明文 http"]
    UrlScheme -->|"是"| BTree["插入 BTreeMap<string, Endpoint>"]
    BTree --> Defaults["填充 worker_id、租约、超时与批量"]
    Defaults --> ConfigOk["返回 WorkerConfig"]
```

**图表来源** 

- [outbox_worker.rs:93-190](file://crates/qms-api/src/outbox_worker.rs#L93-L190)
- [outbox_worker.rs:63-102](file://crates/qms-api/src/outbox_worker.rs#L63-L102)

**章节来源** 

- [outbox_worker.rs:93-201](file://crates/qms-api/src/outbox_worker.rs#L93-L201)
- [outbox_worker.rs:9-14](file://crates/qms-kernel/src/outbox_worker.rs#L9-L14)

## URL scheme 校验与安全边界

### Endpoint 数据结构

`Endpoint` 由三部分构成：`base_url`、`path` 和可选的 `token`。

| 字段 | 含义 | 生成方式 |
|---|---|---|
| `base_url` | 仅包含 `http://host:port` | 来自 URL 的主机与端口。 |
| `path` | 含路径和查询串 | 来自 URL 的路径与 query。 |
| `token` | 可选的 bearer token | 调用方构造时使用；URL 本身不带令牌。 |

### `from_url` 校验规则

`Endpoint::from_url` 先调用内核的 `assert_business_api_channel`，确保 URL 不会变成直连源系统数据库的通道，再解析标准 URL。URL 解析失败会转换为 `WorkerError::Config`。

随后强制要求 scheme 为 `http`。若传入 `https://`，会返回如下信息性配置错误：

> only plaintext http endpoints are supported by this worker

主机缺失也会报错，缺省端口为 `80`。

### 为何不接受 `https://`

此 worker 通过 `TcpStream` 手工拼装 `HTTP/1.1` 请求，并明确声明 `Connection: close`。这意味着它不是一个带证书管理、证书校验或服务发现能力的通用 HTTP 客户端。把 TLS 放在出站代理处终止，可以在不向 worker 引入跨平台 TLS 依赖的同时保持内网出口的安全边界。

```mermaid
flowchart TD
    Raw["raw url 参数"] --> Channel["assert_business_api_channel"]
    Channel --> ChannelOk{"允许的业务 API 通道？"}
    ChannelOk -->|"否"| ChannelErr["配置错误"]
    ChannelOk -->|"是"| Parse["url::Url::parse"]
    Parse --> ParseOk{"解析成功？"}
    ParseOk -->|"否"| ParseErr["invalid endpoint url"]
    ParseOk --> Scheme{"scheme 是否为 http？"}
    Scheme -->|"否"| Reject["拒绝 https 或其他协议"]
    Scheme -->|"是"| Host{"存在主机名？"}
    Host -->|"否"| HostErr["endpoint has no host"]
    Host -->|"是"| Build["构造 base_url、path、可选 token"]
```

**图表来源** 

- [outbox_worker.rs:63-102](file://crates/qms-api/src/outbox_worker.rs#L63-L102)

**章节来源** 

- [outbox_worker.rs:31-102](file://crates/qms-api/src/outbox_worker.rs#L31-L102)

## 启动流程与控制流

### 单次批处理路径

当 `QMS_OUTBOX_ONCE=1` 时：

1. 调用 `run_once(&pool, &config)`。
2. 每次成功认领一条消息后尝试投递并记录结果。
3. 返回 `DeliveryReport`，包含 claimed、delivered、failed、dead-lettered。
4. 打印统计值。
5. 调用 `pool.close().await` 释放数据库连接。
6. 成功返回 `ExitCode::SUCCESS`；错误返回 `ExitCode::FAILURE`。

这种方式适合：

- 容器的一次任务化健康检查。
- 数据迁移后的端到端投递演练。
- CI 环境中只验证配置、网络和第一条命令。

### 常驻轮询路径

没有设置 `QMS_OUTBOX_ONCE=1` 时，worker 进入 `run_forever`，并由 `main` 使用 `tokio::select!` 同时监听：

- `run_forever` 的正常完成。
- `tokio::signal::ctrl_c()` 提供的操作系统中断信号。

两种路径结束后都会调用 `pool.close().await`，从而关闭 PostgreSQL 连接。这避免了退出码与实际连接残留不一致的问题。

```mermaid
sequenceDiagram
    participant Runtime as "Tokio 运行时"
    participant Main as "qms-outbox-worker::main"
    participant Config as "WorkerConfig"
    participant Pool as "PgPool"
    participant Worker as "outbox_worker"
    participant Kernel as "Kernel 投递策略"
    participant Audit as "审计链"

    Runtime->>Main: 启动 async main
    Main->>Config: from_env()
    Config-->>Main: WorkerConfig
    Main->>Pool: PgPoolOptions::new().max_connections(4).connect(url)
    Pool-->>Main: PgPool
    Main->>Worker: run_once 或 run_forever
    Worker->>Worker: claim_next
    Worker->>Pool: SELECT FOR UPDATE SKIP LOCKED
    Worker->>Kernel: record_attempt 策略判定
    Kernel-->>Worker: DeliveryState
    Worker->>Audit: append_audit OUTBOX_DELIVERY_ATTEMPT
    Worker->>Pool: UPDATE 状态、尝试次数、下一尝试时间
    Worker-->>Main: DeliveryReport 或继续轮询
    Runtime->>Main: Ctrl+C
    Main->>Pool: pool.close().await
    Main-->>Runtime: ExitCode
```

**图表来源** 

- [qms-outbox-worker.rs:22-100](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L22-L100)
- [outbox_worker.rs:387-602](file://crates/qms-api/src/outbox_worker.rs#L387-L602)

**章节来源** 

- [qms-outbox-worker.rs:22-100](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L22-L100)
- [outbox_worker.rs:387-460](file://crates/qms-api/src/outbox_worker.rs#L387-L460)

## 租约、批处理与重试策略

### 租约保护

worker 不会在内存中保存“正在投递的消息”这种易失锁，而是直接更新 `outbox_messages` 表的租约列：

| 列 | 含义 |
|---|---|
| `claimed_by` | 当前持有租约的 worker_id。 |
| `claimed_at` | 开始持有的时间。 |
| `claim_expires_at` | 租约失效时间。 |
| `next_attempt_at` | 失败后的下次尝试时间。 |

索引 `idx_outbox_messages_claimable` 建立在 `(tenant_id, created_at)` 上，并且只在 `status = 'PENDING'` 时存活，因此按创建时间有序扫描仍然有效。

`is_claimable` 要求：

1. 当前状态为 `Pending`。
2. 不存在仍在生效的租约。
3. 若设置了 `next_attempt_at`，其到期时间必须已经过去。

`DEFAULT_LEASE_SECONDS` 为 `60`。`MAX_BACKOFF_SECONDS` 为 `300`。退避采用有界指数退避，最大幂次限制为 16，并以 `MIN(2^attempts, MAX_BACKOFF_SECONDS)` 的形式表达。

### 认领 SQL 语义

认领使用 `FOR UPDATE SKIP LOCKED LIMIT batch_size`，配合 `target_source_system` 的白名单，可以避免多 worker 抢到同一条消息。认领成功后才提交事务，并把 `claim_expires_at` 设置为当前时间加上 `lease_seconds`。

### 投递结果收敛规则

| 情形 | 处理结果 |
|---|---|
| HTTP 2xx | `Delivered`，写入 `published_at`。 |
| HTTP 非 2xx | `Failed`，写入 `last_error` 与下一次的 `next_attempt_at`。 |
| 连接失败或超时 | `Failed`，同样计入尝试次数。 |
| 超过截止时间 | `Expired`，不再自动投递。 |
| 达到最大尝试次数 | `DeadLetter`，禁止再次自动重试。 |
| 人工重放 | 重置状态为 `PENDING`，并给出一轮新的尝试预算。 |

`record_outcome` 会先通过 `record_attempt` 计算新状态，再写出 `status`、`attempts`、`last_error`、`published_at`、`dead_lettered_at`、`expired_at`、租约清理列和 `next_attempt_at`。

```mermaid
stateDiagram-v2
    [*] --> Pending
    Pending --> Pending : "失败并进入退避"
    Pending --> Published : "HTTP 2xx"
    Pending --> Expired : "超出截止时间"
    Pending --> DeadLetter : "尝试次数耗尽"
    DeadLetter --> Pending : "人工重放"
    Published --> [*] : "不可再投递"
    Expired --> [*] : "需签发新指令"
    DeadLetter --> [*] : "需人工干预"
```

**图表来源** 

- [outbox_worker.rs:303-386](file://crates/qms-api/src/outbox_worker.rs#L303-L386)
- [kernel outbox_worker.rs:14-57](file://crates/qms-kernel/src/outbox_worker.rs#L14-L57)

**章节来源** 

- [outbox_worker.rs:303-386](file://crates/qms-api/src/outbox_worker.rs#L303-L386)
- [kernel outbox_worker.rs:1-58](file://crates/qms-kernel/src/outbox_worker.rs#L1-L58)
- [outbox 表迁移:1-15](file://migrations/20261205000007_outbox_worker.sql#L1-L15)

## 典型部署形态

### 单实例部署

适用于只有一个租户或少量租户的场景。此时只需保证：

- 一个 `QMS_OUTBOX_TENANT_ID`。
- 一个系统的 `QMS_OUTBOX_ENDPOINTS`。
- 宿主机或容器安全组允许访问对应 `http://host:port`。

优点是最小化租户隔离复杂度，缺点是故障面集中在单个进程和数据库连接池。

### 多 worker 加 RLS 租户隔离

多 worker 部署时应遵循三条约束：

1. 同一 RLS 租户下的多条命令可以由多个 worker 并发抢占。
2. 不同租户必须通过各自的 `QMS_OUTBOX_TENANT_ID` 绑定不同的应用角色或行级安全策略。
3. 相同租户内多个 worker 必须通过不同的 `QMS_OUTBOX_WORKER_ID` 避免日志混淆。

由于认领 SQL 已使用 `tenant_id = $1` 和 `SKIP LOCKED`，多 worker 不会互相覆盖。`claimed_by` 中的 `worker_id` 是排查“哪个进程占着哪条消息”的第一手依据。

### 容器化编排

容器部署建议：

| 关注点 | 建议 |
|---|---|
| 生命周期 | 使用具备优雅停止能力的编排器，例如向容器发送 `SIGINT` 或 `SIGTERM`，使 `tokio::signal::ctrl_c()` 分支触发。 |
| 健康检查 | 对单次任务化健康检查使用 `QMS_OUTBOX_ONCE=1`，成功意味着配置、连接和目标端点可达。 |
| 资源限制 | `max_connections(4)` 意味着 worker 不应无限扩容；横向扩展数量应按源系统吞吐能力和数据库压力评估。 |
| 日志落盘 | 标准输出应接入集中日志；`OUTBOX_DELIVERY_ATTEMPT` 也持久到审计链。 |
| 失败重启 | 退出码 2 表示配置错误，应避免自动重启导致不断崩溃重启；退出码失败更适合重试。 |
| 端点变更 | 端点变更后重新加载进程即可，无需停写业务接口。 |

## 排障要点

### `QMS_OUTBOX_TENANT_ID` 不是 UUID

错误来自 `Uuid::parse_str`，抛出的是 `WorkerError::Config`，消息为：

> QMS_OUTBOX_TENANT_ID must be a tenant uuid

此时 `main` 没有进入数据库连接阶段，而是以退出码 `2` 退出。

### `ENDPOINTS` 缺失系统或语法错误

可能出现的配置错误包括：

| 原因 | 错误信息 |
|---|---|
| 环境变量缺失 | `QMS_OUTBOX_ENDPOINTS must list SYSTEM=url pairs` |
| 缺少等号 | `endpoint \`...\` is not a SYSTEM=url pair` |
| 所有配对都被跳过 | `QMS_OUTBOX_ENDPOINTS listed no endpoint` |
| URL 无法解析 | `invalid endpoint url ...` |
| scheme 不是 `http` | `only plaintext http endpoints are supported by this worker` |
| 缺少主机名 | `endpoint ... has no host` |
| 被内核识别为非法业务 API 通道 | `WorkerError::Config(platform channel error)` |

排查优先级：先看是否有 `=`；再看 system 是否与 CloudEvent 的 `data.target_source_system` 完全一致；最后看 URL scheme 是否为明文 `http`。

### `QMS_DATABASE_URL` 为空

即使 `WorkerConfig::from_env` 成功，`main` 还会单独检查 `QMS_DATABASE_URL`。空值或全空白字符串都会打印：

> qms-outbox-worker: QMS_DATABASE_URL is required

然后以退出码 `2` 终止。这个两层校验可以区分“worker 配置错误”和“数据库访问配置错误”。

### 源端 endpoint 不可达导致批量堆积

当源系统不可达时，worker 的行为不是无限快速重试，而是：

1. `post_json` 返回连接失败或超时。
2. `deliver` 将结果记为 `Failed`。
3. `record_outcome` 根据 `DEFAULT_MAX_ATTEMPTS` 判断是否进入死信。
4. 如果是待定状态，写入 `next_attempt_at`，使用 `backoff_seconds(attempts)` 计算延迟。
5. `run_once` 继续认领下一条消息；`run_forever` 在没有认领到消息时休眠 `poll_interval`。

这意味着堆积通常由以下因素共同造成：

- 批量上限 `QMS_OUTBOX_BATCH_SIZE` 大于零但目标持续失败。
- 每次失败后仍有指数增长的有效退避窗口。
- 源系统恢复较慢，导致 `next_attempt_at` 连续推后。
- `QMS_OUTBOX_POLL_MS` 过小会造成空轮询放大；但该值被限制到至少 50 毫秒。

#### 一次投递超过 timeout 的处理

`QMS_OUTBOX_TIMEOUT_MS` 控制的是 `post_json` 内部的 `tokio::time::timeout`。如果 TCP 连接或响应读取超时，返回值是 `DeliveryOutcome::Failed`，而不是成功的投递。因此：

- 超时不会被计数为 delivered。
- 超时会占用一次尝试机会。
- 多次超时后会自然进入死信。
- 人工重放才会给出新的重试预算。

`report.claimed` 始终递增；`report.delivered`、`report.failed` 和 `report.dead_lettered` 分别反映实际投递分类。

```mermaid
flowchart TD
    Deliver["deliver"] --> Deadline{"截止时间内？"}
    Deadline -->|"否"| Expired["DeliveryOutcome::Expired"]
    Deadline -->|"是"| HasEndpoint{"已配置 target system？"}
    HasEndpoint -->|"否"| FailNoEndpoint["DeliveryOutcome::Failed"]
    HasEndpoint -->|"是"| Post["post_json 总超时控制"]
    Post --> Ok2xx{"HTTP 2xx？"}
    Ok2xx -->|"是"| Delivered["DeliveryOutcome::Delivered"]
    Ok2xx -->|"否"| NetworkFail["Connect/Write/Read/Timeout"]
    NetworkFail --> Failed["DeliveryOutcome::Failed"]
    Delivered --> Record["record_outcome"]
    Failed --> Record
    Expired --> Record
    Record --> Policy["record_attempt 决策"]
    Policy --> DeadLetter{"达到最大尝试次数？"}
    DeadLetter -->|"是"| Dead["DEAD_LETTER"]
    DeadLetter -->|"否"| Backoff["设置 next_attempt_at"]
    Backoff --> Pending["保持 PENDING"]
```

**图表来源** 

- [outbox_worker.rs:312-386](file://crates/qms-api/src/outbox_worker.rs#L312-L386)
- [outbox_worker.rs:462-602](file://crates/qms-api/src/outbox_worker.rs#L462-L602)

**章节来源** 

- [outbox_worker.rs:93-190](file://crates/qms-api/src/outbox_worker.rs#L93-L190)
- [outbox_worker.rs:303-386](file://crates/qms-api/src/outbox_worker.rs#L303-L386)
- [outbox_worker.rs:462-602](file://crates/qms-api/src/outbox_worker.rs#L462-L602)

### 调试辅助方法

| 场景 | 方法 |
|---|---|
| 验证配置 | 使用 `QMS_OUTBOX_ONCE=1` 观察 claimed/delivered/failed/dead-lettered 计数。 |
| 定位租户范围 | 检查 worker 横幅中的 `tenant_id`。 |
| 判断是否拿到目标系统 | 比较 `QMS_OUTBOX_ENDPOINTS` 的 key 与 CloudEvent 的 `target_source_system`。 |
| 查看最近一次失败原因 | 查看 `last_error` 及审计事件 `OUTBOX_DELIVERY_ATTEMPT` 的 `detail`。 |
| 判断是否已进入死信 | 查看 `status == DEAD_LETTER` 且 `dead_lettered_at` 不为空。 |
| 验证幂等 | 检查源系统是否收到稳定的 `Idempotency-Key`。 |
| 验证优雅停止 | 向进程发送终止信号并确认连接池关闭。 |

`idempotency_key` 优先取 CloudEvent data 中的 `command_id`，回退到 CloudEvent id。这是源系统去重的核心输入。

## 审计链与“已投递 ≠ 已生效”

这是部署者最容易误解的地方，也是本二进制最重要的业务约束。

`deliver` 的成功只表示：

1. 目标 endpoint 返回 2xx。
2. worker 已通过业务 API 发送 JSON body。
3. 投递结果已写入 `OUTBOX_DELIVERY_ATTEMPT` 审计事件。

它不修改隔离操作本身的状态。真正决定业务结果的是后续的 receipt 流程。`outbox_delivered` 与 `outbox_delivery.spec.ts` 中的人工尝试用例进一步确认：

- 首次失败会增加 `attempts`，但状态仍是 `PENDING`。
- 第 5 次失败后进入 `DEAD_LETTER`。
- 再投递死信返回冲突 `OUTBOX_DEAD_LETTERED`。
- 人工重放会把 `attempts` 清零并恢复 `PENDING`。
- 最终投递成功后状态变为 `PUBLISHED`。

因此监控看板应同时显示：

| 指标 | 说明 |
|---|---|
| `claimed` | worker 本轮认领的消息总数。 |
| `delivered` | 源系统返回 2xx 的次数。 |
| `failed` | HTTP 非 2xx、连接失败、超时或目标未配置。 |
| `dead_lettered` | 超出重试预算后进入死信的数量。 |
| `expired` | 超出截止时间但仍被消费的消息数量。 |
| `attempts` | 单条消息的累计尝试次数。 |
| `status` | `PENDING`、`PUBLISHED`、`DEAD_LETTER`、`EXPIRED`。 |
| `last_error` | 最近一次失败详情。 |
| `claimed_by` | 最后占有租约的 worker。 |

**章节来源** 

- [outbox 路由:31-100](file://crates/qms-api/src/routes/outbox.rs#L31-L100)
- [outbox 路由:102-198](file://crates/qms-api/src/routes/outbox.rs#L102-L198)
- [出队投递 E2E 用例:45-143](file://apps/web/e2e/outbox-delivery.spec.ts#L45-L143)
- [Outbox Worker E2E 用例:100-200](file://apps/web/e2e/outbox-worker.spec.ts#L100-L200)

## 监控建议

| 项目 | 建议 |
|---|---|
| 进程状态 | 监控 `qms-outbox-worker` 是否常驻；出现退出码 2 时必须告警。 |
| 端点可达性 | 将 `QMS_OUTBOX_ONCE=1` 纳入健康检查；失败时立刻上报。 |
| 投递成功率 | 观察 delivered 与 failed 的比例，而不是只看 claimed。 |
| 死信率 | 死信持续增长意味着下游恢复不完整或配置不匹配。 |
| 重试堆积 | 观察 `PENDING` 消息的 `created_at` 与 `next_attempt_at`。 |
| 租约滞留 | 若 `claim_expires_at` 明显晚于正常值，可能已有崩溃 worker。 |
| 租户越界 | 确保每个租户对应唯一的 `QMS_OUTBOX_TENANT_ID` 与应用角色。 |
| 退出码 2 | 这类错误不应自动快速重启，否则会导致频繁崩溃循环。 |
| Ctrl+C 停止 | 确认容器编排层能接收进程退出信号，并观测连接池被关闭。 |

**章节来源** 

- [outbox_worker.rs:387-460](file://crates/qms-api/src/outbox_worker.rs#L387-L460)
- [qms-outbox-worker.rs:59-100](file://crates/qms-api/src/bin/qms-outbox-worker.rs#L59-L100)

## 结论

`qms-outbox-worker` 的定位很明确：它是一个受租约保护的异步投递进程，把控制权还给源系统业务 API，并通过持久检查点保证崩溃恢复和单投递唯一性。

部署时应牢记以下五条原则：

1. 把 `QMS_OUTBOX_TENANT_ID` 和 `QMS_OUTBOX_ENDPOINTS` 当作生产必需配置；它们不是可选项。
2. 只接受明文 `http://`；TLS 由出站代理终止。
3. 使用 `QMS_OUTBOX_ONCE=1` 做轻量验证，但不要把它作为生产生命周期。
4. 把“投递成功”和“业务生效”分开监控。
5. 面对不可达源系统时，依靠有限重试、指数退避和死信收敛，而不是扩大并发。

只要正确配置租户、端点和连接串，并保持进程处于受控重启状态下，队列中的待投递命令就不会因为 worker 崩溃而丢失；只要配置合法，失败也能被 `OUTBOX_DELIVERY_ATTEMPT` 审计事件和数据库检查点共同还原。