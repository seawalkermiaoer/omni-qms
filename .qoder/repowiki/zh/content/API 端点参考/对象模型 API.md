# 对象模型 API

<cite>
**本文引用的文件**   
- [objects.rs](file://crates/qms-api/src/routes/objects.rs)
- [mod.rs](file://crates/qms-api/src/routes/mod.rs)
- [objects.rs](file://crates/qms-kernel/src/objects.rs)
- [workflow.rs](file://crates/qms-kernel/src/workflow.rs)
- [gate.rs](file://crates/qms-kernel/src/gate.rs)
- [idempotency.rs](file://crates/qms-kernel/src/idempotency.rs)
- [schema.rs](file://crates/qms-kernel/src/schema.rs)
- [object_records.sql](file://migrations/20261205000003_object_records.sql)
- [object_workflows.rs](file://crates/qms-api/tests/object_workflows.rs)
- [idempotency_and_dry_run.rs](file://crates/qms-api/tests/idempotency_and_dry_run.rs)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细端点说明](#详细端点说明)
6. [依赖分析](#依赖分析)
7. [性能考虑](#性能考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 简介

通用对象模型 REST API 为质量事件链之外的基础对象提供注册式、契约驱动的 CRUD 与生命周期管理能力。所有对象状态、允许的状态转移、必填字段、所有权语义和过渡门限都由内核中的对象合约决定，请求体不再承担“协议真相”的职责。该系列端点包括：

| HTTP 方法 | 路径 | 用途 |
|---|---|---|
| GET | `/api/v1/objects` | 列举已注册对象类型及其契约 |
| POST | `/api/v1/objects/{object_type}/records` | 创建记录 |
| GET | `/api/v1/objects/{object_type}/records` | 列出某对象类型的记录 |
| GET | `/api/v1/objects/{object_type}/records/{id}` | 获取记录详情及修订、签名 |
| PATCH | `/api/v1/objects/{object_type}/records/{id}` | 基于 ETag 修订记录 |
| POST | `/api/v1/objects/{object_type}/records/{id}/transition` | 驱动状态转移 |
| POST | `/api/v1/objects/{object_type}/records/{id}/esign` | 人类主体签署并可附带状态转移 |

`object_type` 不是自由文本；后端通过对象注册表校验其合法性，并把名称映射到 `ObjectContract`，从而得到状态集合、初始状态、允许转移、必填字段、源系统声明以及 Schema 文档。需要特别区分两类对象：

- **QMS 自有对象**：由人类创建和写入，创建动作是 `WRITE_RECORD`。
- **源系统拥有对象**：由源系统镜像，创建动作是 `RECORD_SOURCE_FACT`，强制要求 `source_system` 与 `source_record_ref`，并验证调用者被授权使用该源系统。

当前注册表包含 14 个逻辑对象，至少包括 QualityEvent、ContainmentAction、ProblemSolving、RecallCase、ComplianceParty、ProductReference。测试还断言 ChangeControl、TrainingRecord、InspectionSpec、AuditCase、RiskItem、LotGenealogy、EvidenceSnapshot 等也在同一契约体系中。

## 项目结构

对象 API 采用 Rust + Axum 的路由分层方式：

- 路由处理位于 API crate 的 `routes/objects.rs`。
- 身份网关、动作、拒绝原因、所有权和转换风险判定位于内核 `qms-kernel` 的 `gate.rs`、`workflow.rs` 和 `objects.rs`。
- JSON Schema 校验器位于 `qms-kernel` 的 `schema.rs`，仅支持确定性子集。
- 数据持久化使用 Postgres，迁移位于 `migrations/20261205000003_object_records.sql`，包含对象记录表、不可变修订表和行级隔离策略。
- 端到端行为在测试中明确收敛，可作为规范参考。

```mermaid
graph TB
    Client["客户端"] --> Api["Axum 路由<br/>objects.rs"]
    Api --> Auth["认证与会话上下文<br/>mod.rs"]
    Api --> Registry["对象注册表<br/>kernel/objects.rs"]
    Api --> Workflow["工作流校验<br/>kernel/workflow.rs"]
    Api --> Storage["Postgres 存储<br/>object_records.sql"]
    Workflow --> Gate["身份与门控<br/>kernel/gate.rs"]
    Api --> Schema["Schema 校验器<br/>kernel/schema.rs"]
```

**图表来源**
- [objects.rs:1-30](file://crates/qms-api/src/routes/objects.rs#L1-L30)
- [objects.rs:400-440](file://crates/qms-api/src/routes/objects.rs#L400-L440)
- [objects.rs:551-720](file://crates/qms-api/src/routes/objects.rs#L551-L720)
- [mod.rs:1-20](file://crates/qms-api/src/routes/mod.rs#L1-L20)
- [objects.rs:1-60](file://crates/qms-kernel/src/objects.rs#L1-L60)
- [workflow.rs:1-35](file://crates/qms-kernel/src/workflow.rs#L1-L35)
- [gate.rs:1-35](file://crates/qms-kernel/src/gate.rs#L1-L35)
- [object_records.sql:1-52](file://migrations/20261205000003_object_records.sql#L1-L52)

**章节来源**
- [objects.rs:1-30](file://crates/qms-api/src/routes/objects.rs#L1-L30)
- [mod.rs:1-20](file://crates/qms-api/src/routes/mod.rs#L1-L20)
- [objects.rs:1-60](file://crates/qms-kernel/src/objects.rs#L1-L60)

## 核心组件

### 对象注册表

`ObjectContract` 是单一事实来源，每个条目包含名称、版本号、描述、源系统白名单、状态集合、初始状态、转移对、必填字段、特征和 JSON Schema 工厂函数。注册表同时声明对象的实现状态：`IMPLEMENTED` 表示当前构建具备可执行工作流，`REGISTERED_ONLY` 表示仅在契约层面登记。

| 字段 | 含义 |
|---|---|
| name | 对象业务名称，对应 URL 段 `object_type` |
| version | 契约版本 |
| description | 人类可读说明 |
| source_systems | 允许的源系统白名单 |
| states | 合法状态值 |
| initial_state | 创建后初始状态 |
| transitions | 有序转移对 |
| required_fields | 创建时必填字段 |
| traits | 对象特征标签 |
| workflow_status | 是否在当前构建中实现 |
| schema | 返回创建载荷的 Schema 对象 |

注册表中包含的对象按顺序包括 QualityEvent、ContainmentAction、ProblemSolving、RecallCase、ChangeControl、ControlledDocument、TrainingRecord、RiskItem、InspectionSpec、AuditCase、ComplianceParty、ProductReference、LotGenealogy、EvidenceSnapshot。

**章节来源**
- [objects.rs:1-60](file://crates/qms-kernel/src/objects.rs#L1-L60)
- [objects.rs:1-60](file://crates/qms-api/src/routes/objects.rs#L1-L60)

### 工作流与所有权

`Ownership` 决定谁可以创建对象：

- `QmsOwned` 默认由人类写入，创建动作为 `WRITE_RECORD`。
- `SOURCE_OWNED` 仅接受源系统镜像。

高风险过渡在 `HIGH_RISK_TRANSITIONS` 中声明，例如变更控制批准、生效、关闭，风险评估接受与关闭，审计案例关闭，检验规范的签发或升级。高风险动作必须通过 G2/G3 身份门，并且通常需要人类签名。

`check_create` 与 `check_transition` 是工作流的核心：

- 创建检查会验证未知对象、未实现的工作流、所有者与主体身份、缺失字段、源系统绑定、源系统白名单。
- 过渡检查会验证 from/to 是否在注册表中存在，是否满足高风险签名字段、领域守卫、训练关联、检验规范继承和审计发现关闭等规则。

| 守护代码 | 触发场景 |
|---|---|
| SIGNATURE_REQUIRED | 高风险转移缺少人类签名 |
| REQUIRED_FIELDS_MISSING | 创建载荷缺少必填字段 |
| SOURCE_BINDING_REQUIRED | 源系统对象缺少源系统绑定 |
| ILLEGAL_TRANSITION | 不允许的状态转移 |
| RISK_ACCEPTANCE_REASON_REQUIRED | 接受风险缺少原因 |
| TRAINING_INCOMPLETE | 变更有效性缺少合格训练 |
| SPEC_SUCCESSOR_REQUIRED | 升版缺少有效后继规范 |
| AUDIT_FINDINGS_OPEN | 审计关闭仍有开放发现 |

**章节来源**
- [workflow.rs:1-35](file://crates/qms-kernel/src/workflow.rs#L1-L35)
- [workflow.rs:200-320](file://crates/qms-kernel/src/workflow.rs#L200-L320)
- [workflow.rs:320-435](file://crates/qms-kernel/src/workflow.rs#L320-L435)

### 身份与网关

平台只认识三种主体身份：

- HUMAN
- AGENT
- SYSTEM

可用动作包括 Read、WriteRecord、CreateAiDraft、RecordSourceFact、IssueContainmentCommand、AcknowledgeCommand、ApproveEffectiveness、Sign、CloseRecord、Release、StartRecall、ConfigureRetention、ApproveDisposal、SubmitRegulatoryReport、ManagePartyBinding。

网关约束如下：

- G0：受授权读取。
- G1：Agent 只能创建 AI_DRAFTED。
- G2：仅限预授权确定型操作；大模型不能停机、不能谎称扣留成功。
- G3：高风险签署与审批必须由人类完成。

网关拒绝会产生稳定机器码，如 `Unauthenticated`、`InsufficientGate`、`AgentHighRiskRejected`、`SystemNotPermitted`、`HumanNotPermitted`、`SourceSystemNotAllowed` 等。API 层把拒绝映射到 `UNAUTHORIZED` 或 `FORBIDDEN`，并通过安全审计保留证据。

**章节来源**
- [gate.rs:1-35](file://crates/qms-kernel/src/gate.rs#L1-L35)
- [gate.rs:80-200](file://crates/qms-kernel/src/gate.rs#L80-L200)
- [mod.rs:95-200](file://crates/qms-api/src/routes/mod.rs#L95-L200)

### Schema 校验器

Schema 校验器采用失败关闭设计，只允许明确的 JSON Schema Draft 2020-12 子集，支持的构造包括 `type`、`required`、`properties`、`additionalProperties`、`items`、`minItems`、`maxItems`、`enum`、`const`、最小最大范围、`format`、`$defs`、`$ref`、`oneOf`、`anyOf`、`allOf`。未被列出的关键字会直接编译错误，避免隐式接受不安全格式。

支持的数据类型包括 object、array、string、integer、number、boolean、null；支持的 format 包括 uuid、date-time、date。

**章节来源**
- [schema.rs:1-35](file://crates/qms-kernel/src/schema.rs#L1-L35)
- [schema.rs:36-110](file://crates/qms-kernel/src/schema.rs#L36-L110)

## 架构总览

下面的序列图展示一个典型的高质量对象创建流程。它覆盖请求解析、注册表查找、创建动作授权、事务内校验、审计、外发事件和响应渲染。

```mermaid
sequenceDiagram
    participant C as "客户端"
    participant R as "Axum 路由<br/>objects.rs"
    participant A as "鉴权层<br/>mod.rs"
    participant W as "工作流引擎<br/>workflow.rs"
    participant O as "注册表<br/>objects.rs"
    participant D as "数据库<br/>object_records.sql"

    C->>R: "POST /api/v1/objects/{object_type}/records"
    R->>O: "查找对象合约"
    O-->>R: "ObjectContract"
    R->>A: "校验 create_action"
    A-->>R: "授权结果"
    R->>W: "check_create(actor, object_type, payload)"
    W-->>R: "通过或缺失字段"
    R->>D: "插入 object_records"
    R->>D: "写入 revision 版本 1"
    R->>D: "写入审计和外发事件"
    R-->>C: "201 CREATED + 记录摘要"
```

**图表来源**
- [objects.rs:400-520](file://crates/qms-api/src/routes/objects.rs#L400-L520)
- [workflow.rs:210-290](file://crates/qms-kernel/src/workflow.rs#L210-L290)
- [mod.rs:120-200](file://crates/qms-api/src/routes/mod.rs#L120-L200)
- [object_records.sql:1-40](file://migrations/20261205000003_object_records.sql#L1-L40)

## 详细端点说明

### GET /api/v1/objects

**目的**  
返回当前注册的完整对象清单，包括所有权、初始状态、工作流状态、create_action、状态集合、转移表和每个转移所需的签名语义。这是客户端动态生成表单、导航、门限提示和 Schema 的基础。

**认证**  
需要有效会话；端点内部会对每个对象暴露足够的契约元信息，但列表本身仍应受常规权限控制。

**请求参数**  
无路径参数或查询参数。

**成功响应 200**

| 字段 | 类型 | 说明 |
|---|---|---|
| total | integer | 注册对象数量 |
| items | array | 注册对象列表 |
| items[].name | string | 对象名称 |
| items[].version | string | 契约版本 |
| items[].description | string | 对象描述 |
| items[].ownership | string | `QMS_OWNED` 或 `SOURCE_OWNED` |
| items[].create_action | string | 创建所需动作 |
| items[].source_systems | array\<string\> | 允许的源系统 |
| items[].states | array\<string\> | 允许状态 |
| items[].initial_state | string | 初始状态 |
| items[].transitions | array | 转移表 |
| items[].transitions[].from | string | 起始状态 |
| items[].transitions[].to | string | 目标状态 |
| items[].transitions[].action | string | 转移所需动作 |
| items[].transitions[].requires_signature | boolean | 是否需要签名 |
| items[].transitions[].signing_meaning | string \| null | APPROVAL、RELEASE、CLOSE 或 null |
| items[].required_fields | array\<string\> | 必填字段 |
| items[].traits | array\<string\> | 特征标签 |
| items[].schema | object | JSON Schema 文档 |

**失败响应**

| HTTP | 错误码 | 场景 |
|---|---|---|
| 401 | UNAUTHENTICATED | 未认证 |
| 403 | FORBIDDEN | 无访问资源能力 |

**curl 示例**

```text
curl --request GET \
  --url https://host/api/v1/objects \
  --header "Authorization: Bearer <token>"
```

**相关测试约定**  
测试断言总数为 14，且每个条目的 `workflow_status` 为 IMPLEMENTED；同时验证 ChangeControl 的所有权、创建动作、批准转移动作和 `requires_signature`，并验证 TrainingRecord 的所有权和 `RECORD_SOURCE_FACT` 创建动作。

**章节来源**
- [objects.rs:1-30](file://crates/qms-api/src/routes/objects.rs#L1-L30)
- [objects.rs:400-440](file://crates/qms-api/src/routes/objects.rs#L400-L440)
- [objects.rs:40-120](file://crates/qms-kernel/src/objects.rs#L40-L120)
- [objects.rs:1-200](file://crates/qms-api/tests/object_workflows.rs#L1-L200)

### POST /api/v1/objects/{object_type}/records

**目的**  
根据注册表创建工作记录。对象类型、初始状态、允许状态、必填字段都来自契约，不来自请求体。

**路径参数**

| 参数 | 类型 | 说明 |
|---|---|---|
| object_type | string | 注册对象名，例如 QualityEvent、ComplianceParty、ProductReference |

**请求体**

| 字段 | 类型 | 是否必须 | 说明 |
|---|---|---|---|
| <contract fields> | any | 视 contract.required_fields | 业务字段由对象合约决定 |
| linked_refs | array | 可选 | 关联引用数组 |
| linked_refs[] | object | 视数组项 | 至少含 `object_type` 和 `id` |
| dry_run | boolean | 可选 | 若为 true 则仅返回拟态结果 |
| reason | string | 可选 | 服务端保留字段，通常用于后续修改 |
| payload_patch | object | 可选 | 仅适用于修订和过渡场景 |
| source_system | string | 源系统拥有对象时为必需 | 必须在对象的 source_systems 白名单中 |
| source_record_ref | string | 源系统拥有对象时为必需 | 上游源记录标识 |

请求体会剥离保留键 `linked_refs`、`dry_run`、`reason`、`payload_patch`，剩余部分成为 `payload`。

**成功响应 201**

| 字段 | 类型 | 说明 |
|---|---|---|
| id | string | UUID |
| tenant_id | string | 租户 ID |
| object_type | string | 对象类型 |
| status | string | 由契约给出的初始状态 |
| version | integer | 创建版本 1 |
| payload | object | 清洗后的业务载荷 |
| linked_refs | array | 经过校验的关联引用 |
| source_system | string \| null | 源系统镜像来源 |
| source_record_ref | string \| null | 上游记录引用 |
| created_by_actor_id | string | 创建者 Actor |
| created_by_kind | string | HUMAN、AGENT 或 SYSTEM |
| created_at | string | UTC 时间戳 |
| updated_at | string | UTC 时间戳 |

dry_run 模式下返回相同骨架，但状态码为 200，额外携带 `dry_run` 标志。

**错误响应**

| HTTP | 错误码 | 说明 |
|---|---|---|
| 401 | UNAUTHENTICATED | 缺少认证 |
| 403 | FORBIDDEN | 无 WriteRecord 或 RecordSourceFact 权限 |
| 404 | OBJECT_UNKNOWN | object_type 未注册 |
| 422 | REQUIRED_FIELDS_MISSING | 缺少必填字段，details.fields 列出字段名 |
| 422 | SOURCE_BINDING_REQUIRED | 源系统对象缺少 or 源系统不在白名单 |
| 409 | ILLEGAL_TRANSITION | 对象工作流未在构建中实现或进入非法状态 |
| 409 | GUARD_CODE | 自定义工作流守护错误码 |

**幂等性-key 语义**  
对象记录 API 并不天然复用源记录 API 的幂等指纹机制。调用方若需要外部幂等保护，应在调用框架侧进行重试去重。真正的幂等指纹方案绑定 HTTP 方法、路径和原始请求体字节，并由独立的源记录流程使用。

**curl 示例（创建 QMS 自有对象）**

```text
curl --request POST \
  --url https://host/api/v1/objects/QualityEvent/records \
  --header "Content-Type: application/json" \
  --header "Authorization: Bearer <token>" \
  --data '{"title":"温度超差","severity":"SEVERITY_MEDIUM","site_id":"SITE-A","status":"OPEN","origin":"ERP"}'
```

**curl 示例（创建源系统拥有对象）**

```text
curl --request POST \
  --url https://host/api/v1/objects/ProductReference/records \
  --header "Content-Type: application/json" \
  --header "Authorization: Bearer <token>" \
  --data '{
    "product_ref":"P-100",
    "name":"输液袋",
    "status":"ACTIVE",
    "source_system":"MES",
    "source_record_ref":"MES-P-100"
  }'
```

**curl 示例（干跑模式）**

```text
curl --request POST \
  --url https://host/api/v1/objects/QualityEvent/records \
  --header "Content-Type: application/json" \
  --header "Authorization: Bearer <token>" \
  --data '{"title":"待验证事件","severity":"SEVERITY_LOW","site_id":"SITE-A","status":"AI_DRAFTED","origin":"MES","dry_run":true}'
```

**章节来源**
- [objects.rs:440-520](file://crates/qms-api/src/routes/objects.rs#L440-L520)
- [workflow.rs:210-290](file://crates/qms-kernel/src/workflow.rs#L210-L290)
- [workflow.rs:1-35](file://crates/qms-kernel/src/workflow.rs#L1-L35)
- [idempotency.rs:1-18](file://crates/qms-kernel/src/idempotency.rs#L1-L18)
- [object_workflows.rs:1-200](file://crates/qms-api/tests/object_workflows.rs#L1-L200)

### GET /api/v1/objects/{object_type}/records

**目的**  
以租户维度列出某对象类型的最新记录，默认返回最多 100 条，最多 1000 条。

**路径参数**

| 参数 | 类型 | 说明 |
|---|---|---|
| object_type | string | 注册对象名 |

**查询参数**

| 参数 | 类型 | 说明 |
|---|---|---|
| limit | integer | 返回上限，最小 1、最大 1000，默认 100 |

**成功响应 200**

| 字段 | 类型 | 说明 |
|---|---|---|
| items | array | 记录条目 |
| total | integer | 本次返回的项目数 |
| items[].id | string | UUID |
| items[].tenant_id | string | 租户 ID |
| items[].object_type | string | 对象类型 |
| items[].status | string | 当前状态 |
| items[].version | integer | 版本 |
| items[].payload | object | 业务载荷 |
| items[].linked_refs | array | 关联引用 |
| items[].source_system | string \| null | 源系统来源 |
| items[].source_record_ref | string \| null | 上游记录标识 |
| items[].created_by_actor_id | string | 创建者 |
| items[].created_by_kind | string | HUMAN、AGENT、SYSTEM |
| items[].created_at | string | 创建时间 |
| items[].updated_at | string | 更新时间 |

**失败响应**

| HTTP | 错误码 | 说明 |
|---|---|---|
| 404 | OBJECT_UNKNOWN | object_type 未注册 |
| 401 | UNAUTHENTICATED | 未认证 |
| 403 | FORBIDDEN | 缺少 Read 权限 |

**curl 示例**

```text
curl --request GET \
  --url "https://host/api/v1/objects/QualityEvent/records?limit=200" \
  --header "Authorization: Bearer <token>"
```

**章节来源**
- [objects.rs:520-550](file://crates/qms-api/src/routes/objects.rs#L520-L550)

### GET /api/v1/objects/{object_type}/records/{id}

**目的**  
返回单个记录的当前快照以及其修订历史、签名记录。该接口是审计、合规追溯和 UI 详情面板的主要数据来源。

**路径参数**

| 参数 | 类型 | 说明 |
|---|---|---|
| object_type | string | 注册对象名 |
| id | string | UUID |

**成功响应 200**

| 字段 | 类型 | 说明 |
|---|---|---|
| id | string | UUID |
| tenant_id | string | 租户 ID |
| object_type | string | 对象类型 |
| status | string | 当前状态 |
| version | integer | 当前版本 |
| payload | object | 最新业务载荷 |
| linked_refs | array | 最新关联引用 |
| source_system | string \| null | 源系统来源 |
| source_record_ref | string \| null | 上游记录标识 |
| created_by_actor_id | string | 创建者 |
| created_by_kind | string | 创建主体类别 |
| created_at | string | 创建时间 |
| updated_at | string | 更新时间 |
| revisions | array | 按 version 升序排列的历史 |
| signatures | array | 按 signed_at 升序排列的签名 |

revisions 每项包含 version、status、payload、reason、changed_by_actor_id、changed_by_kind、created_at。signatures 每项包含 id、object_version、signer_actor_id、signer_kind、signing_meaning、record_digest、signed_at。

**失败响应**

| HTTP | 错误码 | 说明 |
|---|---|---|
| 404 | OBJECT_UNKNOWN | object_type 未注册 |
| 404 | OBJECT_RECORD_NOT_FOUND | 本租户下不存在该记录 |
| 401 | UNAUTHENTICATED | 未认证 |
| 403 | FORBIDDEN | 缺少带对象 ID 的读取授权 |

**curl 示例**

```text
curl --request GET \
  --url "https://host/api/v1/objects/QualityEvent/records/<uuid>" \
  --header "Authorization: Bearer <token>"
```

**章节来源**
- [objects.rs:550-590](file://crates/qms-api/src/routes/objects.rs#L550-L590)

### PATCH /api/v1/objects/{object_type}/records/{id}

**目的**  
在 ETag 保护下进行幂等修订。修订不会改变状态，也不会推进工作流状态机，但会递增 version、追加 revision 并记录审计。

**路径参数**

| 参数 | 类型 | 说明 |
|---|---|---|
| object_type | string | 注册对象名 |
| id | string | UUID |

**请求头**

| 头 | 类型 | 说明 |
|---|---|---|
| If-Match | string | 当前 version 字符串，可为带引号或未带引号的纯数字 |

If-Match 为空时跳过并发冲突检查；与服务器版本不一致时返回 409 VERSION_MISMATCH。

**请求体**

| 字段 | 类型 | 是否必须 | 说明 |
|---|---|---|---|
| reason | string | 是 | 修订原因 |
| dry_run | boolean | 可选 | 干跑时返回合并后的载荷和链接 |
| <fields> | any | 视对象合约 | 与现有 payload 做浅合并 |
| linked_refs | array | 可选 | 传入时重新校验，不传时沿用旧值 |

**成功响应 200**

响应结构与 record detail 相同，但 version 已递增，payload 已合并，并新增一条 reason 为修订原因的 revision。

**失败响应**

| HTTP | 错误码 | 说明 |
|---|---|---|
| 404 | OBJECT_UNKNOWN | object_type 未注册 |
| 404 | OBJECT_RECORD_NOT_FOUND | 记录不存在 |
| 409 | VERSION_MISMATCH | If-Match 与当前 version 不一致 |
| 422 | REQUIRED_FIELDS_MISSING | 合并后的载荷缺少必填字段 |
| 403 | FORBIDDEN | 缺少写权限 |

**curl 示例**

```text
curl --request PATCH \
  --url "https://host/api/v1/objects/QualityEvent/records/<uuid>" \
  --header "Content-Type: application/json" \
  --header "If-Match: 1" \
  --header "Authorization: Bearer <token>" \
  --data '{
    "reason":"补充证据",
    "evidence_id":"EVI-0001"
  }'
```

**curl 示例（干跑）**

```text
curl --request PATCH \
  --url "https://host/api/v1/objects/QualityEvent/records/<uuid>" \
  --header "Content-Type: application/json" \
  --header "If-Match: 1" \
  --header "Authorization: Bearer <token>" \
  --data '{"reason":"试算修订","payload_patch":{"notes":"测试"},"dry_run":true}'
```

**版本递增规则**  
修订使用“当前版本 + 1”。修订不会自动改写状态；只有过渡端点和签名端点才会将新状态作为修订条目写入。

**章节来源**
- [objects.rs:551-720](file://crates/qms-api/src/routes/objects.rs#L551-L720)

### POST /api/v1/objects/{object_type}/records/{id}/transition

**目的**  
推动对象从 from 状态移动到 to 状态。状态合法性由注册表决定；动作、签名要求和守卫由工作流引擎决定。

**路径参数**

| 参数 | 类型 | 说明 |
|---|---|---|
| object_type | string | 注册对象名 |
| id | string | UUID |

**请求体**

| 字段 | 类型 | 是否必须 | 说明 |
|---|---|---|---|
| to_state | string | 是 | 目标状态 |
| reason | string | 是 | 转移原因 |
| payload_patch | object | 可选 | 与现有 payload 浅合并 |
| linked_refs | array | 可选 | 传入时重新校验；不传沿用旧值 |
| dry_run | boolean | 可选 | 干跑模式 |

**成功响应 200**

响应是当前记录的最新快照，包含新的 status、version、payload 和新增的 revision。dry_run 模式返回 200，额外携带 `planned_state`，不写库。

**失败响应**

| HTTP | 错误码 | 说明 |
|---|---|---|
| 404 | OBJECT_UNKNOWN | object_type 未注册 |
| 404 | OBJECT_RECORD_NOT_FOUND | 记录不存在 |
| 409 | ILLEGAL_TRANSITION | from→to 不在注册表允许转移中 |
| 409 | SIGNATURE_REQUIRED | 高风险转移缺少人类签名 |
| 409 | GUARD_CODE | 领域守卫失败，例如 TRAINING_INCOMPLETE、SPEC_SUCCESSOR_INVALID |
| 403 | FORBIDDEN | 动作不匹配或角色不足 |
| 401 | UNAUTHENTICATED | 未认证 |

**Gate 检查过程**

```mermaid
flowchart TD
    Start(["开始 transition"]) --> Load["加载当前记录和计划转移"]
    Load --> Action["计算 transition_action"]
    Action --> Gate{"通过身份门?"}
    Gate -->|"否"| Deny["返回网关拒绝"]
    Gate -->|"是"| Resolve["解析 linked_refs"]
    Resolve --> Check["check_transition 校验转移"]
    Check --> Valid{"转移有效?"}
    Valid -->|"否"| Guard["返回守护错误"]
    Valid -->|"是"| Dry{"是否 dry_run"}
    Dry -->|"是"| Plan["返回 planned_state"]
    Dry -->|"否"| Apply["更新状态并提交 revision"]
    Apply --> Event["写入审计和外发事件"]
    Event --> End(["返回新记录"])
```

**图表来源**
- [objects.rs:720-830](file://crates/qms-api/src/routes/objects.rs#L720-L830)
- [workflow.rs:290-380](file://crates/qms-kernel/src/workflow.rs#L290-L380)

**curl 示例**

```text
curl --request POST \
  --url "https://host/api/v1/objects/QualityEvent/records/<uuid>/transition" \
  --header "Content-Type: application/json" \
  --header "Authorization: Bearer <token>" \
  --data '{
    "to_state":"CONTAINMENT_IN_PROGRESS",
    "reason":"启动现场遏制",
    "reason":"启动处置"
  }'
```

**curl 示例（dry_run）**

```text
curl --request POST \
  --url "https://host/api/v1/objects/QualityEvent/records/<uuid>/transition" \
  --header "Content-Type: application/json" \
  --header "Authorization: Bearer <token>" \
  --data '{"to_state":"INVESTIGATION","reason":"仅模拟","dry_run":true}'
```

**章节来源**
- [objects.rs:720-830](file://crates/qms-api/src/routes/objects.rs#L720-L830)
- [workflow.rs:290-380](file://crates/qms-kernel/src/workflow.rs#L290-L380)

### POST /api/v1/objects/{object_type}/records/{id}/esign

**目的**  
专供人类主体进行高价值电子签名。签名本身与可选状态变更发生在同一次事务中；即使没有 `to_state`，也会创建签名、审计记录并返回记录摘要。

**路径参数**

| 参数 | 类型 | 说明 |
|---|---|---|
| object_type | string | 注册对象名 |
| id | string | UUID |

**请求体**

| 字段 | 类型 | 是否必须 | 说明 |
|---|---|---|---|
| password | string | 是 | 二次密码核验，绑定当前 actor |
| signing_meaning | string | 是 | APPROVAL、RELEASE、CLOSE 之一 |
| to_state | string | 可选 | 若给出，则先计划并校验一条高风险转移 |
| reason | string | 可选 | 默认值为 signed |
| dry_run | boolean | 可选 | 只计算拟态状态 |

**成功响应 200**

| 字段 | 类型 | 说明 |
|---|---|---|
| id | string | UUID |
| tenant_id | string | 租户 ID |
| object_type | string | 对象类型 |
| status | string | 当前状态 |
| version | integer | 新版本 |
| payload | object | 最终载荷 |
| linked_refs | array | 最终关联引用 |
| signature | object | 仅落盘后返回 |
| signature.id | string | 签名 ID |
| signature.signing_meaning | string | APPROVAL、RELEASE 或 CLOSE |
| signature.record_digest | string | 记录规范摘要 |
| signature.object_version | integer | 签名对应的对象版本 |

如果给出 `to_state` 并且该转移需要签名，`signing_meaning` 必须与转移要求的语义一致；否则返回 409 或 422，具体取决于冲突语义差异。

**失败响应**

| HTTP | 错误码 | 说明 |
|---|---|---|
| 400 | VALIDATION_ERROR | signing_meaning 无法解析 |
| 401 | UNAUTHENTICATED | 未认证 |
| 403 | FORBIDDEN | 无 Sign、Release 或 CloseRecord 权限 |
| 409 | SIGNATURE_NOT_APPLICABLE | 给定 to_state 不需要签名 |
| 422 | GUARD_ERROR | 签名语义与转移要求不一致或缺少守卫条件 |
| 500 | INTERNAL | 载荷规范摘要计算失败 |

**esigned 流程**

```mermaid
sequenceDiagram
    participant C as "客户端"
    participant H as "esign 处理器"
    participant P as "密码校验"
    participant W as "工作流引擎"
    participant S as "存储层"

    C->>H: "POST .../records/{id}/esign"
    H->>H: "解析 signing_meaning 和可选 to_state"
    H->>W: "根据 to_state 计算 transition_action"
    W-->>H: "需要的高风险动作"
    H->>P: "verify_actor_password(password)"
    P-->>H: "二次认证成功"
    H->>H: "校验签名语义是否与转移一致"
    H->>W: "check_transition(..., signature_present=true)"
    W-->>H: "通过或守卫错误"
    H->>S: "计算记录摘要并写入审计"
    H->>S: "插入 signatures 记录"
    H->>S: "如需转移则应用 transition"
    H-->>C: "200 新记录加 signature"
```

**图表来源**
- [objects.rs:830-990](file://crates/qms-api/src/routes/objects.rs#L830-L990)
- [workflow.rs:330-435](file://crates/qms-kernel/src/workflow.rs#L330-L435)

**curl 示例**

```text
curl --request POST \
  --url "https://host/api/v1/objects/ChangeControl/records/<uuid>/esign" \
  --header "Content-Type: application/json" \
  --header "Authorization: Bearer <token>" \
  --data '{
    "password":"<human_password>",
    "signing_meaning":"APPROVAL",
    "to_state":"APPROVED",
    "reason":"质量负责人批准"
  }'
```

**curl 示例（仅签名、不变更状态）**

```text
curl --request POST \
  --url "https://host/api/v1/objects/RiskItem/records/<uuid>/esign" \
  --header "Content-Type: application/json" \
  --header "Authorization: Bearer <token>" \
  --data '{"password":"<human_password>","signing_meaning":"CLOSE","reason":"已完成归档"}'
```

**章节来源**
- [objects.rs:830-990](file://crates/qms-api/src/routes/objects.rs#L830-L990)
- [workflow.rs:330-435](file://crates/qms-kernel/src/workflow.rs#L330-L435)

## 依赖分析

```mermaid
graph LR
    Route["路由 objects.rs"] --> Contract["对象合约 objects.rs"]
    Route --> Workflow["工作流 workflow.rs"]
    Workflow --> Gate["门控 gate.rs"]
    Route --> Store["存储 object_records.sql"]
    Route --> Schema["schema.rs"]
    Route --> Idem["幂等指纹 idempotency.rs"]
```

**图表来源**
- [objects.rs:1-30](file://crates/qms-api/src/routes/objects.rs#L1-L30)
- [objects.rs:40-120](file://crates/qms-kernel/src/objects.rs#L40-L120)
- [workflow.rs:1-35](file://crates/qms-kernel/src/workflow.rs#L1-L35)
- [gate.rs:80-200](file://crates/qms-kernel/src/gate.rs#L80-L200)
- [object_records.sql:1-52](file://migrations/20261205000003_object_records.sql#L1-L52)
- [schema.rs:1-35](file://crates/qms-kernel/src/schema.rs#L1-L35)
- [idempotency.rs:1-18](file://crates/qms-kernel/src/idempotency.rs#L1-L18)

对象命名到后端 Schema 的映射关系如下：

| object_type | 所属类别 | 典型初始状态 | 创建动作 | 典型领域 |
|---|---|---|---|---|
| QualityEvent | QMS 自有 | AI_DRAFTED | WRITE_RECORD | 质量事件 |
| ContainmentAction | QMS 自有 | PENDING | WRITE_RECORD | 临时遏制 |
| ProblemSolving | QMS 自有 | DRAFT 或等价开发状态 | WRITE_RECORD | 问题解决 |
| RecallCase | QMS 自有 | DRAFT 或等价开发状态 | WRITE_RECORD | 召回 |
| ComplianceParty | 源系统拥有 | ACTIVE 或等价 | RECORD_SOURCE_FACT | 合规参与方 |
| ProductReference | 源系统拥有 | ACTIVE 或等价 | RECORD_SOURCE_FACT | 产品主数据 |
| TrainingRecord | 源系统拥有 | DRAFT 或等价 | RECORD_SOURCE_FACT | 培训记录 |
| InspectionSpec | QMS 自有 | DRAFT | WRITE_RECORD | 检验规范 |
| AuditCase | QMS 自有 | DRAFT 或等价 | WRITE_RECORD | 审计案例 |
| RiskItem | QMS 自有 | ASSESSED | WRITE_RECORD | 风险项 |
| ChangeControl | QMS 自有 | UNDER_REVIEW 或 DRAFT | WRITE_RECORD | 变更控制 |
| ControlledDocument | QMS 自有 | DRAFT 或等价 | WRITE_RECORD | 受控文档 |
| LotGenealogy | 源系统拥有 | ACTIVE 或等价 | RECORD_SOURCE_FACT | 批谱系 |
| EvidenceSnapshot | QMS 自有 | 快照定义状态 | WRITE_RECORD | 证据快照 |

**章节来源**
- [objects.rs:1-120](file://crates/qms-kernel/src/objects.rs#L1-L120)
- [objects.rs:40-120](file://crates/qms-api/src/routes/objects.rs#L40-L120)
- [workflow.rs:1-35](file://crates/qms-kernel/src/workflow.rs#L1-L35)

## 性能考虑

- 列表默认限制为 100，最大 1000，应避免无限分页导致查询膨胀。
- 列表按 `created_at DESC` 排序，底层索引已覆盖 `tenant_id`、`object_type`、`created_at`。
- 详情页在单次事务内读取记录、revision 和签名三项，尽量减少往返。
- 修订和过渡均在同一事务中更新状态、追加 revision 并写审计与 outbox，原子性强但锁持有时间与业务负载有关。
- dry_run 会在校验完成后提前回滚，适合前端预览，不建议在高频循环中使用。
- 幂等指纹会把方法、路径和请求体拼接后求 SM3 哈希；对于超大请求体应谨慎选择传输粒度，必要时在上游分批。

[本节为一般性能建议，不直接分析具体代码行]

## 故障排查指南

| 症状 | 可能原因 | 排查要点 |
|---|---|---|
| 404 OBJECT_UNKNOWN | object_type 未注册或大小写不一致 | 先用 GET `/api/v1/objects` 确认名称 |
| 404 OBJECT_RECORD_NOT_FOUND | 记录属于其他租户或 id 无效 | 确认 tenant、object_type、UUID |
| 422 REQUIRED_FIELDS_MISSING | 契约 required_fields 未满足 | 查看 details.fields 字段数组 |
| 422 SOURCE_BINDING_REQUIRED | 源系统对象缺少 source_system/source_record_ref | 核对对象注册的 source_systems |
| 409 VERSION_MISMATCH | PATCH 的 If-Match 不等于当前 version | 先 GET 详情再提交 |
| 409 ILLEGAL_TRANSITION | to_state 不在 from 的允许转移中 | 用 GET `/api/v1/objects` 查看 transitions |
| 409 SIGNATURE_REQUIRED | 高风险转移未附带签名 | 改用 /esign，并确保 human 主体 |
| 409 SIGNATURE_NOT_APPLICABLE | esign 的 to_state 不需要签名 | 改用 transition 端点 |
| 403 FORBIDDEN | 身份类别不符合动作要求 | 检查 Actor 的 Gate、roles、source_systems |
| 401 UNAUTHENTICATED | 令牌失效或未传递 | 检查 Authorization 头部 |
| 重复写入产生第二条记录 | 调用端未做上层去重 | 结合业务幂等键与消息队列幂等 |

调试推荐顺序：

1. 先调用 GET `/api/v1/objects` 确认对象契约与 transitions。
2. 用 GET 详情拿到真实 version，再发起 PATCH 或 transition。
3. 对高风险动作先用 dry_run 判断拟态结果。
4. 对 /esign，先确认 signing_meaning 与高风险转移要求一致。
5. 失败响应中的 `details`、`code`、`message` 直接指导修复方向。

**章节来源**
- [objects.rs:20-50](file://crates/qms-api/src/routes/objects.rs#L20-L50)
- [objects.rs:400-590](file://crates/qms-api/src/routes/objects.rs#L400-L590)
- [workflow.rs:290-435](file://crates/qms-kernel/src/workflow.rs#L290-L435)

## 结论

通用对象模型 API 以注册表为中心，把“什么是合法对象”“谁能创建”“怎样转移”“何时要签名”集中在内核合约与工作流模块中。REST 端点负责协议编排、租户隔离、认证门限、契约校验、事务边界和审计追踪。对象类型通过名称精确映射到 `ObjectContract`，从而让 QualityEvent、ContainmentAction、ProblemSolving、RecallCase、ComplianceParty、ProductReference 等共享同一套契约语言。

实践上应优先依赖 GET `/api/v1/objects` 生成的契约文档，使用 version 与 domain guard 做稳健升级，对高风险动作使用 `/esign`，并通过 dry_run 降低联调成本。对于大规模同步场景，应结合上游消息幂等与请求指纹策略，避免在对象记录层引入额外的幂等副作用。

[本节为总结性内容，不包含新的源码引用]