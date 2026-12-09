# 对象记录 CRUD API 与工作流编排

<cite>
**本文引用的文件**   
- [objects.rs](file://crates/qms-api/src/routes/objects.rs)
- [mod.rs](file://crates/qms-api/src/routes/mod.rs)
- [error.rs](file://crates/qms-api/src/error.rs)
- [objects.rs](file://crates/qms-kernel/src/objects.rs)
- [workflow.rs](file://crates/qms-kernel/src/workflow.rs)
- [idempotency.rs](file://crates/qms-kernel/src/idempotency.rs)
- [object_records.sql](file://migrations/20261205000003_object_records.sql)
- [objects.ts](file://apps/web/src/shared/api/objects.ts)
- [wire.ts](file://apps/web/src/shared/api/wire.ts)
- [client.ts](file://apps/web/src/shared/api/client.ts)
- [ObjectsSection.tsx](file://apps/web/src/features/objects/ObjectsSection.tsx)
- [objects.ts](file://apps/web/src/features/objects/objects.ts)
- [idempotency-scope.spec.ts](file://apps/web/e2e/idempotency-scope.spec.ts)
</cite>

## 目录
1. [文档目的与范围](#文档目的与范围)
2. [接口总览与调用约定](#接口总览与调用约定)
3. [请求体、响应体与 Wire 层映射](#请求体响应体与-wire-层映射)
4. [幂等键与 dry_run 语义](#幂等键与-dry_run-语义)
5. [保留字段剥离规则](#保留字段剥离规则)
6. [四个操作的完整调用流程](#四个操作的完整调用流程)
7. [错误码与语义映射表](#错误码与语义映射表)
8. [业务键映射设计](#业务键映射设计)
9. [关联引用校验与深合并](#关联引用校验与深合并)
10. [前端 ObjectsApi 封装](#前端-objectsapi-封装)
11. [curl 示例](#curl-示例)
12. [常见问题排查](#常见问题排查)

### 文档目的与范围

本文说明对象记录 CRUD 与工作流编排的 HTTP 接口、Wire 层类型、后端路由函数、内核契约、事务语义以及前端 `ObjectsApi` 封装。目标读者包括直接调用接口的系统集成者、需要理解状态流转的质量安全负责人，以及维护前端对象页面的开发者。

核心要点：

- `GET /api/v1/objects` 返回注册表中的对象契约，是对象类型、状态机、必需字段和所有权模型的权威来源。
- `POST /api/v1/objects/{type}/records` 创建基础对象记录；`PATCH` 用于增量修订；`POST .../records/{id}/transition` 处理工作流状态切换；`POST .../records/{id}/esign` 处理签名并可选推进状态。
- `linked_refs`、`dry_run`、`reason`、`payload_patch` 属于信封或运行时参数，不会进入持久化的 `payload`。
- `createRecord`、`reviseRecord`、`transitionRecord`、`esignRecord` 四个操作共享保留字段剥离、工作流检查、审计日志与 Outbox 事件机制。
- `business_key` 由对象类型决定，默认回退到 `title`。
- 所有错误统一使用 `code`、`message`、`details`、`request_id` 信封，但仅成功响应体经过 Zod schema 校验；失败响应的结构以服务端错误转换为优先。

### 接口总览与调用约定

| HTTP 方法 | URL 模式 | 主要职责 | 成功状态码 | 典型错误状态码 |
|---|---|---|---:|---:|
| GET | `/api/v1/objects` | 列出全部注册的 object type 契约 | 200 | 未认证、租户不可用 |
| GET | `/api/v1/objects/{type}/records?limit=N` | 分页列出指定类型的对象记录 | 200 | 未知类型、权限不足 |
| GET | `/api/v1/objects/{type}/records/{id}` | 获取单条记录、版本历史与签名 | 200 | 404、类型不匹配 |
| POST | `/api/v1/objects/{type}/records` | 创建记录、可选 dry_run | 201 或 200 | 404、422、412、409、500 |
| PATCH | `/api/v1/objects/{type}/records/{id}` | 修订 payload 与 linked_refs，可 dry_run | 200 | 404、422、412、409、500 |
| POST | `/api/v1/objects/{type}/records/{id}/transition` | 检查工作流转换并可执行 | 200 | 422、412、409、403、500 |
| POST | `/api/v1/objects/{type}/records/{id}/esign` | 重认证、签名并可选推进状态 | 200 | 422、412、409、403、500 |

通用约束：

- 所有写操作都需要有效的 Bearer Token。
- 读操作在单条记录场景需要资源级授权。
- `revision` 通过 `If-Match` 头实现乐观锁；缺失时允许更新，值不一致时返回 `VERSION_MISMATCH`。
- `Idempotency-Key` 由客户端提供；相同键与同一路径、同一路径体组合在服务端生成稳定指纹。
- `dry_run: true` 只计算预期结果，不提交事务，也不消耗幂等键。

```mermaid
graph TB
    Client["前端 ObjectsApi<br/>或外部系统"] --> Router["Axum 路由处理器"]
    Router --> Contract["对象契约注册表"]
    Router --> Workflow["工作流与 Gate 校验"]
    Router --> DB["object_records<br/>object_record_revisions"]
    Router --> Audit["审计日志"]
    Router --> Outbox["Outbox 事件队列"]
    Router --> Signature["signatures 签名表"]
    Client --> Idempotency["幂等键指纹"]
```

**图表来源**   
- [objects.rs:1-40](file://crates/qms-api/src/routes/objects.rs#L1-L40)
- [objects.rs:450-610](file://crates/qms-api/src/routes/objects.rs#L450-L610)
- [objects.rs:860-990](file://crates/qms-api/src/routes/objects.rs#L860-L990)

**本节源文件**   
- [objects.rs:320-370](file://crates/qms-api/src/routes/objects.rs#L320-L370)
- [objects.rs:420-460](file://crates/qms-api/src/routes/objects.rs#L420-L460)
- [objects.rs:500-560](file://crates/qms-api/src/routes/objects.rs#L500-L560)
- [mod.rs:270-285](file://crates/qms-api/src/routes/mod.rs#L270-L285)

### 请求体、响应体与 Wire 层映射

#### 对象契约查询

`GET /api/v1/objects` 返回 `items` 数组和 `total`。

| JSON 键 | 前端类型键 | 说明 |
|---|---|---|
| `name` | `name` | 对象名，如 `TrainingRecord` |
| `version` | — | 契约版本 |
| `description` | `description` | 人类可读描述 |
| `workflow_status` | `workflowStatus` | `IMPLEMENTED` 或 `REGISTERED_ONLY` |
| `ownership` | `ownership` | `QMS_OWNED` 或 `SOURCE_OWNED` |
| `create_action` | `createAction` | 创建动作 |
| `source_systems` | `sourceSystems` | 允许的源系统 |
| `states` | `states` | 已注册状态 |
| `initial_state` | `initialState` | 初始状态 |
| `transitions` | `transitions` | 转换数组 |
| `required_fields` | `requiredFields` | 创建时必须存在的字段 |
| `schema` | — | OpenAPI schema |
| `transitions[].from` | `ObjectTransition.from` | 源状态 |
| `transitions[].to` | `ObjectTransition.to` | 目标状态 |
| `transitions[].action` | `ObjectTransition.action` | 转换动作 |
| `transitions[].requires_signature` | `ObjectTransition.requiresSignature` | 是否需签名 |
| `transitions[].signing_meaning` | `ObjectTransition.signingMeaning` | 空时表示无需签名 |

#### 对象记录详情

`GET /api/v1/objects/{type}/records/{id}` 返回单条记录及扩展信息。

| JSON 键 | 前端类型键 | 类型 | 说明 |
|---|---|---|---|
| `id` | `id` | string | 记录 UUID |
| `tenant_id` | — | string | 租户 ID |
| `object_type` | `objectType` | string | 对象类型 |
| `status` | `status` | string | 当前工作流状态 |
| `version` | `version` | number | 当前版本 |
| `payload` | `payload` | object | 业务字段 JSON |
| `linked_refs` | `linkedRefs` | array | 已关联的对象引用 |
| `source_system` | `sourceSystem` | string \| null | 源系统 |
| `source_record_ref` | `sourceRecordRef` | string \| null | 源记录引用 |
| `created_by_actor_id` | — | UUID | 创建人标识 |
| `created_by_kind` | `createdByKind` | string | 执行人角色类型 |
| `created_at` | — | datetime | 创建时间 |
| `updated_at` | — | datetime | 更新时间 |
| `revisions` | — | array | 追加式版本历史 |
| `signatures` | — | array | 对该记录的所有签名 |

每个 revision 包含 `version`、`status`、`payload`、`reason`、`changed_by_actor_id`、`changed_by_kind`、`created_at`。每个 signature 包含 `id`、`object_version`、`signer_actor_id`、`signer_kind`、`signing_meaning`、`record_digest`、`signed_at`。

前端 `ObjectRecord` 把 `linked_refs` 转换为 `{ objectType, id }` 结构，并把 optional 的 `revisions`、`signatures` 转为数组，缺省时作为空数组返回。

#### 关键请求体

| 接口 | 必填键 | 可选键 |
|---|---|---|
| 创建记录 | `object_type`（URL）、`payload`（传入） | `linked_refs`、`dry_run` |
| 修订记录 | `reason` | `payload_patch`、`linked_refs`、`dry_run` |
| 转换记录 | `to_state`、`reason` | `payload_patch`、`linked_refs`、`dry_run` |
| 电子签章 | `password`、`signing_meaning` | `to_state`、`reason`、`payload_patch`、`linked_refs`、`dry_run` |

注意：前端 `createRecord` 会把 `dry_run: false` 附加到实际 body；调用方也可以在请求体中显式设置 `dry_run`，后端以请求体布尔值为准。

**本节源文件**   
- [objects.rs:1-100](file://crates/qms-api/src/routes/objects.rs#L1-L100)
- [objects.rs:320-370](file://crates/qms-api/src/routes/objects.rs#L320-L370)
- [objects.rs:450-610](file://crates/qms-api/src/routes/objects.rs#L450-L610)
- [wire.ts:232-303](file://apps/web/src/shared/api/wire.ts#L232-L303)
- [objects.ts:24-120](file://apps/web/src/shared/api/objects.ts#L24-L120)

### 幂等键与 dry_run 语义

#### 幂等键

后端对幂等的判定基于 HTTP 方法、URL 路径和原始 body 字节三元组。内核的 `fingerprint` 函数先把方法写入缓冲区，然后写入换行、路径、再写入 body 字节，最后输出 SM3 十六进制字符串。

这意味着：

- 相同 key + 相同 method + 相同 path + 相同 body 字节被视为同一幂等操作。
- body 内容变化会改变指纹，从而被识别为重复使用不同负载的冲突。
- 具体到 source records 的 e2e 测试要求：相同 key 且负载一致时返回 201 并标记 `replayed`；相同 key 但负载不同时返回 409，错误码为 `IDEMPOTENCY_KEY_CONFLICT`，并产生 SECURITY 分类的安全审计事件。

#### dry_run

后端以 `dry_run` 字段是否存在且为 true 来判定预览模式。四个写接口都读取该字段：

| 操作 | dry_run 行为 | 返回值差异 |
|---|---|---|
| createRecord | 生成 id、status、version 1、payload 和 linked_refs，但不写库 | 200，body 含 `dry_run: true` |
| reviseRecord | 合并 payload、验证 linked_refs、检查必需字段，但不更新 | 200，返回原记录，覆盖 `payload`、`linked_refs` 并添加 `dry_run: true` |
| transitionRecord | 解析计划，但不上新版本号 | 200，返回原记录，增加 `planned_state` 与 `dry_run: true` |
| esignRecord | 验证密码、签名字义和工作流，但不插入签名 | 200，返回原记录，增加 `planned_state` 与 `dry_run: true` |

dry_run 不提交事务，也不会消耗幂等键。e2e 测试期望干跑后不产生审计记录、不写入数据库行，并且幂等键仍可被真实写复用。

```mermaid
flowchart TD
    Start["收到请求"] --> Body["解析 JSON body"]
    Body --> DryRun{"dry_run 为 true？"}
    DryRun -->|"否"| Persist["执行业务提交"]
    DryRun -->|"是"| Plan["计算预期结果"]
    Plan --> NoCommit["仅回滚事务"]
    NoCommit --> DryResponse["返回 200 并带上 dry_run"]
    Persist --> Response["返回实际记录"]
```

**图表来源**   
- [idempotency.rs:1-18](file://crates/qms-kernel/src/idempotency.rs#L1-L18)
- [mod.rs:277-285](file://crates/qms-api/src/routes/mod.rs#L277-L285)
- [objects.rs:500-560](file://crates/qms-api/src/routes/objects.rs#L500-L560)
- [objects.rs:620-710](file://crates/qms-api/src/routes/objects.rs#L620-L710)
- [objects.rs:750-830](file://crates/qms-api/src/routes/objects.rs#L750-L830)
- [objects.rs:860-940](file://crates/qms-api/src/routes/objects.rs#L860-L940)

**本节源文件**   
- [idempotency.rs:1-18](file://crates/qms-kernel/src/idempotency.rs#L1-L18)
- [mod.rs:277-285](file://crates/qms-api/src/routes/mod.rs#L277-L285)
- [idempotency-scope.spec.ts:38-106](file://apps/web/e2e/idempotency-scope.spec.ts#L38-L106)

### 保留字段剥离规则

后端定义了以下保留键：

- `linked_refs`
- `dry_run`
- `reason`
- `payload_patch`

`payload_from_body` 遍历请求体对象，跳过这些保留键，将剩余字段插入纯 payload 映射。这样 `reason` 只用于修订或转换原因，`payload_patch` 只用于补丁合并，`linked_refs` 单独校验并持久化，`dry_run` 只控制执行模式。

需要注意：

- `createRecord` 本身使用 URL 中的 `object_type`，而不是 payload 里的 `object_type`。
- 创建或修订的 payload 必须通过内核的 `check_create` 校验，否则触发 `REQUIRED_FIELDS_MISSING` 或网关拒绝。
- `payload_patch` 不是 payload 的一部分，因此不会被复制到 `payload`。
- 如果业务逻辑要求 `source_system` 或 `source_record_ref`，它们仍可从 payload 中读取；部分类型还依赖 `status` 存在于 schema 中，但业务页面不会让用户直接填写 `status`。

**本节源文件**   
- [objects.rs:20-30](file://crates/qms-api/src/routes/objects.rs#L20-L30)
- [objects.rs:140-165](file://crates/qms-api/src/routes/objects.rs#L140-L165)

### 四个操作的完整调用流程

#### createRecord

1. 根据 URL 的 `object_type` 加载对象契约。
2. 解析 JSON body。
3. 剥离出 `payload`，并从原 body 读取 `dry_run` 和 `linked_refs`。
4. 鉴权：QMS 拥有类型需要 `WriteRecord`；Source 拥有类型需要 `RecordSourceFact`。
5. 校验 `linked_refs`。
6. 调用 `check_create` 校验 actor、必需字段与工作流规则。
7. 生成新 UUID，确定初始状态。
8. dry_run 路径返回模拟 id、版本、状态和 payload。
9. 持久化记录、插入 version 1 的 revision、写入 OBJECT_RECORD_CREATED 审计日志和 Outbox 事件。
10. 返回 201 完整记录。

```mermaid
sequenceDiagram
    participant Client as "调用方"
    participant Route as "create_record"
    participant Kernel as "check_create"
    participant Tx as "租户事务"
    participant DB as "object_records"
    participant Audit as "审计日志"
    participant Queue as "Outbox"

    Client->>Route: "POST /objects/type/records"
    Route->>Route: "解析 payload 与 linked_refs"
    Route->>Tx: "开始租户事务"
    Route->>Kernel: "检查创建规则"
    Kernel-->>Route: "通过或缺失字段"
    Route->>DB: "插入记录并提交"
    Route->>Audit: "记录创建审计"
    Route->>Queue: "投递 qms.object_record.created"
    Route-->>Client: "201 ObjectRecord"
```

**图表来源**   
- [objects.rs:450-560](file://crates/qms-api/src/routes/objects.rs#L450-L560)
- [workflow.rs:100-140](file://crates/qms-kernel/src/workflow.rs#L100-L140)

#### reviseRecord

1. 加载契约并解析 UUID。
2. 从 body 取 `reason`。
3. 加载现有记录，并用 `If-Match` 进行版本匹配。
4. 对 payload 做浅合并，`payload_patch` 覆盖同名键。
5. 若提供 `linked_refs`，则校验并替换；否则保留旧值。
6. 再次运行 `check_create`，确保修订后的 payload 满足契约。
7. dry_run 返回预计 payload 和 linked_refs。
8. 真实写入新版本、revision 和审计日志。
9. 返回最新记录。

#### transitionRecord

1. 必填 `to_state` 和 `reason`。
2. `plan_transition` 读取当前记录、status、version、payload，并按 `payload_patch` 生成计划。
3. 按 `(object, from, to)` 选取转换动作，并进行资源级授权。
4. 解析 `linked_refs` 引用形成 `LinkedRecord`。
5. `check_transition` 执行 gate、身份守卫、业务 guard 校验。
6. dry_run 返回 `planned_state`，不修改记录。
7. 真实提交后更新 status、payload、linked_refs、version。
8. 追加 `OBJECT_RECORD_TRANSITIONED` 审计和 `qms.object_record.transitioned` Outbox 事件。
9. 返回最新记录。

#### esignRecord

1. 必填 `password` 和 `signing_meaning`。
2. 可选 `to_state`、`reason`、`payload_patch`、`linked_refs`、`dry_run`。
3. 若提供 `to_state`，则先生成转换计划并检查该转换是否接受签名；不接受时返回 `SIGNATURE_NOT_APPLICABLE`。
4. 鉴权：有 plan 时按转换动作鉴权，否则按 `Sign` 鉴权。
5. 重新验证 Actor 密码。
6. 若存在 plan，构造 `signature_present: true` 的 TransitionRequest，完成 gate 校验。
7. 计算 canonical payload 哈希，写入审计记录和签名行。
8. 如有 plan，继续应用状态转换。
9. dry_run 返回 `planned_state` 与 dry_run 标记。
10. 返回记录，并在真实路径中添加 `signature`。

```mermaid
flowchart TD
    Request["esign_record"] --> Parse["解析 password<br/>signing_meaning<br/>optional to_state"]
    Parse --> Plan{"是否提供 to_state？"}
    Plan -->|"是"| TransitionPlan["plan_transition"]
    Plan -->|"否"| Auth
    TransitionPlan --> Action["选择转换动作"]
    Action --> Auth["Actor 鉴权"]
    Auth --> Verify["verify_actor_password"]
    Verify --> Meaning{"plan 是否存在？"}
    Meaning -->|"是"| CheckTransition["check_transition 带签名标志"]
    Meaning -->|"否"| Digest
    CheckTransition --> Digest["生成记录 digest"]
    Digest --> DryCheck{"dry_run？"}
    DryCheck -->|"是"| DryResponse["返回 planned_state"]
    DryCheck -->|"否"| WriteSig["写入审计和签名"]
    WriteSig --> Apply{"是否有计划？"}
    Apply -->|"是"| TransitionApply["apply_transition"]
    Apply -->|"否"| Render["渲染记录"]
    TransitionApply --> Render
    Render --> Response["返回含 signature 的记录"]
```

**图表来源**   
- [objects.rs:860-990](file://crates/qms-api/src/routes/objects.rs#L860-L990)

**本节源文件**   
- [objects.rs:450-560](file://crates/qms-api/src/routes/objects.rs#L450-L560)
- [objects.rs:620-710](file://crates/qms-api/src/routes/objects.rs#L620-L710)
- [objects.rs:712-855](file://crates/qms-api/src/routes/objects.rs#L712-L855)
- [objects.rs:860-990](file://crates/qms-api/src/routes/objects.rs#L860-L990)
- [workflow.rs:90-160](file://crates/qms-kernel/src/workflow.rs#L90-L160)

### 错误码与语义映射表

#### WorkflowError 映射

| 内核错误 | HTTP 状态码 | 错误码 | 说明 |
|---|---:|---|---|
| `UnknownObject` | 404 | `OBJECT_UNKNOWN` | `object_type` 不在注册表 |
| `RequiredFieldsMissing` | 422 | `REQUIRED_FIELDS_MISSING` | 带 `fields` 明细 |
| `SourceBindingRequired` | 422 | `SOURCE_BINDING_REQUIRED` | 缺少 source binding |
| `GuardFailed` 且 code 为 `SIGNATURE_REQUIRED` | 412 | `SIGNATURE_REQUIRED` | 必需签名但未提供 |
| `Gate(denial)` | 401 或 403 | denial.code | 认证失败、委托拒绝、资格阻断等 |
| 其他 WorkflowError | 409 | error.code | 非法转换等通用工作流冲突 |

#### 验证与数据库错误

| 错误来源 | HTTP 状态码 | 错误码 | 说明 |
|---|---:|---|---|
| `VALIDATION_FAILED` | 422 | `VALIDATION_FAILED` | 必填字段、JSON、UUID、`linked_refs` 格式等 |
| `VERSION_MISMATCH` | 409 | `VERSION_MISMATCH` | `If-Match` 与当前版本不一致 |
| `LINKED_REF_INVALID` | 422 | `LINKED_REF_INVALID` | 引用不存在于本租户或类型不匹配 |
| `OBJECT_RECORD_NOT_FOUND` | 404 | `OBJECT_RECORD_NOT_FOUND` | 记录不存在 |
| `DATABASE_ERROR` | 500 | `DATABASE_ERROR` | SQL 异常或约束失败 |
| `INTERNAL_ERROR` | 500 | `INTERNAL_ERROR` | 内部错误 |

错误统一返回 `{ code, message, details, request_id }` 信封，其中 `request_id` 由中间件注入。成功响应由前端 Zod schema 校验；前端无法解析成功响应时会抛出通用合约错误。

**本节源文件**   
- [objects.rs:24-55](file://crates/qms-api/src/routes/objects.rs#L24-L55)
- [error.rs:1-121](file://crates/qms-api/src/error.rs#L1-L121)
- [workflow.rs:90-140](file://crates/qms-kernel/src/workflow.rs#L90-L140)
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)

### 业务键映射设计

后端 `business_key` 负责把对象实例映射成一个人类可读的业务键。规则如下：

| 对象类型 | business_key |
|---|---|
| `TrainingRecord` | `employee_ref` |
| `InspectionSpec` | `spec_no` |
| `ComplianceParty` | `party_name` |
| `ProductReference` | `product_ref` |
| `LotGenealogy` | `lot_ref` |
| 其他类型 | `title` |

如果对应字段不存在、不是字符串，或为空字符串，则降级为空字符串。这个 key 主要用于辅助 guard 和其他业务组件显示“某个对象是哪一条记录”。

前端采用等价但更简单的实现：`recordLabel(record)` 使用相同的 `BUSINESS_KEY_FIELDS` 映射；找不到值或值非字符串时回退到 `record.id`。这对 UI 列表展示很重要，因为即使业务字段缺失，用户仍然能区分记录。

**本节源文件**   
- [objects.rs:100-115](file://crates/qms-api/src/routes/objects.rs#L100-L115)
- [objects.ts:1-48](file://apps/web/src/features/objects/objects.ts#L1-L48)

### 关联引用校验与深合并

#### linked_refs 校验

`validate_linked_refs` 要求 `linked_refs` 是数组，并对每项强制要求：

- `object_type` 必须是字符串。
- `id` 必须是 UUID。
- 该 UUID 必须存在于本租户的 `object_records`。
- 存储的 `object_type` 必须与传入的 `object_type` 一致，否则会返回 `LINKED_REF_INVALID`。

无效项不会静默忽略，而是立即拒绝整个请求。

#### resolve_linked

`resolve_linked` 较宽松：

- 若不是数组，直接返回空结果。
- `object_type`、`id` 缺失时跳过该项。
- UUID 解析失败时跳过。
- 行不存在时跳过。
- 存储的 `object_type` 与请求不一致时跳过。
- 成功后返回 `LinkedRecord`，包含记录的 `id`、`object_type`、`status`、`business_key` 和 `version_label`。

这使转换 guard 只能看到已经校验过的有效引用。

#### merge_patch 深合并

目前 `merge_patch` 是**浅合并**。它克隆已有 payload 对象，然后逐个替换来自 patch 的同名 key。这意味着嵌套对象会被整体覆盖，而不是递归合并。前端 `parsePayloadPatch` 会保证 patch 是普通对象而非数组或 null，但这不改变后端浅合并的语义。

调用方如果需要完整覆盖一个子对象，应把整个子对象放入 patch，而不是只发送个别子字段。

#### version_label

`version_label` 优先读取 payload 中的 `version` 字符串；如果不存在，则回退到数据库持久化的数字 version。转换过程中，版本号通过 `new_version = version + 1` 生成并写入数据库。

**本节源文件**   
- [objects.rs:140-175](file://crates/qms-api/src/routes/objects.rs#L140-L175)
- [objects.rs:200-290](file://crates/qms-api/src/routes/objects.rs#L200-L290)
- [objects.rs:640-690](file://crates/qms-api/src/routes/objects.rs#L640-L690)

### 前端 ObjectsApi 封装

前端导出以下类型：

| 类型 | 用途 |
|---|---|
| `ObjectTransition` | `{ from, to, action, requiresSignature, signingMeaning }` |
| `ObjectContractSummary` | 契约摘要，供前端构建可用转换 |
| `ObjectLinkedRef` | `{ objectType, id }` |
| `ObjectRecordRevision` | 历史记录条目 |
| `ObjectSignature` | 签名条目 |
| `ObjectRecord` | 对象记录主模型 |
| `CreateObjectRecordInput` | 创建输入 |
| `ReviseObjectRecordInput` | 修订输入 |
| `TransitionObjectRecordInput` | 状态转换输入 |
| `EsignObjectRecordInput` | 电子签章输入 |
| `ObjectsApi` | 七个公开方法的统一接口 |

#### availableTransitions

该函数过滤契约中 `from === record.status` 的转换，因此只能展示与当前状态匹配的下一步动作。

#### recordLabel

`recordLabel` 先按对象类型查找 business key 字段，再读取 `payload[field]`。只有非空字符串才返回，否则返回 `record.id`。这与后端 `business_key` 的语义基本一致，但前端回退策略更偏向 UI 可用性。

#### PayloadPatchError

`parsePayloadPatch` 的行为是：

- 空文本返回 `undefined`，表示不携带 patch。
- JSON 解析失败时抛出 `PayloadPatchError`，翻译键为 `objects.patchInvalidJson`。
- 解析结果不是对象、是 `null` 或数组时抛出 `PayloadPatchError`，翻译键为 `objects.patchMustBeObject`。

UI 层捕获该错误后显示特定翻译消息，而不是显示网络错误。

#### createRecords 与幂等键

`createObjectsApi.createRecord` 使用 `crypto.randomUUID()` 生成 idempotency key，并将 `dry_run: false` 加入 body。最终通过 `client.request` 发送。

`client.ts` 会将 `Idempotency-Key` 和 `If-Match` 加入请求头，把 body 序列化为 JSON，并设置 `Content-Type: application/json`。HTTP 失败路径会尝试解析错误信封；解析失败时使用 `INVALID_ERROR_ENVELOPE`。成功响应没有 schema 时会抛错，解析失败时会抛出前端合约错误。

**本节源文件**   
- [objects.ts:1-200](file://apps/web/src/shared/api/objects.ts#L1-L200)
- [objects.ts:1-48](file://apps/web/src/features/objects/objects.ts#L1-L48)
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)

### curl 示例

#### 列出对象契约

```bash
curl --location --request GET "$BASE_URL/api/v1/objects" \
  --header "Authorization: Bearer $TOKEN"
```

成功返回 `items` 和 `total`；失败返回 `{ code, message, details, request_id }`。

#### 列出某对象类型的记录

```bash
curl --location --get "$BASE_URL/api/v1/objects/TrainingRecord/records?limit=200" \
  --header "Authorization: Bearer $TOKEN"
```

#### 查看单条记录

```bash
curl --location --get "$BASE_URL/api/v1/objects/TrainingRecord/records/$RECORD_ID" \
  --header "Authorization: Bearer $TOKEN"
```

#### 创建记录

```bash
curl --location --request POST "$BASE_URL/api/v1/objects/TrainingRecord/records" \
  --header "Authorization: Bearer $TOKEN" \
  --header "Idempotency-Key: $UNIQUE_KEY" \
  --header "Content-Type: application/json" \
  --data '{
    "employee_ref": "EMP-123",
    "course_ref": "COURSE-A",
    "source_system": "HR",
    "dry_run": false
  }'
```

成功时返回 201；dry_run 成功返回 200 并包含 `dry_run: true`。

#### 修订记录

```bash
curl --location --request PATCH "$BASE_URL/api/v1/objects/TrainingRecord/records/$RECORD_ID" \
  --header "Authorization: Bearer $TOKEN" \
  --header "If-Match: \"$VERSION\"" \
  --header "Content-Type: application/json" \
  --data '{
    "reason": "补录培训结果",
    "payload_patch": { "course_result": "PASS" },
    "dry_run": false
  }'
```

`If-Match` 使用当前版本号，不加引号时可由外层 HTTP 客户端自动转义；后端会自动去除首尾引号比较。

#### 转换状态

```bash
curl --location --request POST "$BASE_URL/api/v1/objects/TrainingRecord/records/$RECORD_ID/transition" \
  --header "Authorization: Bearer $TOKEN" \
  --header "Content-Type: application/json" \
  --data '{
    "to_state": "COMPLETED",
    "reason": "完成培训评估",
    "payload_patch": {},
    "dry_run": false
  }'
```

如果转换需要签名，gate 可能返回 `SIGNATURE_REQUIRED`；此时应改用 `esign` 接口。

#### 电子签章

```bash
curl --location --request POST "$BASE_URL/api/v1/objects/TrainingRecord/records/$RECORD_ID/esign" \
  --header "Authorization: Bearer $TOKEN" \
  --header "Content-Type: application/json" \
  --data '{
    "password": "$ACTOR_PASSWORD",
    "signing_meaning": "approval",
    "to_state": "APPROVED",
    "reason": "质量批准",
    "payload_patch": {}
  }'
```

成功响应包含记录和一个 `signature` 对象；dry_run 响应不包含签名，只包含 `planned_state`。

**本节源文件**   
- [objects.ts:24-200](file://apps/web/src/shared/api/objects.ts#L24-L200)
- [objects.rs:450-560](file://crates/qms-api/src/routes/objects.rs#L450-L560)
- [objects.rs:620-710](file://crates/qms-api/src/routes/objects.rs#L620-L710)
- [objects.rs:750-990](file://crates/qms-api/src/routes/objects.rs#L750-L990)

### 常见问题排查

| 现象 | 可能原因 | 排查方向 |
|---|---|---|
| 返回 `OBJECT_UNKNOWN` | `object_type` 未在对象注册表中，或拼写错误 | 先调用 `GET /api/v1/objects` 确认名称 |
| 返回 `REQUIRED_FIELDS_MISSING` | payload 缺少契约要求的字段 | 对照 `required_fields` 和 `schema` |
| 返回 `SOURCE_BINDING_REQUIRED` | Source Owned 类型缺少 source binding | 查看 `SourceBindingRequired` 消息 |
| 返回 `SIGNATURE_REQUIRED` | 转换要求 G3 签名，却只调用了 transition | 改用 `esign` 并传正确 `signing_meaning` |
| 返回 `LINKED_REF_INVALID` | 引用 UUID 不存在、租户隔离命中失败或对象类型不一致 | 检查 `object_type` 与 `id` 是否与目标记录一致 |
| 返回 `VERSION_MISMATCH` | `If-Match` 与当前版本不一致 | 使用 `GET .../records/{id}` 的最新 version |
| 返回 `IDEMPOTENCY_KEY_CONFLICT` | 幂等键与之前的不同负载重复使用 | 更换唯一 key，或确保 key、method、path、body 完全一致 |
| dry_run 后数据库仍多出数据 | 代码走真实提交分支 | 检查 `is_dry_run` 是否被下游覆盖；确认 dry_run 分支在事务提交前返回 |
| 前端报错 `errors.contract` | 后端成功响应不符合 Zod schema | 查看 wire schema 与实际 JSON 的差异 |
| UI 显示 `patchInvalidJson` 或 `patchMustBeObject` | `payload_patch` 不是合法 JSON 对象 | 用 `parsePayloadPatch` 前做 JSON 校验 |
| `business_key` 显示空或 id | payload 中对应字段缺失或非字符串 | 检查业务字段是否创建完整 |

数据库层面，`object_records` 和 `object_record_revisions` 都有 row level security，tenant 隔离发生在数据库侧。新增 revision 时使用自增 version，并保证 `(object_record_id, version)` 唯一，避免同一记录的版本覆盖。

**本节源文件**   
- [objects.rs:200-290](file://crates/qms-api/src/routes/objects.rs#L200-L290)
- [objects.rs:290-350](file://crates/qms-api/src/routes/objects.rs#L290-L350)
- [error.rs:80-121](file://crates/qms-api/src/error.rs#L80-L121)
- [object_records.sql:1-52](file://migrations/20261205000003_object_records.sql#L1-L52)