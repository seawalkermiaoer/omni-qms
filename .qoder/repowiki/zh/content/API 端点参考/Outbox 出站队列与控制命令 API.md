# Outbox 出站队列与控制命令 API

<cite>
**本文档引用的文件**
- [outbox.rs](file://crates/qms-api/src/routes/outbox.rs)
- [outbox_worker.rs](file://crates/qms-api/src/outbox_worker.rs)
- [outbox.rs](file://crates/qms-kernel/src/outbox.rs)
- [command.rs](file://crates/qms-kernel/src/command.rs)
- [outbox_worker.rs](file://crates/qms-kernel/src/outbox_worker.rs)
- [routes/mod.rs](file://crates/qms-api/src/routes/mod.rs)
- [20261205000003_object_records.sql](file://migrations/20261205000003_object_records.sql)
- [20261205000004_outbox_delivery.sql](file://migrations/20261205000004_outbox_delivery.sql)
- [20261205000007_outbox_worker.sql](file://migrations/20261205000007_outbox_worker.sql)
- [20261206000021_control_command_preconditions.sql](file://migrations/20261206000021_control_command_preconditions.sql)
- [20261205000001_platform_core.sql](file://migrations/20261205000001_platform_core.sql)
- [outbox-delivery.spec.ts](file://apps/web/e2e/outbox-delivery.spec.ts)
- [outbox-worker.spec.ts](file://apps/web/e2e/outbox-worker.spec.ts)
- [outbox_worker.rs](file://crates/qms-api/tests/outbox_worker.rs)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细端点与状态分析](#详细端点与状态分析)
6. [出站消息状态机与重试策略](#出站消息状态机与重试策略)
7. [控制命令的预条件驱动机制](#控制命令的预条件驱动机制)
8. [依赖关系分析](#依赖关系分析)
9. [性能与幂等性](#性能与幂等性)
10. [故障排查指南](#故障排查指南)
11. [结论](#结论)

## 引言

Outbox 出站队列负责把「平台已写入、尚未确认」的控制命令持久化保存，直到源系统通过业务接口完成回执。它的语义比简单消息队列更严格：一个命令不能因为重复提交而再次执行，失败次数有上限，耗尽后进入死信队列，只有人工重放才会重新获得投递预算；已送达的命令、已过期命令和已死亡的消息都不能被自动或普通接口继续尝试。

这个机制的关键区分是两条不同阶段：

| 阶段 | 含义 | 可观测字段 |
|---|---|---|
| 发送到 Outbox 并落库 | 平台已完成控制命令校验、幂等键去重和落库，但源系统可能仍未收到 | `id`、`status`、`attempts`、`cloudevent`、`created_at` |
| 实际发出并由源系统回执确认 | 出站 worker 已经通过源系统业务 API 发送请求，并由接收方返回成功状态码 | `published_at`、`PUBLISHED` 状态、`attempts >= 1` |

`GET /api/v1/outbox` 只负责列出当前租户的出站记录；`POST /api/v1/outbox/{id}/replay` 是人工恢复操作；`POST /api/v1/outbox/{id}/delivery-attempt` 是连接器或调用方登记一次投递结果。真正发起 HTTP 网络请求的是独立进程 `qms-outbox-worker`。

## 项目结构

Outbox 相关代码按职责拆分为三层：

- API 路由层位于 `crates/qms-api/src/routes/outbox.rs`，提供三个对外 REST 端点。
- 出站投递内核位于 `crates/qms-kernel/src/outbox.rs`，定义状态枚举、投递结果、错误枚举和 `record_attempt` 决策函数。
- 出站 worker 既有一个运行期实现 `crates/qms-api/src/outbox_worker.rs`，也有共享策略 `crates/qms-kernel/src/outbox_worker.rs`。

数据库层面，`outbox_messages` 表由三条迁移逐步扩展：初始表结构由平台核心迁移提供；`last_error` 与 `dead_lettered_at` 由出站投递迁移引入；`claimed_by`、`claimed_at`、`claim_expires_at`、`next_attempt_at` 与 claimable 索引由出站 worker 迁移引入；`expired_at` 由控制命令预条件迁移引入。

```mermaid
graph TB
    Client["调用方与前端"] --> Api["Axum 路由层<br/>/api/v1/outbox"]
    Api --> Kernel["Outbox 投递策略<br/>DeliveryState 与 record_attempt"]
    Worker["qms-Outbox-Worker 进程"] --> Policy["出站工作策略<br/>租约、退避、目标提取"]
    Worker --> Kernel
    Api --> Db["PostgreSQL<br/>outbox_messages 与 RLS 隔离"]
    Worker --> Db
    Worker --> Source["源系统业务 API<br/>http://host:port/api/v1/commands"]
```

**图表来源**
- [outbox.rs:1-330](file://crates/qms-api/src/routes/outbox.rs#L1-L330)
- [outbox.rs:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)
- [outbox_worker.rs:1-602](file://crates/qms-api/src/outbox_worker.rs#L1-L602)
- [outbox_worker.rs:1-58](file://crates/qms-kernel/src/outbox_worker.rs#L1-L58)
- [routes/mod.rs:1-40](file://crates/qms-api/src/routes/mod.rs#L1-L40)

**章节来源**
- [outbox.rs:1-330](file://crates/qms-api/src/routes/outbox.rs#L1-L330)
- [outbox.rs:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)
- [outbox_worker.rs:1-200](file://crates/qms-api/src/outbox_worker.rs#L1-L200)
- [outbox_worker.rs:1-58](file://crates/qms-kernel/src/outbox_worker.rs#L1-L58)
- [20261205000003_object_records.sql:1-52](file://migrations/20261205000003_object_records.sql#L1-L52)
- [20261205000004_outbox_delivery.sql:1-6](file://migrations/20261205000004_outbox_delivery.sql#L1-L6)
- [20261205000007_outbox_worker.sql:1-15](file://migrations/20261205000007_outbox_worker.sql#L1-L15)
- [20261206000021_control_command_preconditions.sql:1-18](file://migrations/20261206000021_control_command_preconditions.sql#L1-L18)

## 核心组件

### 出站消息状态

出站消息生命周期使用大写蛇形枚举值，共四个取值：

| 枚举取值 | 含义 | 是否会被自动投递 | 典型进入条件 |
|---|---|---:|---|
| `PENDING` | 命令已落库但尚未成功投递 | 是 | 首次创建、失败且未达上限、人工重放 |
| `PUBLISHED` | 已成功发出并被源系统接受 | 否 | 投递结果为成功 |
| `DEAD_LETTER` | 超过最大尝试次数后的死信 | 否 | 第 5 次失败；人工重放会重置为 `PENDING` 并归还投递预算 |
| `EXPIRED` | 在到达 deadline 前未投递 | 否 | 投递时 deadline 已过；该命令不再恢复 |

默认最大尝试次数为 `5`。这个边界意味着前四次失败仍允许后续退避重试，第五次失败后直接转为死信。

**章节来源**
- [outbox.rs:12-37](file://crates/qms-kernel/src/outbox.rs#L12-L37)
- [outbox.rs:85-117](file://crates/qms-kernel/src/outbox.rs#L85-L117)
- [20261206000021_control_command_preconditions.sql:1-18](file://migrations/20261206000021_control_command_preconditions.sql#L1-L18)

### 投递结果与错误

投递结果有三种：

- `DELIVERED`：源系统以小于 300 的状态响应。
- `FAILED`：网络连接、超时或业务失败。
- `EXPIRED`：deadline 已到，不应再投递。

`DeliveryError` 表示投递策略拒绝记录结果的场景：命令已送达、已进入死信、已过期或最大尝试次数小于 1。这些错误最终映射到 409 冲突或 422 不可处理响应。

**章节来源**
- [outbox.rs:39-83](file://crates/qms-kernel/src/outbox.rs#L39-L83)
- [outbox.rs:85-117](file://crates/qms-kernel/src/outbox.rs#L85-L117)

### 请求上下文与授权

REST 路由共用认证请求上下文。每个端点都会从请求中解析身份、租户和可选的委派信息，并通过统一的授权辅助函数检查所需动作。出站列表只要求认证，重放需要 `IssueContainmentCommand` 授权，投递结果登记需要 `AcknowledgeCommand` 授权。

**章节来源**
- [routes/mod.rs:65-100](file://crates/qms-api/src/routes/mod.rs#L65-L100)
- [routes/mod.rs:163-200](file://crates/qms-api/src/routes/mod.rs#L163-L200)
- [outbox.rs:88-110](file://crates/qms-api/src/routes/outbox.rs#L88-L110)
- [outbox.rs:227-242](file://crates/qms-api/src/routes/outbox.rs#L227-L242)

## 架构总览

Outbox 的端到端流程不是纯 Web 请求：控制命令先落库，worker 作为后台进程轮询并持有持久化租约，再通过明文 HTTP 访问源系统业务接口。

```mermaid
sequenceDiagram
    participant Caller as "调用方"
    participant Api as "OUTBOX 路由"
    participant Kernel as "出站内核"
    participant DB as "PostgreSQL"
    participant Worker as "qms-Outbox-Worker"
    participant Source as "源系统业务 API"

    Caller->>Api: "POST /outbox/{id}/delivery-attempt"
    Api->>Kernel: "校验 outcome 并计算新状态"
    Kernel-->>Api: "返回状态与尝试数"
    Api->>DB: "更新 outbox_messages"
    Api-->>Caller: "200 JSON 结果或错误"

    Note over Worker,Source: "后台进程消费同一张表"
    Worker->>DB: "按 tenant_id 拉取 PENDING 消息"
    Worker->>DB: "设置 claimed_by 与租约过期时间"
    Worker->>Source: "POST /api/v1/commands"
    alt "小于 300 的响应"
        Source-->>Worker: "成功"
        Worker->>DB: "标记 PUBLISHED"
    else "网络错误或大于等于 300"
        Source-->>Worker: "失败"
        Worker->>DB: "增加 attempts 并写入 next_attempt_at"
    end
```

**图表来源**
- [outbox.rs:194-330](file://crates/qms-api/src/routes/outbox.rs#L194-L330)
- [outbox.rs:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)
- [outbox_worker.rs:1-602](file://crates/qms-api/src/outbox_worker.rs#L1-L602)
- [outbox_worker.rs:1-58](file://crates/qms-kernel/src/outbox_worker.rs#L1-L58)

## 详细端点与状态分析

### GET /api/v1/outbox

该端点列出当前租户下的出站消息。响应体包含 `items` 数组，每条记录来自 SQL 查询结果。

#### 路径与参数

| 参数 | 位置 | 类型 | 必填 | 说明 |
|---|---|---|---:|---|
| `limit` | 查询字符串 | 整数 | 否 | 返回条数，默认 100，最大 500 |

#### 成功响应

HTTP 状态码：`200`

| 字段 | 类型 | 说明 |
|---|---|---|
| `items` | 对象数组 | 出站消息列表 |
| `items[].id` | 字符串 | 出站消息 UUID |
| `items[].tenant_id` | 字符串 | 租户 UUID |
| `items[].status` | 字符串 | `PENDING`、`PUBLISHED`、`DEAD_LETTER`、`EXPIRED` |
| `items[].attempts` | 整数 | 已有尝试次数 |
| `items[].max_attempts` | 整数 | 固定输出 `5` |
| `items[].cloudevent` | 对象 | CloudEvent 负载 |
| `items[].created_at` | 时间戳 | 落库时间 |
| `items[].published_at` | 时间戳或空 | 首次成功投递时间 |
| `items[].last_error` | 字符串或空 | 最近一次失败详情 |
| `items[].dead_lettered_at` | 时间戳或空 | 进入死信的时间 |
| `items[].expired_at` | 时间戳或空 | deadline 已到达的时间 |
| `items[].claimed_by` | 字符串或空 | 当前持有租约的 worker |
| `items[].claim_expires_at` | 时间戳或空 | 租约截止时间 |
| `items[].next_attempt_at` | 时间戳或空 | 下次因退避可尝试的时间 |

#### 错误响应

| HTTP 状态 | 错误码 | 含义 |
|---|---|---|
| `401` | `UNAUTHENTICATED` | 缺少鉴权 |
| `403` | 资源访问拒绝 | 无对应动作或对象权限 |

#### curl 示例

```shell
curl --request GET \
  --url 'https://qms.example.com/api/v1/outbox?limit=50' \
  --header 'Authorization: Bearer <token>'
```

**章节来源**
- [outbox.rs:111-140](file://crates/qms-api/src/routes/outbox.rs#L111-L140)
- [outbox.rs:14-60](file://crates/qms-api/src/routes/outbox.rs#L14-L60)
- [routes/mod.rs:65-100](file://crates/qms-api/src/routes/mod.rs#L65-L100)

### POST /api/v1/outbox/{id}/replay

该端点由操作人员手动恢复一条未送达的消息。它不会直接发网络请求，而是把消息恢复到可投递状态并保留审计痕迹。

#### 路径与参数

| 参数 | 位置 | 类型 | 必填 | 说明 |
|---|---|---|---:|---|
| `id` | 路径 | UUID 字符串 | 是 | 要重放的出站消息 |
| `reason` | 请求体 | 字符串 | 是 | 人工重放原因 |
| `dry_run` | 请求体 | 布尔 | 否 | 若为 true，只返回模拟结果而不修改数据 |

#### 前置规则

1. 不存在该消息时返回 `404`，错误码 `OUTBOX_MESSAGE_NOT_FOUND`。
2. 状态为 `PUBLISHED` 或已有 `published_at` 时返回 `409`，错误码 `OUTBOX_ALREADY_PUBLISHED`。
3. 状态为 `EXPIRED` 时返回 `409`，错误码 `OUTBOX_EXPIRED`。
4. 死信消息重放时，尝试次数归零；其他未送达消息的尝试次数加一。
5. 请求需要 `IssueContainmentCommand` 授权。

#### 成功响应

HTTP 状态码：`200`

dry_run 模式下响应体会增加 `"dry_run": true`，并把 `status` 显示为 `PENDING`。真实执行后会更新以下字段：

- `attempts`：死信时为 0，否则为原次数加一。
- `status`：`PENDING`。
- `last_error`：来自死信的消息会清空。
- `dead_lettered_at`：来自死信的消息会清空。
- `claimed_by`、`claimed_at`、`claim_expires_at`、`next_attempt_at`：全部置空。

#### 错误响应

| HTTP 状态 | 错误码 | 含义 |
|---|---|---|
| `400` | `REQUEST_PARSE_ERROR` | 请求体解析失败 |
| `404` | `OUTBOX_MESSAGE_NOT_FOUND` | 找不到出站消息 |
| `409` | `OUTBOX_ALREADY_PUBLISHED` | 已经投递成功 |
| `409` | `OUTBOX_EXPIRED` | 已超过截止时间 |
| `401` | `UNAUTHENTICATED` | 缺少鉴权 |
| `403` | 行为授权拒绝 | 未获得必要权限 |

#### curl 示例

```shell
curl --request POST \
  --url 'https://qms.example.com/api/v1/outbox/<message-id>/replay' \
  --header 'Authorization: Bearer <token>' \
  --header 'Content-Type: application/json' \
  --data '{"reason":"源系统已恢复，请人工重放"}'
```

dry_run 示例：

```shell
curl --request POST \
  --url 'https://qms.example.com/api/v1/outbox/<message-id>/replay' \
  --header 'Authorization: Bearer <token>' \
  --header 'Content-Type: application/json' \
  --data '{"reason":"预览一次重放结果","dry_run":true}'
```

**章节来源**
- [outbox.rs:142-193](file://crates/qms-api/src/routes/outbox.rs#L142-L193)
- [outbox.rs:194-226](file://crates/qms-api/src/routes/outbox.rs#L194-L226)

### POST /api/v1/outbox/{id}/delivery-attempt

该端点用于连接器登记一次投递尝试结果。它是最能体现 Outbox 状态机和重试语义的地方。

#### 路径与参数

| 参数 | 位置 | 类型 | 必填 | 说明 |
|---|---|---|---:|---|
| `id` | 路径 | UUID 字符串 | 是 | 出站消息 UUID |
| `outcome` | 请求体 | 字符串 | 是 | `DELIVERED`、`FAILED`、`EXPIRED` |
| `detail` | 请求体 | 字符串 | 否 | 失败详情，仅 `FAILED` 和 `EXPIRED` 会写入 `last_error` |
| `dry_run` | 请求体 | 布尔 | 否 | 返回模拟结果，不写入数据库 |

#### 状态转移

| 当前状态 | `outcome` | 新状态 | 尝试数变化 |
|---|---|---|---|
| `PENDING` | `DELIVERED` | `PUBLISHED` | 加一 |
| `PENDING` | `FAILED` 且未达上限 | `PENDING` | 加一 |
| `PENDING` | `FAILED` 且已达上限 | `DEAD_LETTER` | 达到上限 |
| `PENDING` | `EXPIRED` | `EXPIRED` | 加一 |
| `PUBLISHED` | 任意 | 拒绝 | — |
| `DEAD_LETTER` | 任意 | 拒绝 | — |
| `EXPIRED` | 任意 | 拒绝 | — |

#### 成功响应

HTTP 状态码：`200`

dry_run 模式同样返回完整消息行，并在响应中加入 `dry_run: true`。

#### 错误响应

| HTTP 状态 | 错误码 | 含义 |
|---|---|---|
| `400` | `REQUEST_PARSE_ERROR` | 请求体无效 |
| `400` | 验证错误 | `outcome` 不是已知投递结果 |
| `404` | `OUTBOX_MESSAGE_NOT_FOUND` | 消息不存在 |
| `409` | `OUTBOX_ALREADY_PUBLISHED` | 命令已送达，不再投递 |
| `409` | `OUTBOX_DEAD_LETTERED` | 死信不再自动重试 |
| `409` | `OUTBOX_EXPIRED` | 已过期命令不再投递 |
| `409` | `OUTBOX_INVALID_MAX_ATTEMPTS` | 后端投递上界非法 |
| `401` | `UNAUTHENTICATED` | 缺少鉴权 |
| `403` | 行为授权拒绝 | 未获得 `AcknowledgeCommand` 权限 |

#### curl 示例

```shell
curl --request POST \
  --url 'https://qms.example.com/api/v1/outbox/<message-id>/delivery-attempt' \
  --header 'Authorization: Bearer <token>' \
  --header 'Content-Type: application/json' \
  --data '{"outcome":"FAILED","detail":"源系统连接超时"}'
```

交付成功示例：

```shell
curl --request POST \
  --url 'https://qms.example.com/api/v1/outbox/<message-id>/delivery-attempt' \
  --header 'Authorization: Bearer <token>' \
  --header 'Content-Type: application/json' \
  --data '{"outcome":"DELIVERED"}'
```

**章节来源**
- [outbox.rs:227-330](file://crates/qms-api/src/routes/outbox.rs#L227-L330)
- [outbox.rs:39-117](file://crates/qms-kernel/src/outbox.rs#L39-L117)

## 出站消息状态机与重试策略

### 状态机

```mermaid
stateDiagram-v2
    [*] --> PENDING : "命令落库"
    PENDING --> PUBLISHED : "outcome DELIVERED"
    PENDING --> PENDING : "outcome FAILED 且 attempts 小于 5"
    PENDING --> DEAD_LETTER : "outcome FAILED 且 attempts 达到 5"
    PENDING --> EXPIRED : "outcome EXPIRED 或 deadline 已过期"
    DEAD_LETTER --> PENDING : "人工重放且 requests reason"
    EXPIRED --> [*] : "无法恢复"
    PUBLISHED --> [*] : "终态"
```

**图表来源**
- [outbox.rs:12-83](file://crates/qms-kernel/src/outbox.rs#L12-L83)
- [outbox.rs:39-117](file://crates/qms-kernel/src/out<docs>
# Outbox 出站队列与控制命令 API

<cite>
**本文引用的文件 **
- [outbox.rs](file://crates/qms-api/src/routes/outbox.rs)
- [outbox_worker.rs](file://crates/qms-api/src/outbox_worker.rs)
- [outbox.rs](file://crates/qms-kernel/src/outbox.rs)
- [outbox_worker.rs](file://crates/qms-kernel/src/outbox_worker.rs)
- [command.rs](file://crates/qms-kernel/src/command.rs)
- [routes/mod.rs](file://crates/qms-api/src/routes/mod.rs)
- [20261205000004_outbox_delivery.sql](file://migrations/20261205000004_outbox_delivery.sql)
- [20261205000007_outbox_worker.sql](file://migrations/20261205000007_outbox_worker.sql)
- [20261206000021_control_command_preconditions.sql](file://migrations/20261206000021_control_command_preconditions.sql)
- [outbox-delivery.spec.ts](file://apps/web/e2e/outbox-delivery.spec.ts)
- [outbox-worker.spec.ts](file://apps/web/e2e/outbox-worker.spec.ts)
- [outbox_worker.rs](file://crates/qms-api/tests/outbox_worker.rs)
</cite>

## 目录

1. [文档目标与两个投递阶段](#文档目标与两个投递阶段)
2. [项目结构与相关文件](#项目结构与相关文件)
3. [核心状态模型](#核心状态模型)
4. [Outbox 控制端点](#outbox-控制端点)
5. [重试、幂等键与死信迁移](#重试幂等键与死信迁移)
6. [控制命令对象与前条件](#控制命令对象与前条件)
7. [qms-outbox-worker 消费流程](#qms-outbox-worker-消费流程)
8. [错误码对照表](#错误码对照表)
9. [故障排查](#故障排查)
10. [结论](#结论)

### 文档目标与两个投递阶段

Outbox 机制把一次面向源系统的控制动作拆成两个必须分离的阶段：

| 阶段 | 含义 | 数据所有权 | 确认方式 |
|---|---|---|---|
| 落库 | 平台在 `outbox_messages` 中持久化一条待发送消息，并记录租户、CloudEvent、创建时间与初始尝试数。 | 平台数据库。 | 平台写入成功。 |
| 实际发出 | worker 通过源系统的业务 HTTP API 投递该消息，并把最终结果登记回平台。 | 源系统仍拥有最终业务数据。 | 源系统回执、版本号校验和出站的幂等键共同保证不会重复隔离库存或批次。 |

落库成功只证明“决定已可追踪”，不等于源系统已经隔离目标；只有经业务接口写出并被幂等保护后，才能认为对源系统的副作用已被去重。投递成功后，对应的阻断操作仍然保持挂起状态，直到收到明确回执才被确认为已隔离。

**本节来源**
- [outbox.rs:1-10](file://crates/qms-api/src/routes/outbox.rs#L1-L10)
- [outbox_worker.rs:1-10](file://crates/qms-api/src/outbox_worker.rs#L1-L10)
- [outbox_worker.rs:150-180](file://crates/qms-api/tests/outbox_worker.rs#L150-L180)

### 项目结构与相关文件

该功能横跨 Rust REST 层、内核交付策略、SQL 迁移以及端到端测试：

```mermaid
graph TB
    subgraph "HTTP 路由"
        OutboxRoute["outbox 路由<br/>列出与回放"]
        RoutesMod["路由注册与请求上下文"]
    end

    subgraph "出站 worker"
        ApiWorker["API 层 worker<br/>连接与租户配置"]
        KernelWorker["内核 worker 策略<br/>租约、退避与目标解析"]
    end

    subgraph "投递策略"
        DeliveryState["DeliveryState<br/>PENDING / PUBLISHED<br/>DEAD_LETTER / EXPIRED"]
        Outcome["DeliveryOutcome<br/>DELIVERED / FAILED / EXPIRED"]
        RecordAttempt["record_attempt<br/>计算下次状态与次数"]
    end

    subgraph "控制命令"
        ControlCommand["ControlCommand<br/>命令唯一标识与目标版本"]
        CommandErr["CommandError<br/>版本与过期检查"]
    end

    subgraph "持久层"
        OutboxTable["outbox_messages<br/>tenant_id/status/attempts<br/>claims/next_attempt_at"]
        PreconditionTable["containment_actions/target_version"]
        AckTable["containment_acks/target_version"]
    end

    ControlCommand --> CommandErr
    ControlCommand --> OutboxTable
    OutboxRoute --> RoutesMod
    OutboxRoute --> RecordAttempt
    ApiWorker --> KernelWorker
    KernelWorker --> RecordAttempt
    RecordAttempt --> DeliveryState
    Outcome --> RecordAttempt
    PreconditionTable --> KernelWorker
    AckTable --> KernelWorker
```

**图表来源**
- [outbox.rs:40-90](file://crates/qms-api/src/routes/outbox.rs#L40-L90)
- [outbox.rs:220-330](file://crates/qms-api/src/routes/outbox.rs#L220-L330)
- [outbox_worker.rs:1-50](file://crates/qms-api/src/outbox_worker.rs#L1-L50)
- [outbox_worker.rs:55-90](file://crates/qms-kernel/src/outbox_worker.rs#L55-L90)
- [outbox.rs:15-117](file://crates/qms-kernel/src/outbox.rs#L15-L117)
- [command.rs:15-120](file://crates/qms-kernel/src/command.rs#L15-L120)

**本节来源**
- [routes/mod.rs:1-20](file://crates/qms-api/src/routes/mod.rs#L1-L20)
- [routes/mod.rs:60-120](file://crates/qms-api/src/routes/mod.rs#L60-L120)

### 核心状态模型

Outbox 使用统一的 `status` 字符串表达投递生命周期：

| status 取值 | 语义 | 是否会被 worker 再次自动处理 |
|---|---|---|
| `PENDING` | 消息已落库但尚未被平台确认为已发出；可能处于租约保护、退避等待或人工重放后的重新排队状态。 | 仅在退避到期且没有活跃租约时被 claim。 |
| `PUBLISHED` | 平台已通过源系统业务接口完成一次投递。 | 否。 |
| `DEAD_LETTER` | 达到最大尝试次数，最后一次失败详情被保留；必须由人类主动 re-play 才能恢复投递预算。 | 否。 |
| `EXPIRED` | 消息携带的截止时间已过，不再被投递；只能下发新指令。 | 否。 |

这些值由内核枚举统一维护：

```mermaid
stateDiagram-v2
    [*] --> Pending
    Pending --> Published : "outcome=DELIVERED"
    Pending --> Pending : "outcome=FAILED 且次数未达上限"
    Pending --> DeadLetter : "outcome=FAILED 且次数已达上限"
    Pending --> Expired : "deadline 已过"
    DeadLetter --> Pending : "replay 重置预算"
    ExpirationOnly : "deadline 已过"
    Expired --> ExpirationOnly
```

**图表来源**
- [outbox.rs:15-117](file://crates/qms-kernel/src/outbox.rs#L15-L117)

`DEFAULT_MAX_ATTEMPTS` 默认为 5。当一次尝试失败且当前尝试计数已达到上限时，`record_attempt` 返回 `DeadLetter`；`Delivered` 直接设为 `Published`；`Expired` 则把状态写为 `EXPIRED`。任何对 `PUBLISHED`、`DEAD_LETTER`、`EXPIRED` 的非预期再尝试都会返回具体错误，而不是静默丢弃。

`max_attempts` 字段随响应一并返回，默认值是内核常量；业务 API 目前以默认上限为准，因此不能通过列表响应推断任意自定义上限。

**本节来源**
- [outbox.rs:15-117](file://crates/qms-kernel/src/outbox.rs#L15-L117)

### Outbox 控制端点

所有端点均位于 `/api/v1/outbox` 路径上，并由统一请求上下文承担鉴权、租户隔离与审计上下文填充。

#### GET /api/v1/outbox

列出当前租户内最新的出站消息。

| 项目 | 说明 |
|---|---|
| 方法 | `GET` |
| 路径参数 | 无 |
| 查询参数 | `limit`；默认 100，最大 500 |
| 鉴权 | 需要有效租户上下文 |
| 主体权限 | 读取租户内的 outbox 记录；具体操作级权限由其它端点额外校验 |
| 典型 curl | `curl -H "Authorization: Bearer <token>" http://host/api/v1/outbox?limit=100` |

**成功响应 schema**

```json
{
  "items": [
    {
      "id": "uuid",
      "tenant_id": "uuid",
      "status": "PENDING",
      "attempts": 0,
      "max_attempts": 5,
      "cloudevent": {},
      "created_at": "2026-12-09T08:00:00Z",
      "published_at": null,
      "last_error": null,
      "dead_lettered_at": null,
      "expired_at": null,
      "claimed_by": null,
      "claim_expires_at": null,
      "next_attempt_at": null
    }
  ]
}
```

实现上，该接口在租户事务中按 `tenant_id` 过滤并按 `created_at DESC` 分页，最后逐行渲染 JSON。

#### POST /api/v1/outbox/{id}/replay

由人工触发一次新的投递预算。它不会真正发出网络请求，而是更新数据库中的尝试计数、状态和时间戳。

| 项目 | 说明 |
|---|---|
| 方法 | `POST` |
| 路径参数 | `id`：outbox 消息 UUID |
| 请求体 | `reason`（必填）、可选 `dry_run` |
| 鉴权 | 需要有效租户上下文 |
| 权限要求 | `IssueContainmentCommand`，作用域为 `OUTBOX_MESSAGE` 及具体 messageId |
| 典型 curl | `curl -X POST -H "Authorization: Bearer <token>" -H "Content-Type: application/json" -d '{"reason":"源系统恢复"}' http://host/api/v1/outbox/<id>/replay` |

**请求体 schema**

```json
{
  "reason": "string",
  "dry_run": false
}
```

**正常响应**

普通调用会返回已更新的整条 outbox 记录；带 `dry_run: true` 时会在同一 JSON 中附加 `"dry_run": true`，同时不修改持久化数据。此时 `status` 预显示为 `PENDING`，`attempts` 反映播放后的值。

| 规则 | 行为 |
|---|---|
| 消息不存在 | 返回 `OUTBOX_MESSAGE_NOT_FOUND`。 |
| 当前状态为 `PUBLISHED` 或已有 `published_at` | 返回 `OUTBOX_ALREADY_PUBLISHED`。 |
| 当前状态为 `EXPIRED` | 返回 `OUTBOX_EXPIRED`。 |
| 原状态是 `DEAD_LETTER` | attempts 重置为 0，称为恢复预算。 |
| 其他 `PENDING` 消息 | attempts 增加 1，状态写回 `PENDING`，清除租约和退避时间。 |

无论 dry run 还是实际提交，都会生成审计条目，记录原尝试次数、回放后的新次数及是否重置了预算。

#### POST /api/v1/outbox/{id}/delivery-attempt

由连接器或外部服务登记一次投递结果。该端点使用行级排他锁读取记录，再通过内核策略决定是否进入 `PUBLISHED`、`DEAD_LETTER` 或保留 `PENDING`。

| 项目 | 说明 |
|---|---|
| 方法 | `POST` |
| 路径参数 | `id`：outbox 消息 UUID |
| 请求体 | `outcome`（必填）、可选 `detail`、可选 `dry_run` |
| 鉴权 | 需要有效租户上下文 |
| 权限要求 | `AcknowledgeCommand`，作用域为 `OUTBOX_MESSAGE` 及具体 messageId |
| 典型 curl | `curl -X POST -H "Authorization: Bearer <token>" -H "Content-Type: application/json" -d '{"outcome":"FAILED","detail":"连接超时"}' http://host/api/v1/outbox/<id>/delivery-attempt` |

**请求体 schema**

```json
{
  "outcome": "FAILED | DELIVERED | EXPIRED",
  "detail": "string",
  "dry_run": false
}
```

| outcome | 后续状态 | 影响 |
|---|---|---|
| `DELIVERED` | `PUBLISHED` | attempts 加 1；设置 `published_at`；清空 last_error、dead_lettered_at、expired_at、claimed_by、lease 与 next_attempt_at。 |
| `FAILED` 且次数未达上限 | `PENDING` | attempts 加 1；写入 `last_error`；下次尝试受退避约束。 |
| `FAILED` 且次数已达上限 | `DEAD_LETTER` | 设置 `dead_lettered_at`；保留 last_error。 |
| `EXPIRED` | `EXPIRED` | 设置 `expired_at`。 |

如果 `outcome` 不是已知枚举值，请求会被拒绝；已投递、死信或过期消息会分别返回 `OUTBOX_ALREADY_PUBLISHED`、`OUTBOX_DEAD_LETTERED`、`OUTBOX_EXPIRED`；超出范围的最大尝试次数会返回 `OUTBOX_INVALID_MAX_ATTEMPTS`。

**本节来源**
- [outbox.rs:95-165](file://crates/qms-api/src/routes/outbox.rs#L95-L165)
- [outbox.rs:220-330](file://crates/qms-api/src/routes/outbox.rs#L220-L330)

### 重试、幂等键与死信迁移

#### 重试次数与退出条件

```mermaid
flowchart TD
    Start(["接收 delivery-attempt"]) --> Load["SELECT FOR UPDATE 读出一条记录"]
    Load --> Valid{"记录存在?"}
    Valid -->|否| NotFound["返回 OUTBOX_MESSAGE_NOT_FOUND"]
    Valid -->|是| Parse["解析 status 与 attempts"]
    Parse --> Attempt["记录一次尝试并计算决策"]
    Attempt --> Decision{"结果如何?"}
    Decision -->|DELIVERED| Publish["状态改为 PUBLISHED<br/>设置 published_at"]
    Decision -->|FAILED 未达上限| KeepPending["保持 PENDING<br/>attempts 加一"]
    Decision -->|FAILED 已达上限| DeadLetter["状态改为 DEAD_LETTER<br/>设置 dead_lettered_at"]
    Decision -->|EXPIRED| Expire["状态改为 EXPIRED<br/>设置 expired_at"]
    Publish --> Audit["记录 OUTBOX_DELIVERY_ATTEMPT"]
    KeepPending --> Audit
    DeadLetter --> Audit
    Expire --> Audit
    Audit --> End(["返回最新记录"])
```

**图表来源**
- [outbox.rs:220-330](file://crates/qms-api/src/routes/outbox.rs#L220-L330)
- [outbox.rs:80-117](file://crates/qms-kernel/src/outbox.rs#L80-L117)

#### 幂等键指纹机制

控制命令本身携带一个全局唯一的 `command_id`，该字段由 `validate_command` 校验：

1. 空 command id 立即拒绝。
2. 相同 command id 重复下发会被识别为重复指令。
3. command id 随后成为向源系统投递时的幂等指纹基础。

worker 会把 CloudEvent 连同幂等键一起发给源系统业务 API；如果源系统在限期内收到相同 command id，应拒绝第二次副作用。E2E 验证确认：

- 请求到达桩服务器时为 `POST /api/v1/commands`。
- 请求体包含 CloudEvent 类型 `qms.containment.command_issued` 与目标批号引用。
- `idempotency-key` 头被携带。
- 一次成功的出站只产生一次请求。
- 即使已经“发出”，阻断动作仍处于 `PENDING`，直到回执将其变为已隔离。

#### 死信与过期迁移

下表说明迁移条件、数据残留与人工介入点：

| 迁移条件 | 涉及字段 | 是否自动恢复 | 人工操作 |
|---|---|---|---|
| `attempts >= max_attempts` 且 outcome 仍为 `FAILED` | `status` → `DEAD_LETTER`、`dead_lettered_at`、`last_error` | 否 | 调用 replay 重置 attempts 为 0 并回到 `PENDING` |
| deadline 在投递前已过 | 入队阶段即无法继续投递 | 不可恢复 | 重新下发新命令，并携带新的 command id |
| 投递过程中遇到非 2xx 响应 | attempts、`last_error`、`next_attempt_at` | 是，受退避约束 | 修复后可由 worker 继续重试 |
| 源系统返回已成功，但后续未回执 | message 为 `PUBLISHED`，action 仍为 `PENDING` | 不自动推进 | 上游回执完成后登记成功结果或走回执核对流程 |

`last_error` 由 20261205000004 引入，确保失败原因不会随重试轮转消失；`dead_lettered_at` 同样在该迁移中追加，使死信可被审计与观测。

#### 退避策略

worker 不使用固定间隔，而是使用指数退避上限截断的实现：

```mermaid
flowchart TD
    Attempts(["当前 attempt 数"]) --> Clamp["将指数限制在 0 到 16"]
    Clamp --> Shift["计算 2 的指数次幂"]
    Shift --> Cap["超过 300 秒时截断"]
    Cap --> Next(["生成 next_attempt_at"])
```

**图表来源**
- [outbox_worker.rs:15-58](file://crates/qms-kernel/src/outbox_worker.rs#L15-L58)

这意味着失败越久等待越长，最长不超过 300 秒。由于下一次尝试时间由当前 attempt 数计算，worker 在下次扫描时会跳过尚未到期的消息，避免形成热重试循环。

**本节来源**
- [command.rs:15-180](file://crates/qms-kernel/src/command.rs#L15-L180)
- [outbox.rs:30-117](file://crates/qms-kernel/src/outbox.rs#L30-L117)
- [outbox_worker.rs:15-58](file://crates/qms-kernel/src/outbox_worker.rs#L15-L58)
- [20261205000004_outbox_delivery.sql:1-6](file://migrations/20261205000004_outbox_delivery.sql#L1-L6)

### 控制命令对象与前条件

#### control_command 前置条件

控制命令由变更控制或质量事件驱动，其结构由内核定义：

| 字段 | 是否必填 | 用途 |
|---|---:|---|
| `command_id` | 是 | 全局命令唯一标识，同时作为幂等指纹。 |
| `target_source_system` | 是 | 目标源系统名称。 |
| `target_ref` | 是 | 要执行动作的目标资源引用。 |
| `target_version` | 是 | 下发决策时所依据的目标版本；回执版本必须与之匹配。 |
| `authorization.kind` | 是 | 授权依据类别。 |
| `authorization.reference` | 是 | 对应授权依据的记录引用。 |
| `deadline_at` | 是 | 投递截止时间；当前时刻若已超过，禁止下发过期命令。 |

允许的授权类别为：

- `G3_SIGNATURE`
- `POLICY`
- `DELEGATION`
- `HUMAN_DECISION`

#### 三个强制校验时机

```mermaid
sequenceDiagram
    participant Actor as "调用方"
    participant Platform as "平台命令层"
    participant Outbox as "Outbox 表"
    participant Worker as "qms-outbox-worker"
    participant Source as "源系统业务 API"

    Actor->>Platform: "发起含 target_version 的命令"
    Platform->>Platform: "校验 command_id 与授权依据"
    Platform->>Platform: "校验 deadline_at 不能是过去时间"
    Platform->>Outbox: "持久化 cloudevent"
    Note over Worker: "worker 只拉取带有目标源系统的命令"
    Worker->>Source: "POST 业务 API<br/>附带 idempotency-key"
    Source-->>Worker: "回执"
    Worker->>Platform: "登记 DELIVERED 或 FAILED"
    Note over Platform: "发送成功不等于 action 已隔离"
```

**图表来源**
- [command.rs:15-120](file://crates/qms-kernel/src/command.rs#L15-L120)
- [command.rs:180-251](file://crates/qms-kernel/src/command.rs#L180-L251)
- [outbox_worker.rs:1-10](file://crates/qms-api/src/outbox_worker.rs#L1-L10)

#### migration 21 引入的前条件列

[20261206000021_control_command_preconditions.sql](file://migrations/20261206000021_control_command_preconditions.sql#L1-L18) 把 `control_command` 契约变成数据库层面的结构要求：

- `containment_actions` 新增 `target_version` 和 `authorization_basis`。
- `containment_acks` 新增 `target_version`，用于声明源系统实际操作的版本。
- `outbox_messages` 新增 `expired_at`，用于记录命令因 deadline 过期而失效的时间。

内核在投递阶段使用 `assert_deliverable` 判断当前时刻是否仍在 deadline 窗口；回执阶段使用 `check_target_version` 比较平台期望版本与实际回执版本。两者不匹配时返回 `COMMAND_TARGET_VERSION_MISMATCH`，避免对已移动的对象继续执行基于旧版本的隔离。

**本节来源**
- [command.rs:15-120](file://crates/qms-kernel/src/command.rs#L15-L120)
- [command.rs:180-251](file://crates/qms-kernel/src/command.rs#L180-L251)
- [20261206000021_control_command_preconditions.sql:1-18](file://migrations/20261206000021_control_command_preconditions.sql#L1-L18)

### qms-outbox-worker 消费流程

worker 是一个独立进程，名称固定为 `qms-outbox-worker`，可由环境变量启动。

#### 环境变量

| 环境变量 | 必需 | 默认值 | 说明 |
|---|---:|---|---|
| `QMS_OUTBOX_TENANT_ID` | 是 | — | worker 服务的租户 UUID |
| `QMS_OUTBOX_ENDPOINTS` | 是 | — | `SYSTEM=url` 对，用分号分隔 |
| `QMS_OUTBOX_WORKER_ID` | 否 | `qms-outbox-worker` | worker 标识，写入 `claimed_by` |
| `QMS_OUTBOX_LEASE_SECONDS` | 否 | `60` | 每条消息的租约时长 |
| `QMS_OUTBOX_TIMEOUT_MS` | 否 | `10000` | 单次投递总超时 |
| `QMS_OUTBOX_BATCH_SIZE` | 否 | `10` | 一轮最多 claim 的消息数 |
| `QMS_DATABASE_URL` | 是 | — | 应用角色数据库连接串 |

示例：

```shell
export QMS_OUTBOX_TENANT_ID="11111111-1111-1111-1111-111111111111"
export QMS_OUTBOX_ENDPOINTS="WMS=http://127.0.0.1:9001/api/v1/commands"
export QMS_OUTBOX_WORKER_ID="worker-a"
export QMS_DATABASE_URL="postgresql://..."
./qms-outbox-worker
```

#### 租约与并发

worker 使用三组时间戳保护并发：

- `claimed_by`：拿到该消息的 worker 标识。
- `claimed_at` / `claim_expires_at`：租约起止时间。
- `next_attempt_at`：下次可尝试时间。

一条消息能被另一个 worker 接管的前提是：

1. 当前状态为 `PENDING`；
2. `claim_expires_at` 为 null 或不晚于当前时间；
3. `next_attempt_at` 为 null 或不晚于当前时间。

默认租约为 60 秒。崩溃后过期的租约会释放，另一份 worker 即可接手。

#### Endpoint 白名单

`from_url` 只允许明文 `http` 协议，不允许 `https` 或其他协议；这要求 TLS 在外部代理终止。同时，它拒绝 postgresql、mysql、oracle、mongodb、redis、sqlserver、mariadb、mssql、jdbc、odbc、file 等直连源数据库方案。这一拦截由内核 `assert_business_api_channel` 实现，返回值 `COMMAND_SOURCE_DATABASE_WRITE_REFUSED`。

```mermaid
flowchart TD
    Config["解析 QMS_OUTBOX_ENDPOINTS"] --> ParseUrl["逐个解析 SYSTEM=url"]
    ParseUrl --> Scheme{"协议是否为 http?"}
    Scheme -->|否| Reject["拒绝配置"]
    Scheme -->|是| Host{"是否有 host?"}
    Host -->|否| Reject
    Host -->|是| Insert["插入 endpoints 映射"]
    Insert --> Run["run_once 主循环"]
```

**图表来源**
- [outbox_worker.rs:55-90](file://crates/qms-api/src/outbox_worker.rs#L55-L90)
- [command.rs:200-251](file://crates/qms-kernel/src/command.rs#L200-L251)

#### 一次 run_once 的关键决策

| 情况 | claim 结果 | 是否请求源系统 | 最终 state |
|---|---|---|---|
| 状态不是 `PENDING` | 跳过 | 否 | 不变 |
| 有活跃租约 | 跳过 | 否 | 不变 |
| next_attempt_at 未来 | 跳过 | 否 | 不变 |
| CloudEvent 不含 target_source_system | 跳过 | 否 | 不变 |
| system 不在 endpoints | 跳过，留给人工 | 否 | 不变 |
| 网络超时或未连接 | 视为失败 | 是 | `PENDING`，保留 last_error |
| 源系统返回 2xx 成功 | 视为投递成功 | 是 | `PUBLISHED` |
| 源系统返回 5xx 或业务失败 | 视为失败 | 是 | 第 5 次后为 `DEAD_LETTER` |

E2E 与集成测试验证了以下事实：

- 成功出站只产生一条 HTTP 请求。
- 失败一次后下次立即运行不会重复投递，因为退避未到。
- 连续失败 5 次后进入 `DEAD_LETTER`。
- worker 重启或崩溃后，过期租约可以被另一 worker 接管。
- 平台通知类消息不会 claims，只出现在 list。
- 未配置 endpoint 的系统不会被自动投递。
- 成功发送后 `containment-actions` 仍为 `PENDING`，并且 `verified_at` 为空。

**本节来源**
- [outbox_worker.rs:100-200](file://crates/qms-api/src/outbox_worker.rs#L100-L200)
- [outbox_worker.rs:150-200](file://crates/qms-api/tests/outbox_worker.rs#L150-L200)
- [outbox_worker.rs:260-621](file://crates/qms-api/tests/outbox_worker.rs#L260-L621)

### 错误码对照表

#### Outbox 回放

| HTTP 状态 | 错误代码 | 触发条件 |
|---|---|---|
| `404` | `OUTBOX_MESSAGE_NOT_FOUND` | `id` 不存在。 |
| `409` | `OUTBOX_ALREADY_PUBLISHED` | status 已是 `PUBLISHED` 或 `published_at` 已有值。 |
| `409` | `OUTBOX_EXPIRED` | status 为 `EXPIRED`。 |
| `422` | 输入格式错误 | `reason` 缺失。 |

#### 投递结果登记

| HTTP 状态 | 错误代码 | 触发条件 |
|---|---|---|
| `404` | `OUTBOX_MESSAGE_NOT_FOUND` | `id` 不存在。 |
| `409` | `OUTBOX_ALREADY_PUBLISHED` | 记录已送达。 |
| `409` | `OUTBOX_DEAD_LETTERED` | 记录已进入死信。 |
| `409` | `OUTBOX_EXPIRED` | 记录已过期。 |
| `422` | `OUTBOX_INVALID_MAX_ATTEMPTS` | 上层传入非法最大尝试次数。 |
| `422` | `outcome` 校验失败 | 值不是 `DELIVERED`、`FAILED` 或 `EXPIRED`。 |

#### 控制命令

| 错误代码 | 触发条件 |
|---|---|
| `COMMAND_ID_REQUIRED` | command_id 为空。 |
| `COMMAND_ID_NOT_UNIQUE` | 重复 command_id。 |
| `COMMAND_TARGET_REQUIRED` | target_source_system 或 target_ref 为空。 |
| `COMMAND_TARGET_VERSION_REQUIRED` | target_version 为空。 |
| `COMMAND_AUTHORIZATION_BASIS_REQUIRED` | authorization.kind 或 reference 为空。 |
| `COMMAND_AUTHORIZATION_KIND_UNKNOWN` | kind 不在已知集合中。 |
| `COMMAND_DEADLINE_IN_PAST` | 下发的 deadline 已经小于现在。 |
| `COMMAND_EXPIRED` | 投递时当前时间已越过 deadline。 |
| `COMMAND_TARGET_VERSION_MISMATCH` | 回执版本与命令中的 target_version 不一致。 |
| `COMMAND_SOURCE_DATABASE_WRITE_REFUSED` | endpoint 指向源数据库直连协议或非 http 通道。 |

**本节来源**
- [outbox.rs:40-90](file://crates/qms-api/src/routes/outbox.rs#L40-L90)
- [outbox.rs:220-330](file://crates/qms-api/src/routes/outbox.rs#L220-L330)
- [command.rs:60-180](file://crates/qms-kernel/src/command.rs#L60-L180)

### 故障排查

| 现象 | 可能原因 | 处置建议 |
|---|---|---|
| `/outbox` 中长时间存在 `PENDING` | 退避还未到期 | 查看 `next_attempt_at`；必要时调整 `QMS_OUTBOX_LEASE_SECONDS` 与 `QMS_OUTBOX_BATCH_SIZE`。 |
| 出现 `DEAD_LETTER` 且没有自动恢复 | attempts 已到默认上限 5 | 使用 replay 并提供 reason；修复后端后再触发 worker。 |
| replay 报 `OUTBOX_ALREADY_PUBLISHED` | 投递已被认定为成功 | 不要重放，改用回执核对或下发新命令。 |
| replay 报 `OUTBOX_EXPIRED` | deadline 已过 | 重新下发新控制命令。 |
| delivery-attempt 报 `OUTBOX_DEAD_LETTERED` | 消息已死亡 | 必须先 replay，否则每次登记都会被拒绝。 |
| worker 没有发送任何请求 | CloudEvent 中没有 `data.target_source_system`，或 system 未配置 | 检查命令对象中的 `target_source_system` 与 `QMS_OUTBOX_ENDPOINTS`。 |
| 同一消息被重复投递 | 租约过期窗口大于网络超时 | 增大 `QMS_OUTBOX_LEASE_SECONDS`，并确保幂等键由唯一 command_id 生成。 |
| 发送成功但阻塞仍未完成 | 成功出站不等于回执已确认 | 等待回执更新 `containment_acks.target_version`，再登记投递成功。 |
| 配置包含 https | `from_url` 显式拒绝 | 在 egress 代理终止 TLS，再把明文 http URL 暴露给 worker。 |
| 配置指向 source database | 内核 `assert_business_api_channel` 拒绝 | 改为源系统 HTTP 业务 API。 |

**本节来源**
- [outbox_worker.rs:55-90](file://crates/qms-api/src/outbox_worker.rs#L55-L90)
- [outbox.rs:40-117](file://crates/qms-kernel/src/outbox.rs#L40-L117)
- [command.rs:200-251](file://crates/qms-kernel/src/command.rs#L200-L251)

### 结论

Outbox 控制面由三个层次组成：REST 路由负责可见性、回放与投递结果登记；内核负责 `DeliveryState`、`DeliveryOutcome`、退避、租约与命令前置条件；SQL 迁移提供 `last_error`、`dead_lettered_at`、`next_attempt_at`、`expired_at` 以及控制命令所需的 `target_version` 和 `authorization_basis`。

关键设计结论如下：

1. 平台落库与源系统实际发出必须分离；成功发出后，阻断动作仍为挂起。
2. 投递次数采用有界策略，默认上限为 5；超限后进入 `DEAD_LETTER`。
3. 幂等键来自命令的唯一标识，配合 `target_version` 的双重校验可以防重复、防陈旧操作。
4. 已送达、死信和过期消息都不允许再次自动投递；死信只能通过人工 replay 恢复预算，过期命令必须重新下发。
5. 失败退避上限为 300 秒，并配合 `next_attempt_at` 防止热重试。
6. worker 只通过明文 http 业务接口投递，不直连源数据库。
7. `last_error`、`dead_lettered_at`、`expired_at` 等字段使不可见失败变为可审计、可回溯的数据。