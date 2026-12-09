# 控制命令前置条件（Control Command Preconditions）

<cite>
**本文档引用的文件**
- [migrations/20261206000021_control_command_preconditions.sql](file://migrations/20261206000021_control_command_preconditions.sql)
- [crates/qms-kernel/src/command.rs](file://crates/qms-kernel/src/command.rs)
- [crates/qms-kernel/src/outbox.rs](file://crates/qms-kernel/src/outbox.rs)
- [crates/qms-api/src/routes/quality.rs](file://crates/qms-api/src/routes/quality.rs)
- [crates/qms-api/src/outbox_worker.rs](file://crates/qms-api/src/outbox_worker.rs)
- [crates/qms-api/src/routes/outbox.rs](file://crates/qms-api/src/routes/outbox.rs)
- [apps/web/e2e/control-command-preconditions.spec.ts](file://apps/web/e2e/control-command-preconditions.spec.ts)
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
控制命令前置条件是指 QMS 在把 Outbox 出站消息投递给源系统之前，对“命令本身必须携带的完整性与时效性事实”所做的一组断言。这些前置条件包括：命令唯一 ID、目标系统与目标引用、命令所针对的目标版本、授权依据以及截止时间。前置条件的校验发生在写入 Outbox **之前**（API 层），而**过期判定**还发生在 worker 投递时（投递前再次检查 deadline）。一旦校验失败，命令不会被下发；若已经发出但在截止时间之后才尝试投递，则进入“已过期（Expired）”状态，不再重放。

本专题聚焦：前置条件的数据模型与存放位置、评估时机、失败行为、与 retention/containment/recall 等业务域的关联，以及前端 e2e 用例覆盖的典型场景，并给出扩展新业务域前置条件的步骤。

## 项目结构
控制命令前置条件由迁移脚本、内核命令模块、API 路由与 Outbox Worker 四部分协作实现：

```mermaid
graph TB
    subgraph "数据库"
        CA["表 containment_actions<br/>target_version / authorization_basis"]
        CM["表 containment_acks<br/>target_version"]
        OM["表 outbox_messages<br/>expired_at"]
    end

    subgraph "QMS API"
        QRoute["routes/quality.rs<br/>create_containment"]
        ORoute["routes/outbox.rs<br/>delivery-attempt / replay"]
        E2E["e2e/control-command-preconditions.spec.ts"]
    end

    subgraph "QMS Kernel"
        Cmd["command.rs<br/>validate_command / assert_deliverable"]
        OB["outbox.rs<br/>DeliveryState / record_attempt"]
    end

    subgraph "Outbox Worker"
        OW["outbox_worker.rs<br/>投递前 deadline_allows_delivery"]
    end

    E2E --> QRoute
    QRoute --> Cmd
    QRoute --> OM
    QRoute --> CA
    OW --> Cmd
    OW --> OB
    ORoute --> OM
    CA --- CM
    OM --- CMD
```

**图示来源**
- [migrations/20261206000021_control_command_preconditions.sql:1-18](file://migrations/20261206000021_control_command_preconditions.sql#L1-L18)
- [crates/qms-api/src/routes/quality.rs:320-460](file://crates/qms-api/src/routes/quality.rs#L320-L460)
- [crates/qms-kernel/src/command.rs:60-200](file://crates/qms-kernel/src/command.rs#L60-L200)
- [crates/qms-api/src/outbox_worker.rs:1-80](file://crates/qms-api/src/outbox_worker.rs#L1-L80)
- [crates/qms-kernel/src/outbox.rs:1-60](file://crates/qms-kernel/src/outbox.rs#L1-L60)

**章节来源**
- [migrations/20261206000021_control_command_preconditions.sql:1-18](file://migrations/20261206000021_control_command_preconditions.sql#L1-L18)

## 核心组件
- **CommandError**：定义所有前置条件校验失败时的错误码与消息，例如 `COMMAND_TARGET_VERSION_REQUIRED`、`COMMAND_AUTHORIZATION_BASIS_REQUIRED`、`COMMAND_AUTHORIZATION_KIND_UNKNOWN`、`COMMAND_DEADLINE_IN_PAST`、`COMMAND_ID_NOT_UNIQUE`、`COMMAND_TARGET_VERSION_MISMATCH`、`COMMAND_EXPIRED`。
- **ControlCommand / AuthorizationBasis**：表示一条待下发的控制命令及其授权依据。
- **validate_command**：命令**下发时**的前置条件校验入口。
- **assert_deliverable / deadline_allows_delivery**：命令**投递时**的时效性断言。
- **check_target_version / assert_target_version**：回执接收时的目标版本一致性断言。
- **assert_business_api_channel**：保证命令只能通过 HTTP(S) 业务接口写回，拒绝直写源库。
- **DeliveryState / DeliveryOutcome / record_attempt**：Outbox 投递生命周期（Pending → Published / DeadLetter / Expired）及尝试计数管理。

**章节来源**
- [crates/qms-kernel/src/command.rs:20-200](file://crates/qms-kernel/src/command.rs#L20-L200)
- [crates/qms-kernel/src/outbox.rs:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)

## 架构总览
控制命令的生命周期涉及两个关键的“前置条件检查点”：

1. **API 下发阶段**：`POST /api/v1/containment-actions` 调用 `validate_command`，对所有必填字段、授权类型、重复 ID、截止时间做断言。通过后才写入 `containment_actions` 并插入 `outbox_messages` 记录，同时写入审计日志。
2. **Worker 投递阶段**：`qms-outbox-worker` 从 Outbox 取出一条 Pending 消息，先调用 `deadline_allows_delivery` 检查截止时间是否仍有效，再构造 HTTP 请求发送到源系统业务接口；发送结果经 `record_attempt` 更新投递状态。

```mermaid
sequenceDiagram
    participant UI as "调用方（QA/前端）"
    participant API as "routes/quality.rs"
    participant K as "kernel command.rs"
    participant DB as "containment_actions + outbox_messages"
    participant W as "outbox_worker.rs"
    participant S as "源系统 HTTP 接口"

    UI->>API: POST /api/v1/containment-actions
    API->>K: validate_command(command, issued_ids, now)
    K-->>API: OK / CommandError
    API->>DB: INSERT containment_actions + insert_outbox
    API->>DB: append_audit(CONTAINMENT_COMMAND_ISSUED)
    DB-->>API: 201 Created
    Note over API,DB: 前置条件全部通过后才写入 Outbox

    W->>DB: SELECT pending outbox messages
    W->>K: deadline_allows_delivery(deadline_at, now)
    K-->>W: OK / Expired
    W->>S: POST 命令 (HTTP business API)
    S-->>W: 成功/失败
    W->>DB: record_attempt(Pending→Published/Failed/Expired)
```

**图示来源**
- [crates/qms-api/src/routes/quality.rs:320-570](file://crates/qms-api/src/routes/quality.rs#L320-L570)
- [crates/qms-api/src/outbox_worker.rs:1-80](file://crates/qms-api/src/outbox_worker.rs#L1-L80)
- [crates/qms-kernel/src/command.rs:60-200](file://crates/qms-kernel/src/command.rs#L60-L200)
- [crates/qms-kernel/src/outbox.rs:60-117](file://crates/qms-kernel/src/outbox.rs#L60-L117)

## 详细组件分析

### 前置条件的数据模型与存放位置
迁移脚本为三条核心表追加了必要字段：

| 表 | 新增列 | 用途 |
|---|---|---|
| `containment_actions` | `target_version` (text)、`authorization_basis` (jsonb) | 保存命令所针对的目标版本与授权依据；命令被写出后用于比对 |
| `containment_acks` | `target_version` (text) | 回执必须声明实际操作的版本，供版本断言使用 |
| `outbox_messages` | `expired_at` (timestamptz) | 记录命令过期时间，过期后不再投递或重放 |

此外，`ControlCommand` 结构体定义了命令的数据契约，`AuthorizationBasis` 定义了授权依据的 `kind` + `reference` 双字段语义。

**章节来源**
- [migrations/20261206000021_control_command_preconditions.sql:1-18](file://migrations/20261206000021_control_command_preconditions.sql#L1-L18)
- [crates/qms-kernel/src/command.rs:30-70](file://crates/qms-kernel/src/command.rs#L30-L70)

### 前置条件的评估时机
前置条件分两阶段评估：

- **写入 Outbox 之前（API 层）**：`create_containment` 中先解析入参，构造 `ControlCommand`，再从同租户查询已有 `command_id` 去重，最后调用 `validate_command`。只有全部通过才执行 `INSERT` 与 `insert_outbox` 并写入审计日志。
- **投递之前（Worker 层）**：`outbox_worker` 在每次尝试投递前调用 `deadline_allows_delivery`，若命令已过截止期则直接返回 `Expired`，不产生 HTTP 调用。

```mermaid
flowchart TD
    Start(["收到 containment-action 请求"]) --> Parse["解析入参与 AuthorizationBasis"]
    Parse --> Dedup["查询同租户 command_id 去重"]
    Dedup --> Validate{"validate_command 全部通过?"}
    Validate -->|否| Reject["返回 422/409<br/>错误码见 CommandError.code()"]
    Validate -->|是| InsertAction["INSERT containment_actions"]
    InsertAction --> InsertOB["insert_outbox<br/>记录 outbox_message_id"]
    InsertOB --> Audit["append_audit<br/>CONTAINMENT_COMMAND_ISSUED"]
    Audit --> Done(["返回 201"])

    DelStart(["worker 投递候选消息"]) --> Deadline{"deadline_allows_delivery ?"}
    Deadline -->|Expired| MarkExpired["record_attempt(EXPIRED)<br/>设置 expired_at"]
    Deadline -->|OK| Send["POST 到源系统 HTTP 接口"]
    Send --> Outcome["record_attempt 决定下一阶段"]
```

**图示来源**
- [crates/qms-api/src/routes/quality.rs:320-570](file://crates/qms-api/src/routes/quality.rs#L320-L570)
- [crates/qms-api/src/outbox_worker.rs:1-80](file://crates/qms-api/src/outbox_worker.rs#L1-L80)

### 校验失败的行为
`command_error` 函数将内核错误映射为 HTTP 状态码：

- `DuplicateCommandId`、`Expired`、`TargetVersionMismatch` → **409 Conflict**
- 其余前置条件失败（如缺少版本、缺少授权依据、未知授权类型、截止日期在过去等）→ **422 Unprocessable Entity**

幂等键行为：重复 `command_id` 会直接返回 409，且不生成新的 `outbox_message_id`，即**不会占用新的幂等键**。

审计日志：只有校验通过且真正写入动作行与 Outbox 记录后，才会以 `CONTAINMENT_COMMAND_ISSUED` 写入审计事件，负载中包含 `target_version` 与 `authorization_basis.kind` 等字段，便于事后追溯。

**章节来源**
- [crates/qms-api/src/routes/quality.rs:200-220](file://crates/qms-api/src/routes/quality.rs#L200-L220)
- [crates/qms-api/src/routes/quality.rs:500-570](file://crates/qms-api/src/routes/quality.rs#L500-L570)

### 与 retention、containment、recall 等业务域的关联
- **Containment**：前置条件围绕 `containment_actions` 行，目标版本断言通过 `assert_target_version` 在回执时执行，确保“回执只能作用于命令所宣称的那个目标版本”。
- **Retention / Recall**：二者与命令共享同一套版本语义——recall 中 lot 数量与转移校验依赖稳定的对象标识与版本信息，避免对“移动过的目标”继续生效；retention 的到期与保留策略也依赖 `target_version` 的一致性来判断命令是否仍能匹配到目标。
- **Outbox 投递策略**：`DeliveryState.Expired` 与 `DeliveryOutcome.Expired` 让过期的命令不可恢复、不可重放，避免对源系统进行无效调用，从而让 retention/recall 等下游逻辑始终基于“未过期、可投递”的命令工作。

[本节为概念性说明，不直接分析具体源码，故不附章节来源]

### 前端 e2e 用例覆盖的典型场景
`control-command-preconditions.spec.ts` 覆盖了以下关键场景：

| 场景 | 预期结果 |
|---|---|
| 缺失 `target_version` | 422，错误码 `COMMAND_TARGET_VERSION_REQUIRED` |
| 缺失 `authorization_basis` | 422，错误码 `COMMAND_AUTHORIZATION_BASIS_REQUIRED` |
| 未知的 `authorization_basis.kind` | 422，错误码 `COMMAND_AUTHORIZATION_KIND_UNKNOWN` |
| `deadline_at` 已经过去 | 422，错误码 `COMMAND_DEADLINE_IN_PAST` |
| 传入合法命令 | 201，字段含 `command_id`、`target_version`、`authorization_basis` |
| 重复 `command_id` | 409，错误码 `COMMAND_ID_NOT_UNIQUE` |
| 成功后写入审计 | `CONTAINMENT_COMMAND_ISSUED` 事件存在，payload 含版本与授权依据 |
| 模拟投递成功 | `PUBLISHED` 状态 |
| 回执的版本不一致 | 409，错误码 `COMMAND_TARGET_VERSION_MISMATCH` |
| 正确的版本回执 | 200 |
| 命令过期中止投递与重放 | 首次交付失败标记 `EXPIRED` 并设置 `expired_at`；随后 `replay` 返回 409 与 `OUTBOX_EXPIRED`，重试同样返回 `OUTBOX_EXPIRED` |

**章节来源**
- [apps/web/e2e/control-command-preconditions.spec.ts:1-243](file://apps/web/e2e/control-command-preconditions.spec.ts#L1-L243)

### 扩展新业务域前置条件的步骤
要为新的业务域添加前置条件，推荐遵循既有模式：

1. **在迁移脚本中补充持久化字段**：在相关表中增加所需列（例如额外的版本列、状态列、时间戳列）。
2. **在内核 `command.rs` 扩展命令结构或新增校验函数**：如需新的字段，扩充对应结构体并加入 `validate_command`/`assert_deliverable` 的检查分支；如需独立的新断言，新增一个函数并在 API 层调用。
3. **在 API 路由组装命令并调用校验**：参照 `quality.rs` 的 `create_containment`，解析入参、构造命令、调用校验后再写入行与 Outbox。
4. **在 Worker 投递前加入额外断言**：若该前置条件需要在投递时重新评估（如有效期），在 worker 投递循环中插入一次新的断言。
5. **补充 e2e 用例**：为新字段编写 `pass` 与 `fail` 两条路径的用例，校验状态码、错误码、审计日志与 Outbox 状态变化。

[本节提供通用指导，不直接引用具体源码片段]

## 依赖关系分析

```mermaid
classDiagram
    class ControlCommand {
        +string command_id
        +string target_source_system
        +string target_ref
        +string target_version
        +AuthorizationBasis authorization
        +DateTime deadline_at
    }
    class AuthorizationBasis {
        +string kind
        +string reference
    }
    class CommandError {
        +code() string
        +message() string
    }
    class DeliveryState {
        +Pending
        +Published
        +DeadLetter
        +Expired
        +as_str() string
    }
    class DeliveryOutcome {
        +Delivered
        +Failed
        +Expired
        +as_str() string
    }
    class WorkerConfig {
        +tenant_id
        +worker_id
        +endpoints
        +lease_seconds
        +request_timeout
        +batch_size
        +from_env()
    }

    ControlCommand --> AuthorizationBasis : "包含"
    CommandError <.. ControlCommand : "校验时产生"
    WorkerConfig --> ControlCommand : "投递时使用"
    DeliveryState --> DeliveryOutcome : "由记录尝试时确定"
```

**图示来源**
- [crates/qms-kernel/src/command.rs:20-200](file://crates/qms-kernel/src/command.rs#L20-L200)
- [crates/qms-kernel/src/outbox.rs:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)
- [crates/qms-api/src/outbox_worker.rs:80-200](file://crates/qms-api/src/outbox_worker.rs#L80-L200)

**章节来源**
- [crates/qms-kernel/src/command.rs:20-251](file://crates/qms-kernel/src/command.rs#L20-L251)
- [crates/qms-kernel/src/outbox.rs:1-117](file://crates/qms-kernel/src/outbox.rs#L1-L117)
- [crates/qms-api/src/outbox_worker.rs:80-200](file://crates/qms-api/src/outbox_worker.rs#L80-L200)

## 性能考虑
- **校验集中在线下内存**：`validate_command` 只做内存比较与一次查询（按 `command_id` 去重），开销极低。
- **过期检查在投递侧**：`deadline_allows_delivery` 仅为时间比较，避免对过期命令产生不必要的网络往返。
- **Outbox 有界重试**：默认最多 5 次尝试，达到上限后转死信，防止无限重试带来的延迟与资源消耗。
- **审计日志批量写入**：命令下发成功后统一写入审计事件，不影响主流程响应时间。

[本节为通用指导，不直接分析具体源码]

## 故障排查指南
遇到控制命令前置条件相关问题时，可按以下思路排查：

1. **判断错误类型**
   - 422：通常是缺少目标版本、缺少授权依据、未知授权类型、截止时间在过去等“入参不足”问题。
   - 409：通常是命令 ID 重复、目标版本不匹配、或 Outbox 已过期。

2. **核对 `target_version` 与回执**
   - 命令中的 `target_version` 必须与回执中的 `actual_version` 一致，否则触发 `COMMAND_TARGET_VERSION_MISMATCH`。

3. **核对截止时间**
   - 若命令在被投递前已超截止期，worker 会将消息标记为 `EXPIRED` 并设置 `expired_at`，此时 `replay` 会返回 `OUTBOX_EXPIRED`。

4. **查看审计日志**
   - 成功下发的命令会记录 `CONTAINMENT_COMMAND_ISSUED` 事件，负载中包含 `target_version`、`authorization_basis.kind`、`outbox_message_id` 等关键字段。

5. **确认渠道合法性**
   - 若端点 URL 使用数据库类 scheme（如 postgresql、mysql 等）或非 http(s)，会被 `assert_business_api_channel` 拒绝。

**章节来源**
- [crates/qms-api/src/routes/quality.rs:200-220](file://crates/qms-api/src/routes/quality.rs#L200-L220)
- [crates/qms-api/src/outbox_worker.rs:1-80](file://crates/qms-api/src/outbox_worker.rs#L1-L80)
- [crates/qms-api/src/routes/outbox.rs:30-80](file://crates/qms-api/src/routes/outbox.rs#L30-L80)
- [crates/qms-kernel/src/command.rs:200-251](file://crates/qms-kernel/src/command.rs#L200-L251)

## 结论
控制命令前置条件通过“下发前强校验 + 投递前再次断言过期”的两道闸门，确保了命令的完整性、幂等性与时效性：缺失关键字段或被拒绝的授权类型会在 API 层被迅速拦截；过期的命令即使仍在队列中也不会被再次投递或重放。配合 `target_version` 的版本断言，QMS 能保证命令只对“决策时所面对的那个目标副本”生效，避免对已漂移的目标产生副作用。结合 `retention`/`recall` 等业务的版本语义，这套机制使跨系统的变更始终保持可追溯、可审计且风险可控。对新业务域而言，只要遵循“迁移字段 → 内核校验 → API 组装 → Worker 断言 → e2e 用例”的路径即可安全扩展。