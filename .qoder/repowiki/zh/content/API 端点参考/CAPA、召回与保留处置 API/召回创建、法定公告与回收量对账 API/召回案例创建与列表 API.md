# 召回案例创建与列表 API

<cite>
**本文引用的文件**   
- [quality.rs](file://crates/qms-api/src/routes/quality.rs)
- [recall.rs](file://crates/qms-kernel/src/recall.rs)
- [recall_clocks.rs](file://crates/qms-kernel/src/recall_clocks.rs)
- [recall_statutory.sql](file://migrations/20261205000006_recall_statutory.sql)
- [recall-statutory.spec.ts](file://apps/web/e2e/recall-statutory.spec.ts)
- [recall.ts](file://apps/web/src/features/recalls/recall.ts)
</cite>

## 目录

1. [概述](#概述)
2. [API 总览](#api-总览)
3. [POST /api/v1/recalls](#post-apiv1recalls)
4. [GET /api/v1/recalls](#get-apiv1recalls)
5. [法定时钟计算模型](#法定时钟计算模型)
6. [错误码与失败语义](#错误码与失败语义)
7. [质量事件工作流与鉴权关系](#质量事件工作流与鉴权关系)
8. [租户隔离与 RLS 约束](#租户隔离与-rls-约束)
9. [curl 示例](#curl-示例)
10. [常见问题排查](#常见问题排查)

## 概述

本接口为 QMS 召回模块的入口，提供：

- 创建召回案例。
- 按租户列出最近创建的召回案例。

创建操作在事务中同时完成数据写入、审计记录、出站消息入队，并在提交前渲染最终 JSON。列表端点返回每个召回案例的最新行以及当前法定时钟评估结果。召回数量分配、业务平衡校验属于独立端点，不在本参考文档的调用范围内；但 `recall_level`、`scope`、`started_at` 等字段仍会影响后续数量与时间轴校验。

| 方法 | 路径 | 资源类型 | 主要职责 |
|---|---|---:|---|
| `POST` | `/api/v1/recalls` | `RECALL` | 校验参数、生成编号、写回表、记录审计、投递出站消息，或返回 dry run 预览 |
| `GET` | `/api/v1/recalls` | 多 `RECALL` | 按租户分页返回召回行及嵌套法定时钟评估 |

**Section sources**
- [quality.rs:1207-1325](file://crates/qms-api/src/routes/quality.rs#L1207-L1325)

## API 总览

两条端点都位于质量路由模块中。`POST` 由 `create_recall` 处理，`GET` 由 `list_recalls` 处理。两者共享以下机制：

- `ReqCtx` 提供租户 ID、认证 actor ID、请求 ID。
- `LimitQuery` 负责统一解析查询字符串中的 `limit`。
- `recall_json` 将数据库行映射为统一 JSON。
- `clock_assessment_json` 从同一行派生法定时钟评估对象。
- `load_recall` 通过 `tenant_id` + `id` 查找召回行，不存在时返回 `NOT_FOUND`。

```mermaid
flowchart TD
    Client["客户端"] --> Api["质量路由"]
    Api --> Ctx["ReqCtx<br/>租户与 actor"]
    Api --> PostCreate["POST 创建"]
    Api --> GetList["GET 列举"]
    PostCreate --> Tx["租户事务"]
    GetList --> Tx
    Tx --> Db["recalls 表"]
    Tx --> Audit["append_audit"]
    Tx --> Outbox["insert_outbox"]
    Tx --> Renderer["recall_json"]
    Renderer --> Clock["clock_assessment_json"]
    Clock --> Assess["recall_clocks::assess"]
```

**Diagram sources**
- [quality.rs:1207-1325](file://crates/qms-api/src/routes/quality.rs#L1207-L1325)
- [recall_clocks.rs:141-296](file://crates/qms-kernel/src/recall_clocks.rs#L141-L296)

**Section sources**
- [quality.rs:1207-1325](file://crates/qms-api/src/routes/quality.rs#L1207-L1325)

## POST /api/v1/recalls

### 权限与前置条件

| 维度 | 要求 |
|---|---|
| 授权动作 | `Action::StartRecall` |
| 资源类型 | `RECALL` |
| 资源标识 | 无子资源 ID，授权时为 `None` |
| 身份来源 | 认证上下文 |
| 执行主体 | `created_by_actor_id = ctx.actor_id()` |
| 审计记录者 | `ctx.actor_kind()` 与 `ctx.actor_id()` |

未通过授权检查时会返回对应鉴权错误。该检查先于请求体字段解析和数据库访问，有利于减少无效事务开销。

**Section sources**
- [quality.rs:1208-1218](file://crates/qms-api/src/routes/quality.rs#L1208-L1218)

### 请求体

| 字段 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `recall_level` | 字符串 | 是 | 召回级别，取值为 `LEVEL_1`、`LEVEL_2`、`LEVEL_3` |
| `scope` | 字符串 | 是 | 召回范围 |
| `started_at` | UTC ISO8601 字符串 | 是 | 召回开始时间 |
| `dry_run` | 布尔值 | 否 | 为 `true` 时不写入持久层 |

### 成功响应

非 dry run 请求返回状态码 `201`。

| 响应字段 | 类型 | 说明 |
|---|---|---|
| `id` | UUID | 系统生成的召回记录主键 |
| `recall_no` | 字符串 | 业务编码，由 `business_code("RC")` 生成 |
| `recall_level` | 字符串 | 输入级别 |
| `scope` | 字符串 | 输入范围 |
| `status` | 字符串 | 固定为 `OPEN` |
| `started_at` | UTC ISO8601 字符串 | 输入开始时间 |

请求体字段取值存在校验失败时，框架会返回 `VALIDATION_ERROR`。具体缺失字段的异常由解析函数产生，并由上层统一映射为验证类错误。

**Section sources**
- [quality.rs:1219-1297](file://crates/qms-api/src/routes/quality.rs#L1219-L1297)

### dry run 行为

当 `dry_run: true` 时，接口立即返回模拟结果，不会开启租户事务、不写 `recalls`、不写审计记录、不入站出站队列。

dry run 响应包含：

| 字段 | 取值规则 |
|---|---|
| `id` | 内存中生成的临时 UUID |
| `recall_no` | 同步调用的业务编码结果 |
| `recall_level` | 请求中的原值 |
| `scope` | 请求中的原值 |
| `status` | `OPEN` |
| `started_at` | 请求中的原值 |
| `dry_run` | `true` |

前端验收测试以 `dry_run: false` 走真实写入路径，并断言状态码为 `201`，可用于区分 dry run 与非 dry run 实现分支。

**Section sources**
- [quality.rs:1224-1237](file://crates/qms-api/src/routes/quality.rs#L1224-L1237)
- [recall-statutory.spec.ts:43-60](file://apps/web/e2e/recall-statutory.spec.ts#L43-L60)

### 非 dry run 事务流程

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Router as "质量路由 create_recall"
    participant Tx as "租户事务 begin_tenant"
    participant DB as "数据库 recalls"
    participant Audit as "append_audit"
    participant Outbox as "insert_outbox"
    participant Render as "recall_json"

    Client->>Router: "POST /api/v1/recalls"
    Router->>Router: "校验 recall_level、scope、started_at"
    Router->>Tx: "begin_tenant"
    Tx->>DB: "INSERT recalls"
    DB-->>Tx: "插入成功"
    Tx->>Audit: "记录 RECALL_STARTED"
    Audit-->>Tx: "审计写入完成"
    Tx->>Outbox: "投递 qms.recall.started"
    Outbox-->>Tx: "出站消息入队"
    Tx->>Render: "load_recall + recall_json"
    Render-->>Tx: "JSON 渲染完成"
    Tx-->>Router: "commit"
    Router-->>Client: "201 Created"
```

**Diagram sources**
- [quality.rs:1238-1297](file://crates/qms-api/src/routes/quality.rs#L1238-L1297)

关键顺序要点：

1. 插入 `recalls`。
2. 追加审计，主题类型为 `RECALL_STARTED`，附带 `recall_no`、`recall_level`、`scope`、`started_at`。
3. 写入 `qms.recall.started` 出站消息，消息体包含 `recall_id`、`recall_no`、`level`。
4. 通过 `load_recall` 读取刚写入的行并渲染 JSON。
5. 提交事务。
6. 返回 `201`。

任意一步失败都不会 commit，保证写入、审计、出站消息三者的一致性。

**Section sources**
- [quality.rs:1238-1297](file://crates/qms-api/src/routes/quality.rs#L1238-L1297)

## GET /api/v1/recalls

### 查询参数

| 参数 | 类型 | 默认 | 最大值 | 说明 |
|---|---|---:|---:|---|
| `limit` | 整数 | 未设置时使用解析结果 | 1000 | 通过 `LimitQuery::resolved(200, 1000)` 解析 |

最小有效限制为 200，最大为 1000。若传入超出范围或缺少合法值，解析阶段应产生参数校验错误。

**Section sources**
- [quality.rs:1298-1325](file://crates/qms-api/src/routes/quality.rs#L1298-L1325)

### SQL 与排序

查询以 `tenant_id` 过滤，并按 `created_at DESC`、`id DESC` 排序后限制行数。这使同一租户内最新创建的召回优先显示，且在同一 `created_at` 上可保持稳定分页语义。

注意本列表端点在应用层再次用 `LIMIT` 限制结果集，因此 `total` 实际返回的是本次扫描到的条目数，而非整个租户的召回总数。

**Section sources**
- [quality.rs:1304-1325](file://crates/qms-api/src/routes/quality.rs#L1304-L1325)

### 响应结构

| 字段 | 类型 | 说明 |
|---|---|---|
| `items` | 数组 | `Recall` 对象列表 |
| `total` | 整数 | `items.length` |

每个 `Recall` 对象包含：

| 字段 | 类型 | 来源 |
|---|---|---|
| `id` | UUID | `recalls.id` |
| `tenant_id` | UUID | `recalls.tenant_id` |
| `recall_no` | 字符串 | `recalls.recall_no` |
| `recall_level` | 字符串 | `recalls.recall_level` |
| `scope` | 字符串 | `recalls.scope` |
| `status` | 字符串 | `recalls.status` |
| `started_at` | UTC ISO8601 字符串 | `recalls.started_at` |
| `created_by_actor_id` | UUID | `recalls.created_by_actor_id` |
| `created_at` | UTC ISO8601 字符串 | `recalls.created_at` |
| `clock_assessment` | 对象 | 动态计算 |

**Section sources**
- [quality.rs:181-198](file://crates/qms-api/src/routes/quality.rs#L181-L198)
- [quality.rs:1298-1325](file://crates/qms-api/src/routes/quality.rs#L1298-L1325)

## 法定时钟计算模型

### clock_assessment 数据结构

| 字段 | 类型 | 说明 |
|---|---|---|
| `known_level` | 布尔 | 是否可识别 `recall_level` |
| `level` | 字符串 | 可识别时的召回级别 |
| `public_notice_required` | 布尔 | 是否需要公开公告 |
| `findings` | 数组 | 代码、信息、截止时间及是否逾期 |

每条 `finding` 包含：

| 字段 | 类型 | 说明 |
|---|---|---|
| `code` | 字符串 | 发现代码，例如 `START_OVERDUE`、`COMPLETION_OVERDUE`、`SUMMARY_REPORT_OVERDUE` |
| `message` | 字符串 | 人类可读描述 |
| `deadline` | UTC ISO8601 字符串 | 可能为空 |
| `overdue` | 布尔 | 是否已逾期 |

**Section sources**
- [quality.rs:147-180](file://crates/qms-api/src/routes/quality.rs#L147-L180)
- [recall_clocks.rs:128-140](file://crates/qms-kernel/src/recall_clocks.rs#L128-L140)

### unknown level 处理

当 `recall_level` 无法解析为 `LEVEL_1`、`LEVEL_2`、`LEVEL_3` 之一时，`clock_assessment_json` 直接返回：

| 字段 | 取值 |
|---|---|
| `known_level` | `false` |
| `public_notice_required` | `true` |
| `findings` | 空数组 |

该分支不调用 `assess`，因此未知级别不会被当作豁免级别。

**Section sources**
- [quality.rs:151-165](file://crates/qms-api/src/routes/quality.rs#L151-L165)

### assess 核心规则

`assess(level, milestones, now)` 以纯函数方式计算：

| 规则 | 触发条件 | 常见代码 |
|---|---|---|
| 启动窗口逾期 | 有 `risk_known_at`，但 `started_at` 晚于窗口或在窗口外仍未记录 | `START_OVERDUE` |
| 启动事项未完成 | 已过窗口且尚未记录 `started_at` | `START_PENDING` |
| 延期未获批准 | 设置了 `extension_until`，但缺少监管引用 | `EXTENSION_NOT_APPROVED` |
| 完成逾期 | 已超过有效期，`completed_at` 仍未达有效截止日期 | `COMPLETION_OVERDUE` |
| 总结报告逾期 | 完成后未在允许期限内记录 `summary_reported_at` | `SUMMARY_REPORT_OVERDUE` |
| 进展报告豁免非法 | 一级召回申请免进展报告 | `PROGRESS_EXEMPTION_NOT_ALLOWED` |
| 进展报告逾期 | 超过对应级别的报告间隔仍未记录 | `PROGRESS_REPORT_OVERDUE` |
| 通知失败 | 记录了通知失败时间 | `NOTIFICATION_FAILED` |

各级别的启动小时数、完成天数、报告周期和豁免资格由 `RecallLevel` 提供。一级召回不得免除进展报告义务。

```mermaid
flowchart TD
    Start["进入 assess"] --> LevelOk{"recall_level<br/>是否可解析"}
    LevelOk -->|否| Unknown["已知级别=false<br/>需要公告<br/>findings=空"]
    LevelOk -->|是| Milestones["解析 StatutoryMilestones"]
    Milestones --> Risk{"有 risk_known_at"}
    Risk -->|是| StartWindow["判断 START_OVERDUE<br/>或 START_PENDING"]
    Risk -->|否| ReportPlan["继续"]
    StartWindow --> ReportPlan{"有 plan_reported_at"}
    ReportPlan -->|是| Completion["判断 EXTENSION_NOT_APPROVED<br/>COMPLETION_OVERDUE"]
    ReportPlan -->|否| Summary["继续"]
    Completion --> Summary{"completed_at<br/>或 summary 检查"}
    Summary --> Progress["进度报告规则"]
    Progress --> Notification["通知事实检查"]
    Notification --> Findings["输出 findings<br/>和 public_notice_required"]
    Unknown --> End["结束"]
    Findings --> End
```

**Diagram sources**
- [recall_clocks.rs:141-296](file://crates/qms-kernel/src/recall_clocks.rs#L141-L296)
- [quality.rs:147-180](file://crates/qms-api/src/routes/quality.rs#L147-L180)

### 法定里程碑数据来源

这些时间节点来自 `recalls` 表上新增的列。迁移只增加列名，不包含初始数据加载逻辑，因此新召回的统计字段初始为空，直到其他端点或外部系统回填。

| 列名 | 用途 |
|---|---|
| `risk_known_at` | 风险知悉时间 |
| `plan_reported_at` | 召回计划上报时间 |
| `completed_at` | 召回完成时间 |
| `summary_reported_at` | 总结报告上报时间 |
| `last_progress_report_at` | 最后进展报告时间 |
| `progress_report_exempt` | 是否豁免进展报告 |
| `extension_regulator_ref` | 监管延期引用 |
| `extension_until` | 延期截止时间 |
| `sold_to_consumers` | 是否已售出给消费者 |
| `notification_sufficient` | 通知是否充分 |
| `notification_failed_at` | 通知失败时间 |

**Section sources**
- [recall_statutory.sql:1-12](file://migrations/20261205000006_recall_statutory.sql#L1-L12)
- [quality.rs:123-145](file://crates/qms-api/src/routes/quality.rs#L123-L145)

## 错误码与失败语义

### 业务相关召回错误

召回模块还包含数量相关的业务错误类型。它们主要用于数量提交和批次分配端点，其代码包括：

| 错误变体 | 错误码 |
|---|---|
| 无批次分配 | `RECALL_NO_ALLOCATIONS` |
| 重复批次 | `RECALL_DUPLICATE_LOT` |
| 单位不一致 | `RECALL_UNIT_MISMATCH` |
| 负数量 | `RECALL_NEGATIVE_QUANTITY` |
| 数量不平衡 | `RECALL_BALANCE_NOT_MET` |
| 解释差异不一致 | `RECALL_EXPLANATION_NOT_MATCHED` |
| 解释原因缺失 | `RECALL_EXPLANATION_REASON_REQUIRED` |
| 解释负责人缺失 | `RECALL_EXPLANATION_OWNER_REQUIRED` |
| 数量变更冲突 | `RECALL_LOT_QUANTITY_MISMATCH` |
| 类别迁移非法 | `RECALL_ILLEGAL_CATEGORY_TRANSITION` |
| 批次未知 | `RECALL_UNKNOWN_LOT` |

其中 `validaiton_error` 由请求解析过程触发，`RECALL_*` 系列通常用于数量校验失败场景。

**Section sources**
- [recall.rs:86-160](file://crates/qms-kernel/src/recall.rs#L86-L160)

### 授权错误

创建与更新召回都需要 `Action::StartRecall`。当角色不具备该能力时，网关层将拒绝请求。端到端用例表明，智能体使用受限代理令牌调用法定里程碑端点会得到 `AGENT_G3_REJECTED`。

对于列表端点，虽然实现没有显式调用授权方法，但租户隔离与认证上下文仍是统一的访问基础。

**Section sources**
- [recall-statutory.spec.ts:120-147](file://apps/web/e2e/recall-statutory.spec.ts#L120-L147)
- [quality.rs:1214-1216](file://crates/qms-api/src/routes/quality.rs#L1214-L1216)

### NOT_FOUND 语义

`load_recall` 使用以下查询模式：

```sql
SELECT * FROM recalls WHERE tenant_id = $1 AND id = $2
```

找不到记录时抛出 `NOT_FOUND`，错误码为 `RECALL_NOT_FOUND`，消息为“the recall does not exist”。这在语义上表示“请求的资源在当前租户中不存在”，而不是更细粒度的“无权访问”。

创建端点使用该函数读取刚插入的记录，因此只要 `INSERT`、审计和出站消息均成功，理论上不会在此处失败；若失败，会作为事务内错误中止提交。

**Section sources**
- [quality.rs:276-286](file://crates/qms-api/src/routes/quality.rs#L276-L286)

### 通用错误分类

| 错误分类 | 典型场景 |
|---|---|
| `VALIDATION_ERROR` | `recall_level`、`scope`、`started_at` 缺失或格式非法 |
| `RECALL_NOT_FOUND` | 按 `tenant_id` 加 `id` 查不到召回记录 |
| `RECALL_*` | 召回数量等业务规则不满足 |
| `ACTION_NOT_AUTHORIZED` | 未具备 `Action::StartRecall` |
| `AGENT_G3_REJECTED` | 受限代理尝试执行受控动作 |
| `BUSINESS_CODE_GENERATION_FAILURE` | 业务编码生成失败时应视为不可写（调用方需捕获） |

**Section sources**
- [recall.rs:140-160](file://crates/qms-kernel/src/recall.rs#L140-L160)
- [quality.rs:276-286](file://crates/qms-api/src/routes/quality.rs#L276-L286)

## 质量事件工作流与鉴权关系

召回案例与质量事件在领域上解耦：

- 召回案例代表法规召回任务本身。
- 质量事件代表质量问题的发现和处置过程。
- 两个模块各自管理自己的表、状态、命令和出站事件。

共享层主要包括：

| 共享项 | 作用 |
|---|---|
| Actor 鉴权 | `ctx.actor_id()`、`ctx.actor_kind()`、`ctx.authorize` 为两类操作提供统一身份与权限判断 |
| 审计链 | 都通过 `append_audit` 记录操作人和事件主题 |
| 出站事件 | 都通过 `insert_outbox` 投递云事件 |
| 租户上下文 | 都以 `tenant_id` 隔离资源 |

创建召回成功后投递的消息类型为 `qms.recall.started`，负载包含：

| 字段 | 含义 |
|---|---|
| `recall_id` | 新增召回的内部 ID |
| `recall_no` | 外部可读的业务编号 |
| `level` | 召回级别 |

这条出站消息构成召回生命周期与下游系统的契约边界，而不是直接绑定到质量事件。质量事件的关闭、证据、签名、工作区转换等功能属于事件模块。

```mermaid
graph LR
    Auth["Actor 鉴权"] --> CreateRecall["创建召回"]
    Auth --> Event["质量事件"]
    CreateRecall --> Audit["审计链 append_audit"]
    Event --> Audit
    CreateRecall --> Outbox["出站事件 qms.recall.started"]
    Outbox --> Worker["出站消息消费方"]
```

[该图为概念关系图，不对应单一源码位置]

**Section sources**
- [quality.rs:1238-1297](file://crates/qms-api/src/routes/quality.rs#L1238-L1297)
- [recall.rs:1-30](file://crates/qms-kernel/src/recall.rs#L1-L30)

## 租户隔离与 RLS 约束

`POST /api/v1/recalls` 和 `GET /api/v1/recalls` 都使用当前认证的租户 ID：

- 创建时把 `tenant_id` 一起插入。
- 列表查询始终绑定当前 `tenant_id`。
- `load_recall` 使用 `tenant_id` + `id` 精确查找。

因此不同租户即使收到相同 `id`，也无法互相读取或影响对方数据。这种隔离不仅依赖应用层查询，也与 Row Level Security 的租户约束保持一致。

```mermaid
flowchart LR
    Token["认证令牌"] --> TenantId["租户 ID"]
    TenantId --> Insert["INSERT recalls(tenant_id)"]
    TenantId --> List["WHERE tenant_id = ? LIMIT n"]
    TenantId --> Load["WHERE tenant_id = ? AND id = ?"]
```

**Diagram sources**
- [quality.rs:1238-1325](file://crates/qms-api/src/routes/quality.rs#L1238-L1325)

**Section sources**
- [quality.rs:1238-1325](file://crates/qms-api/src/routes/quality.rs#L1238-L1325)

## curl 示例

以下示例仅展示协议形态，具体主机、Bearer Token 和日期需替换为实际环境值。所有时间应为 UTC ISO8601 字符串。

**创建召回案例**

```text
POST /api/v1/recalls
Authorization: Bearer <token>
Content-Type: application/json

{
  "recall_level": "LEVEL_2",
  "scope": "LOT-2026-WHOLE-BATCH",
  "started_at": "2026-12-09T10:00:00Z",
  "dry_run": false
}
```

预期 `201 Created`，响应体含 `id`、`recall_no`、`recall_level`、`scope`、`status`、`started_at`。

**dry run 预览**

```text
POST /api/v1/recalls
Authorization: Bearer <token>
Content-Type: application/json

{
  "recall_level": "LEVEL_3",
  "scope": "SAMPLE-SITE",
  "started_at": "2026-12-09T12:00:00Z",
  "dry_run": true
}
```

预期 `200 OK`，响应体多出 `"dry_run": true`，且不写入任何租户数据。

**列出召回案例**

```text
GET /api/v1/recalls?limit=200
Authorization: Bearer <token>
```

预期 `200 OK`，响应体结构为：

```json
{
  "items": [
    {
      "id": "<uuid>",
      "tenant_id": "<uuid>",
      "recall_no": "RC-...",
      "recall_level": "LEVEL_2",
      "scope": "LOT-2026-WHOLE-BATCH",
      "status": "OPEN",
      "started_at": "2026-12-09T10:00:00Z",
      "created_by_actor_id": "<uuid>",
      "created_at": "2026-12-09T10:00:01Z",
      "clock_assessment": {
        "known_level": true,
        "level": "LEVEL_2",
        "public_notice_required": true,
        "findings": []
      }
    }
  ],
  "total": 1
}
```

**Section sources**
- [quality.rs:1207-1325](file://crates/qms-api/src/routes/quality.rs#L1207-L1325)
- [recall-statutory.spec.ts:16-72](file://apps/web/e2e/recall-statutory.spec.ts#L16-L72)

## 常见问题排查

| 现象 | 可能原因 | 建议排查步骤 |
|---|---|---|
| 创建返回验证错误 | 缺少 `recall_level`、`scope` 或 `started_at`，或时间格式非法 | 确认请求体完整且使用 UTC ISO8601 |
| 返回 `RECALL_NOT_FOUND` | `tenant_id` 与 `id` 组合不存在 | 核对认证租户 ID 与传入召回 ID |
| 返回鉴权错误 | 调用角色没有 `StartRecall` | 核对 actor 是否具备 `Action::StartRecall` |
| 列表结果为空 | 租户中没有召回，或 `limit` 过小 | 确认当前 token 的 `tenant_id` 是否正确 |
| `clock_assessment.known_level` 为 `false` | `recall_level` 不是 `LEVEL_1`、`LEVEL_2`、`LEVEL_3` | 检查存储的 `recall_level` 是否与枚举一致 |
| 列表中缺少新的召回 | 事务尚未提交或客户端重试被去重 | 确认创建端点返回 `201`，并避免无幂等键的重复提交 |
| 法定时钟显示过期但数据看起来正常 | `risk_known_at`、`started_at`、`plan_reported_at` 等列为空 | 确认法定里程碑已通过对应端点回填 |
| 智能体调用返回代理拒绝 | 代理令牌不具备受控动作权限 | 改用符合能力的 agent or operator 凭证 |

召回数量相关问题应由专门的数量端点处理，不属于本参考文档范围。`apps/web/src/features/recalls/recall.ts` 中的分配平衡校验适用于前端侧预校验，不应替代后端 `check_balance` 和业务规则。

**Section sources**
- [quality.rs:276-286](file://crates/qms-api/src/routes/quality.rs#L276-L286)
- [recall-clockrs:141-296](file://crates/qms-kernel/src/recall_clocks.rs#L141-L296)
- [recall.ts:24-56](file://apps/web/src/features/recalls/recall.ts#L24-L56)