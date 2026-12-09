# 委托制造协议与报告义务 API

<cite>
**本文档引用的文件**
- [contract_manufacturing.rs](file://crates/qms-api/src/routes/contract_manufacturing.rs)
- [contract_manufacturing.rs（内核）](file://crates/qms-kernel/src/contract_manufacturing.rs)
- [contract_manufacturing.sql](file://migrations/20261205000009_contract_manufacturing.sql)
- [contract_manufacturing.rs（接口测试）](file://crates/qms-api/tests/contract_manufacturing.rs)
- [contract-manufacturing.spec.ts（端到端测试）](file://apps/web/e2e/contract-manufacturing.spec.ts)
- [delegations.rs](file://crates/qms-api/src/routes/delegations.rs)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构定位](#项目结构定位)
3. [协议生命周期总览](#协议生命周期总览)
4. [接口清单与规范](#接口清单与规范)
5. [请求体与响应 Schema](#请求体与响应-schema)
6. [确认证据、报告义务与提交的前置条件](#确认证据报告义务与提交的前置条件)
7. [与委托、职责和附件接口的集成关系](#与委托职责和附件接口的集成关系)
8. [依赖与数据模型关系](#依赖与数据模型关系)
9. [性能与可重入性特征](#性能与可重入性特征)
10. [常见问题与排障建议](#常见问题与排障建议)
11. [结论](#结论)

## 简介

委托制造是监管审计中的重要业务对象：一份协议同时绑定委托方与受托方，双方各自拥有独立主体、各自确认证据并保留各自副本；合同或相关变更后，每方都要向自身所属的县级监管机构上报，且法定召回责任不能通过合同转移。

本规范覆盖以下能力：

- 创建委托制造协议
- 按租户查询协议列表
- 为协议确认证据并写入证据行
- 为协议生成报告义务并计算截止日期
- 提交报告义务以完成监管上报流程

文档中的 `/confirm-evidence` 应理解为“确认证据”操作。实际接口使用 `POST /api/v1/contract-manufacturing/agreements/{id}/evidence`；测试中对应的确认动作使用 `POST /api/v1/contract-manufacturing/agreements/{id}/confirmations`。两者均受同一份路由逻辑和数据表约束，只是职责划分清晰：`confirmations` 代表双方各自完成确认，`evidence` 代表记录协议证据材料。

## 项目结构定位

委托制造协议由三个层次共同实现：

| 层次 | 主要职责 | 关键文件 |
|---|---|---|
| HTTP 路由层 | 解析参数、鉴权、事务边界、审计事件、JSON 渲染 | [contract_manufacturing.rs](file://crates/qms-api/src/routes/contract_manufacturing.rs) |
| 领域内核层 | 角色枚举、工作日截止时间、报告状态、标签义务判定 | [contract_manufacturing.rs（内核）](file://crates/qms-kernel/src/contract_manufacturing.rs) |
| 持久化层 | 协议、绑定、确认、证据、报告义务表及行级隔离策略 | [contract_manufacturing.sql](file://migrations/20261205000009_contract_manufacturing.sql) |
| 行为验证层 | 接口测试与端到端自动化用例 | [contract_manufacturing.rs（接口测试）](file://crates/qms-api/tests/contract_manufacturing.rs)、[contract-manufacturing.spec.ts（端到端测试）](file://apps/web/e2e/contract-manufacturing.spec.ts) |

```mermaid
graph TB
    Client["外部调用方"] --> Router["委托制造协议路由"]
    Router --> Auth["十租户鉴权<br/>闸门控制"]
    Router --> Kernel["委托制造领域内核"]
    Router --> Tx["数据库事务"]
    Tx --> Agreements["合同协议表"]
    Tx --> Bindings["委托方受托方绑定表"]
    Tx --> Confirmations["双方确认表"]
    Tx --> Evidence["协议证据表"]
    Tx --> Obligations["报告义务表"]
    Kernel --> Deadline["工作日截止日期计算"]
    Kernel --> Status["报告状态判断"]
```

**图表来源**
- [contract_manufacturing.rs:201-500](file://crates/qms-api/src/routes/contract_manufacturing.rs#L201-L500)
- [contract_manufacturing.rs（内核）:1-153](file://crates/qms-kernel/src/contract_manufacturing.rs#L1-L153)
- [contract_manufacturing.sql:1-136](file://migrations/20261205000009_contract_manufacturing.sql#L1-L136)

**章节来源**
- [contract_manufacturing.rs:201-500](file://crates/qms-api/src/routes/contract_manufacturing.rs#L201-L500)
- [contract_manufacturing.rs（内核）:1-153](file://crates/qms-kernel/src/contract_manufacturing.rs#L1-L153)
- [contract_manufacturing.sql:1-136](file://migrations/20261205000009_contract_manufacturing.sql#L1-L136)

## 协议生命周期总览

一个委托制造协议的生命周期可以划分为六个阶段。

```mermaid
stateDiagram-v2
    [*] --> 草稿
    草稿 --> 已确认 : "委托方与受托方分别确认"
    已确认 --> 已结束 : "协议终止"
    草稿 --> 已结束 : "直接结束"
    note right of 草稿
        创建后立即处于草稿
        一方确认不改变状态
        另一方确认后状态变为已确认
    end note
    note right of 已确认
        报告义务仍处于待处理或逾期
        证据可继续补充
        协议进入稳定可追踪阶段
    end note
```

创建协议后，协议进入草稿状态。此时即使某一方已完成确认，协议也不会提前成为已确认状态；只有当委托方与受托方都以各自绑定角色完成确认后，协议状态才变更为已确认。

```mermaid
flowchart TD
    Start(["调用 confirmations"]) --> LoadAgreement["加载协议<br/>校验租户"]
    LoadAgreement --> CheckBound["校验调用者是否为指定一方"]
    CheckBound --> Already{"该角色已确认？"}
    Already -->|"是"| Conflict["返回冲突：PARTY_ALREADY_CONFIRMED"]
    Already -->|"否"| Insert["插入确认记录"]
    Insert --> Both{"是否两方均已确认"}
    Both -->|"是"| UpdateStatus["将协议升级为 CONFIRMED"]
    Both -->|"否"| KeepDraft["保持 DRAFT"]
    UpdateStatus --> Audit["写入审计日志"]
    KeepDraft --> Audit
    Audit --> Done(["返回确认结果"])
```

**图表来源**
- [contract_manufacturing.rs:501-700](file://crates/qms-api/src/routes/contract_manufacturing.rs#L501-L700)

**章节来源**
- [contract_manufacturing.rs:201-700](file://crates/qms-api/src/routes/contract_manufacturing.rs#L201-L700)
- [contract_manufacturing.rs（接口测试）:200-320](file://crates/qms-api/tests/contract_manufacturing.rs#L200-L320)

## 接口清单与规范

### POST /api/v1/contract-manufacturing/agreements

创建一份委托制造协议。

| 属性 | 取值 |
|---|---|
| HTTP 方法 | POST |
| URL | `/api/v1/contract-manufacturing/agreements` |
| 权限动作 | `ManagePartyBinding`，对象类型为 `CONTRACT_AGREEMENT` |
| 成功状态码 | `201 Created` |
| Dry-run 状态码 | `200 OK`，响应中包含 `dry_run: true` |
| 主键冲突 | `409 Conflict`，错误码 `CONTRACT_AGREEMENT_REF_EXISTS` |
| 必填字段 | `agreement_ref`、`quality_agreement_ref`、`contracted_at`、`principal`、`contractor` |

**请求体必填字段**

| 字段 | 类型 | 说明 |
|---|---|---|
| `agreement_ref` | 字符串 | 协议引用，同租户唯一 |
| `product_ref` | 可选字符串 | 产品引用 |
| `quality_agreement_ref` | 字符串 | 质量协议引用 |
| `contracted_at` | 时间戳 | 签约时间 |
| `principal.party_ref` | 字符串 | 委托方机构参考 |
| `principal.actor_id` | UUID | 委托方主体 ID |
| `contractor.party_ref` | 字符串 | 受托方机构参考 |
| `contractor.actor_id` | UUID | 受托方主体 ID |
| `contractual_recall_party` | 可选枚举 | 仅用于记录，不会改变法定召回责任 |
| `dry_run` | 布尔值 | 可选；`true` 时只返回预览且不写库 |

**重要规则**

- 同一主体的两个身份不能同时作为委托方和受托方，否则返回 `PARTY_ACTOR_CONFLICT`。
- 主体必须是非代理人的有效人类或源系统 actor；代理人绑定会失败并触发安全审计。
- 非授权用户访问时返回 `INSUFFICIENT_GATE`。
- 源系统直接调用时返回 `SYSTEM_NOT_PERMITTED`。
- Agent 令牌访问时返回 `AGENT_G3_REJECTED`。
- `contractual_recall_party` 只能取 `PRINCIPAL` 或 `CONTRACTOR`。

**示例 curl**

```bash
curl -X POST 'https://example.com/api/v1/contract-manufacturing/agreements' \
  -H 'Authorization: Bearer <token>' \
  -H 'Content-Type: application/json' \
  --data '{
    "agreement_ref": "CM-2026-0001",
    "product_ref": "PROD-CM-1",
    "quality_agreement_ref": "QA-2026-0001",
    "contracted_at": "2026-11-20T08:00:00Z",
    "principal": {
      "party_ref": "ENT-PRINCIPAL-A",
      "actor_id": "<director-actor-id>"
    },
    "contractor": {
      "party_ref": "ENT-CONTRACTOR-B",
      "actor_id": "<qa-actor-id>"
    }
  }'
```

**章节来源**
- [contract_manufacturing.rs:240-430](file://crates/qms-api/src/routes/contract_manufacturing.rs#L240-L430)
- [contract_manufacturing.rs（接口测试）:20-120](file://crates/qms-api/tests/contract_manufacturing.rs#L20-L120)
- [contract-manufacturing.spec.ts（端到端测试）:1-100](file://apps/web/e2e/contract-manufacturing.spec.ts#L1-L100)

### GET /api/v1/contract-manufacturing/agreements

列出当前租户内的委托制造协议。

| 属性 | 取值 |
|---|---|
| HTTP 方法 | GET |
| URL | `/api/v1/contract-manufacturing/agreements?limit=N` |
| 权限动作 | `Read`，对象类型为 `CONTRACT_AGREEMENT` |
| 默认 limit | 100 |
| 最大 limit | 500 |
| 成功状态码 | `200 OK` |

**响应结构**

```json
{
  "items": [
    {
      "id": "协议ID",
      "tenant_id": "租户ID",
      "agreement_ref": "协议引用",
      "product_ref": "产品引用",
      "quality_agreement_ref": "质量协议引用",
      "contracted_at": "签约时间",
      "contractual_recall_party": "协议中记录的召回约定",
      "recall_responsible_party": "PRINCIPAL",
      "contractual_recall_claim_honoured": false,
      "status": "DRAFT",
      "created_by_actor_id": "创建主体ID",
      "created_at": "创建时间"
    }
  ]
}
```

返回列表不包含绑定、确认、证据和报告义务详情。如需这些内容，请改用单条协议查询。

**示例 curl**

```bash
curl 'https://example.com/api/v1/contract-manufacturing/agreements?limit=100' \
  -H 'Authorization: Bearer <token>'
```

**章节来源**
- [contract_manufacturing.rs:430-470](file://crates/qms-api/src/routes/contract_manufacturing.rs#L430-L470)

### GET /api/v1/contract-manufacturing/agreements/{id}

获取单个协议的完整上下文。

| 属性 | 取值 |
|---|---|
| HTTP 方法 | GET |
| URL | `/api/v1/contract-manufacturing/agreements/{id}` |
| 权限动作 | `Read`，带资源级对象授权 |
| 协议不存在 | `404 Not Found`，错误码 `CONTRACT_AGREEMENT_NOT_FOUND` |
| 跨租户访问 | 同一错误码，不会暴露其他租户数据 |

**响应字段包含**

| 字段 | 含义 |
|---|---|
| `bindings` | 委托方与受托方的角色、机构参考和主体绑定 |
| `confirmations` | 每方确认记录及留存副本引用 |
| `evidence` | 本协议下的全部证据记录 |
| `report_obligations` | 每方的报告义务、截止日期和当前状态 |
| `both_parties_confirmed` | 是否两方都已确认 |
| `parties_without_report_obligation` | 尚未产生报告义务的一方角色数组 |
| `label_duty_basis` | 当前适用的标签义务依据 |

**示例 curl**

```bash
curl 'https://example.com/api/v1/contract-manufacturing/agreements/<agreement-id>' \
  -H 'Authorization: Bearer <token>'
```

**章节来源**
- [contract_manufacturing.rs:470-515](file://crates/qms-api/src/routes/contract_manufacturing.rs#L470-L515)

### POST /api/v1/contract-manufacturing/agreements/{id}/evidence

记录一份协议证据。该接口对应文档目标中的“确认证据”。

| 属性 | 取值 |
|---|---|
| HTTP 方法 | POST |
| URL | `/api/v1/contract-manufacturing/agreements/{id}/evidence` |
| 权限动作 | `WriteRecord`，对象类型为 `CONTRACT_AGREEMENT` |
| 成功状态码 | `201 Created` |
| Dry-run 状态码 | `200 OK`，响应中包含 `dry_run: true` |
| 主体未绑定 | `403 Forbidden`，错误码 `PARTY_NOT_BOUND` |
| 证据类型非法 | `400 Bad Request`，错误信息列明允许的证据种类 |
| 标签义务不允许延后 | `422 Unprocessable Entity`，错误码 `LABEL_DUTY_CANNOT_BE_DEFERRED` |

**请求体**

| 字段 | 类型 | 说明 |
|---|---|---|
| `evidence_kind` | 字符串 | 必须属于允许的八种证据类型之一 |
| `ref_id` | 字符串 | 证据编号或凭证号 |
| `version` | 可选字符串 | 证据版本；默认 `"1"` |
| `duty_basis` | 可选字符串 | 法规依据；`LABEL_REVIEW_VERSION` 时必填 |
| `dry_run` | 可选布尔值 | 是否只返回预览 |

允许的 `evidence_kind` 包括：

- `PARTY_QUALIFICATION`
- `QUALITY_AGREEMENT`
- `CONTRACT_REPORT`
- `LABEL_REVIEW_VERSION`
- `PRINCIPAL_SUPERVISION`
- `CONTRACTOR_PRODUCTION_INSPECTION`
- `CONTRACTOR_OUTGOING_INSPECTION`
- `RETENTION_SAMPLE`

证据的 `party_role` 不接受调用方填写，而是从绑定关系中推导。这保证证据始终归属真实承担义务的一方。

**示例 curl**

```bash
curl -X POST 'https://example.com/api/v1/contract-manufacturing/agreements/<agreement-id>/evidence' \
  -H 'Authorization: Bearer <token>' \
  -H 'Content-Type: application/json' \
  --data '{
    "evidence_kind": "PARTY_QUALIFICATION",
    "ref_id": "LIC-001",
    "version": "1"
  }'
```

**章节来源**
- [contract_manufacturing.rs:600-735](file://crates/qms-api/src/routes/contract_manufacturing.rs#L600-L735)
- [contract_manufacturing.rs（接口测试）:320-400](file://crates/qms-api/tests/contract_manufacturing.rs#L320-L400)
- [contract-manufacturing.spec.ts（端到端测试）:200-320](file://apps/web/e2e/contract-manufacturing.spec.ts#L200-L320)

### POST /api/v1/contract-manufacturing/agreements/{id}/confirmations

声明某一方的确认并提交留存副本引用。这是确认协议的关键入口。

| 属性 | 取值 |
|---|---|
| HTTP 方法 | POST |
| URL | `/api/v1/contract-manufacturing/agreements/{id}/confirmations` |
| 权限动作 | `ManagePartyBinding`，对象类型为 `CONTRACT_AGREEMENT` |
| 成功状态码 | `201 Created` |
| Dry-run 状态码 | `200 OK`，响应中包含 `dry_run: true` |
| 角色不一致 | `403 Forbidden`，错误码 `PARTY_ROLE_NOT_BOUND` |
| 重复确认 | `409 Conflict`，错误码 `PARTY_ALREADY_CONFIRMED` |

**请求体**

| 字段 | 类型 | 说明 |
|---|---|---|
| `party_role` | 字符串 | `PRINCIPAL` 或 `CONTRACTOR` |
| `retained_copy_ref` | 字符串 | 该方保留的副本引用 |
| `dry_run` | 可选布尔值 | 是否只返回预览 |

**语义要点**

- 同一角色的第二次确认会返回冲突。
- 一次确认不会立即把协议改为 `CONFIRMED`。
- 只有委托方和受托方都确认后，协议状态才会更新。
- 协议状态仍为 `DRAFT` 时可通过 `both_parties_confirmed` 字段观察进度。

**示例 curl**

```bash
curl -X POST 'https://example.com/api/v1/contract-manufacturing/agreements/<agreement-id>/confirmations' \
  -H 'Authorization: Bearer <token>' \
  -H 'Content-Type: application/json' \
  --data '{
    "party_role": "PRINCIPAL",
    "retained_copy_ref": "COPY-A-1"
  }'
```

**章节来源**
- [contract_manufacturing.rs:515-600](file://crates/qms-api/src/routes/contract_manufacturing.rs#L515-L600)
- [contract_manufacturing.rs（接口测试）:200-280](file://crates/qms-api/tests/contract_manufacturing.rs#L200-L280)

### POST /api/v1/contract-manufacturing/agreements/{id}/report-obligations

为协议上的某一侧生成监管报告义务。注意该路径在仓库中使用的复数形式为 `report-obligations`。

| 属性 | 取值 |
|---|---|
| HTTP 方法 | POST |
| URL | `/api/v1/contract-manufacturing/agreements/{id}/report-obligations` |
| 权限动作 | `ManagePartyBinding`，对象类型为 `CONTRACT_AGREEMENT` |
| 成功状态码 | `201 Created` |
| Dry-run 状态码 | `200 OK`，响应中包含 `dry_run: true` |

**请求体**

| 字段 | 类型 | 说明 |
|---|---|---|
| `party_role` | 字符串 | 需要履行报告义务的角色 |
| `regulator_ref` | 字符串 | 负责接收报告的监管方参考 |
| `change_kind` | 字符串 | 变更类型 |
| `change_at` | 时间戳 | 变更发生时间 |
| `holidays` | 日期字符串数组 | 可选；用于推迟截止日期 |
| `dry_run` | 可选布尔值 | 是否只返回预览 |

服务端会根据 `change_at` 与 `holidays` 计算 `due_at`，并向调用方返回：

| 响应字段 | 含义 |
|---|---|
| `id` | 报告义务 ID |
| `agreement_id` | 关联协议 ID |
| `party_role` | 报告义务所属角色 |
| `regulator_ref` | 监管方参考 |
| `change_kind` | 变更类型 |
| `change_at` | 变更时间 |
| `due_at` | 工作截止时间的当日 23:59:59 |
| `working_days` | 当前固定为 10 |
| `holidays` | 使用的节假日列表 |
| `status` | `PENDING`、`REPORTED` 或 `OVERDUE` |
| `report_ref` | 已提交时为报告编号 |
| `reported_at` | 已提交时为提交时间 |

**示例 curl**

```bash
curl -X POST 'https://example.com/api/v1/contract-manufacturing/agreements/<agreement-id>/report-obligations' \
  -H 'Authorization: Bearer <token>' \
  -H 'Content-Type: application/json' \
  --data '{
    "party_role": "PRINCIPAL",
    "regulator_ref": "REG-CN-A",
    "change_kind": "CONTRACT_CHANGE",
    "change_at": "2026-12-01T08:00:00Z",
    "holidays": [],
    "dry_run": false
  }'
```

**章节来源**
- [contract_manufacturing.rs:735-840](file://crates/qms-api/src/routes/contract_manufacturing.rs#L735-L840)
- [contract_manufacturing.rs（接口测试）:400-460](file://crates/qms-api/tests/contract_manufacturing.rs#L400-L460)

### POST /api/v1/contract-manufacturing/report-obligations/{id}/submit

提交已存在的报告义务，并标记其已经向监管方报送。该路径指向独立的 `regulatory_report_obligations` 资源。

| 属性 | 取值 |
|---|---|
| HTTP 方法 | POST |
| URL | `/api/v1/contract-manufacturing/report-obligations/{id}/submit` |
| 权限动作 | `SubmitRegulatoryReport`，对象类型为 `REGULATORY_REPORT_OBLIGATION` |
| 成功状态码 | `200 OK` |
| Dry-run 状态码 | `200 OK`，响应中包含 `dry_run: true` |
| 义务不存在 | `404 Not Found`，错误码 `REGULATORY_REPORT_OBLIGATION_NOT_FOUND` |
| 主体无权提交 | `403 Forbidden`，错误码 `PARTY_ROLE_NOT_BOUND` |
| 重复提交 | `409 Conflict`，错误码 `REGULATORY_REPORT_ALREADY_SUBMITTED` |
| Agent 令牌 | `403 Forbidden`，错误码 `AGENT_G3_REJECTED` |
| 源系统令牌 | `403 Forbidden`，错误码 `SYSTEM_NOT_PERMITTED` |

**请求体**

| 字段 | 类型 | 说明 |
|---|---|---|
| `report_ref` | 字符串 | 向监管方提交的报告编号 |
| `dry_run` | 可选布尔值 | 是否只返回预览 |

**提交后的最终状态含义**

- `reported_at` 被写入当前时间。
- `report_ref` 被写入本次提交编号。
- `reported_by_actor_id` 记录提交主体。
- `status` 显示为 `REPORTED`。
- 一旦提交，无论多晚都不能再次提交。
- 提交不改变协议自身的 `status`；协议状态由两份确认共同决定。

**示例 curl**

```bash
curl -X POST 'https://example.com/api/v1/contract-manufacturing/report-obligations/<obligation-id>/submit' \
  -H 'Authorization: Bearer <token>' \
  -H 'Content-Type: application/json' \
  --data '{
    "report_ref": "RPT-2026-0001",
    "dry_run": false
  }'
```

**章节来源**
- [contract_manufacturing.rs:840-975](file://crates/qms-api/src/routes/contract_manufacturing.rs#L840-L975)
- [contract_manufacturing.rs（接口测试）:460-505](file://crates/qms-api/tests/contract_manufacturing.rs#L460-L505)

### GET /api/v1/contract-manufacturing/report-obligations

列出当前租户的报告义务。

| 属性 | 取值 |
|---|---|
| HTTP 方法 | GET |
| URL | `/api/v1/contract-manufacturing/report-obligations?limit=N` |
| 权限动作 | `Read`，对象类型为 `REGULATORY_REPORT_OBLIGATION` |
| 默认排序 | 按 `due_at` 升序 |
| 成功状态码 | `200 OK` |

**示例 curl**

```bash
curl 'https://example.com/api/v1/contract-manufacturing/report-obligations?limit=100' \
  -H 'Authorization: Bearer <token>'
```

**章节来源**
- [contract_manufacturing.rs:840-890](file://crates/qms-api/src/routes/contract_manufacturing.rs#L840-L890)

## 请求体与响应 Schema

### 协议核心字段

```mermaid
erDiagram
  CONTRACT_AGREEMENTS ||--o{ CONTRACT_PARTY_BINDINGS : "拥有"
  CONTRACT_AGREEMENTS ||--o{ CONTRACT_CONFIRMATIONS : "经历确认"
  CONTRACT_AGREEMENTS ||--o{ CONTRACT_EVIDENCE : "积累证据"
  CONTRACT_AGREEMENTS ||--o{ REGULATORY_REPORT_OBLIGATIONS : "产生报告义务"

  CONTRACT_AGREEMENTS {
    uuid id PK
    uuid tenant_id FK
    text agreement_ref UK
    text product_ref
    text quality_agreement_ref
    timestamptz contracted_at
    text contractual_recall_party
    text status
    uuid created_by_actor_id
    timestamptz created_at
  }

  CONTRACT_PARTY_BINDINGS {
    uuid id PK
    uuid tenant_id FK
    uuid agreement_id FK
    text party_role
    text party_ref
    uuid actor_id
    timestamptz created_at
  }

  CONTRACT_CONFIRMATIONS {
    uuid id PK
    uuid tenant_id FK
    uuid agreement_id FK
    text party_role
    uuid actor_id
    text retained_copy_ref
    timestamptz confirmed_at
  }

  CONTRACT_EVIDENCE {
    uuid id PK
    uuid tenant_id FK
    uuid agreement_id FK
    text party_role
    text evidence_kind
    text ref_id
    text version
    text duty_basis
    uuid recorded_by_actor_id
    timestamptz created_at
  }

  REGULATORY_REPORT_OBLIGATIONS {
    uuid id PK
    uuid tenant_id FK
    uuid agreement_id FK
    text party_role
    text regulator_ref
    text change_kind
    timestamptz change_at
    timestamptz due_at
    integer working_days
    jsonb holidays
    timestamptz reported_at
    text report_ref
    uuid reported_by_actor_id
    uuid created_by_actor_id
    timestamptz created_at
  }
```

**图表来源**
- [contract_manufacturing.sql:1-136](file://migrations/20261205000009_contract_manufacturing.sql#L1-L136)

### 工作日截止日期与报告状态

| 输入 | 计算结果 | 规则 |
|---|---|---|
| `change_at` + `holidays` | `due_at` | 从变更时间后开始逐日统计工作日，第 10 个工作日的 23:59:59 为截止 |
| 无 `reported_at` 且未到截止 | `PENDING` | 报告尚未提交 |
| 超过截止仍未提交 | `OVERDUE` | 逾期 |
| 已写入 `reported_at` | `REPORTED` | 提交后不再因时间变成逾期 |
| 协议有两个不同角色确认 | `both_parties_confirmed = true` | 委托方与受托方各确认一次 |

**章节来源**
- [contract_manufacturing.rs（内核）:20-120](file://crates/qms-kernel/src/contract_manufacturing.rs#L20-L120)
- [contract_manufacturing.rs:735-840](file://crates/qms-api/src/routes/contract_manufacturing.rs#L735-L840)

## 确认证据、报告义务与提交的前置条件

### 顺序与前置约束

| 步骤 | 是否需要前序 | 约束 |
|---|---:|---|
| 创建协议 | 否 | 需要 `ManagePartyBinding`，委托方与受托方 actor 不能相同 |
| 添加证据 | 仅需协议存在 | 主体必须绑定到该协议；`LABEL_REVIEW_VERSION` 必须提供 `duty_basis` |
| 一方确认 | 仅需协议存在 | 必须是协议绑定的那一方 |
| 双方确认后 | 否 | 自动将协议状态由 `DRAFT` 转为 `CONFIRMED` |
| 生成报告义务 | 仅需协议存在 | 需指定监管方和变更时间 |
| 提交报告义务 | 仅需报告义务存在 | 只能由负有报告义务的一方提交，且只能提交一次 |

证据本身不是确认；确认证据会写入 `contract_evidence`。真正决定是否从草稿进入已确认的是 `contract_confirmations`。因此，“先确认证据再确认协议”是推荐工作流，但证据缺失不会直接阻止 `confirmations` 写入，只会使后续审计检查、合规审查和 Source 数据核对缺少凭证支撑。

### 报告义务的顺序

报告义务不需要先于确认存在，但它必须在提交前被创建。每个协议至少应分别为委托方和受托方创建一条义务记录。如果协议缺少其中一方的报告义务，`parties_without_report_obligation` 会返回对应角色，便于审计界面提示。

```mermaid
sequenceDiagram
    participant Caller as "调用方"
    participant Agreement as "协议服务"
    participant Obligation as "报告义务服务"
    participant Kernel as "工作日计算内核"
    participant DB as "数据库"

    Caller->>Agreement: "创建协议"
    Agreement->>DB: "插入协议与双方绑定"
    Agreement-->>Caller: "返回 DRAFT"

    Caller->>Agreement: "添加证据"
    Agreement->>DB: "写入证据行"
    Agreement-->>Caller: "返回证据"

    Caller->>Agreement: "委托方确认"
    Agreement->>DB: "写入确认记录"
    Agreement-->>Caller: "返回确认"

    Caller->>Obligation: "为委托方生成报告义务"
    Obligation->>Kernel: "计算 due_at"
    Kernel-->>Obligation: "返回截止日期"
    Obligation->>DB: "写入报告义务"
    Obligation-->>Caller: "返回 PENDING"

    Caller->>Obligation: "提交报告义务"
    Obligation->>DB: "写入 reported_at"
    Obligation-->>Caller: "返回 REPORTED"
```

**图表来源**
- [contract_manufacturing.rs:430-975](file://crates/qms-api/src/routes/contract_manufacturing.rs#L430-L975)
- [contract_manufacturing.rs（内核）:20-120](file://crates/qms-kernel/src/contract_manufacturing.rs#L20-L120)

### 提交后如何驱动 Source 数据接收与审计

报告义务提交后，系统形成稳定的可追溯记录：

1. 报告义务的 `reported_at`、`report_ref`、`reported_by_actor_id` 全部落库。
2. 审计事件 `REGULATORY_REPORT_SUBMITTED` 被写入。
3. 报告义务列表可按截止日期排序展示待办与逾期任务。
4. 协议详情可联动展示证据、确认记录和报告义务。
5. 由于所有表均启用行级安全策略，租户之间不会出现数据泄漏或交叉写入。

这为后续的 Source 数据接收提供了明确的契约：若 Source 导入的目标批次属于该协议范围，则审计链路可从协议引用追溯到质量协议、证据、报告义务和最终监管报告。

**章节来源**
- [contract_manufacturing.rs:430-975](file://crates/qms-api/src/routes/contract_manufacturing.rs#L430-L975)
- [contract_manufacturing.sql:1-136](file://migrations/20261205000009_contract_manufacturing.sql#L1-L136)

## 与委托、职责和附件接口的集成关系

### 与 act-as 委托的关系

`delegations.rs` 定义了服务器端授予机制。它明确区分哪些操作可被委派、哪些不可被委派。涉及 G3 签名、保护性动作和源系统事实的操作通常不在可委派范围内。因此，委托制造协议涉及的高风险动作如注册协议、修改双方绑定以及提交监管报告，不应交由普通的 `x-act-as-delegation` 代理令牌执行。

实践中需要注意：

- Agent 令牌创建协议会返回 `AGENT_G3_REJECTED`。
- Agent 令牌提交报告义务同样会返回 `AGENT_G3_REJECTED`。
- 源系统令牌直接调用协议创建会被拒绝。
- 普通操作员若无足够闸门权限，会返回 `INSUFFICIENT_GATE`。

**章节来源**
- [delegations.rs:1-120](file://crates/qms-api/src/routes/delegations.rs#L1-L120)
- [contract_manufacturing.rs（接口测试）:100-180](file://crates/qms-api/tests/contract_manufacturing.rs#L100-L180)

### 与 responsibility 的关系

责任关系不通过委托条款转移法定召回责任。即使协议中写明召回责任归受托方，系统仍返回 `recall_responsible_party = PRINCIPAL`，并且 `contractual_recall_claim_honoured` 为 `false`。这意味着职责查询应优先读取 `recall_responsible_party`，而不是依赖 `contractual_recall_party`。

### 与 attachments 的关系

协议证据中的 `ref_id`、`ref_id` 加 `version` 构成可检索的证据引用。`attachments` 通常通过附件网关对外提供文件下载，而证据表负责把这些引用与法规要求建立映射。典型做法是将附件引用写入 `ref_id`，并在审核流程中同步展示证据元数据与附件下载入口。

证据表没有对外暴露上传能力，它是“声明式证据元数据”，适合与附件系统的实际文件一起出现在统一审计视图内。

**章节来源**
- [contract_manufacturing.rs:515-735](file://crates/qms-api/src/routes/contract_manufacturing.rs#L515-L735)

## 依赖与数据模型关系

```mermaid
graph LR
    Actor["主体"] --> Binding["角色绑定"]
    Binding --> Confirmation["确认记录"]
    Binding --> Evidence["证据记录"]
    Agreement["协议"] --> Binding
    Agreement --> Confirmation
    Agreement --> Evidence
    Agreement --> Obligation["报告义务"]
    Kernel["内核计算"] --> Obligation
    Submission["提交"] --> Obligation
    Submission --> Audit["审计事件"]
    List["协议与义务列表"] --> Agreement
    List --> Obligation
```

**图表来源**
- [contract_manufacturing.sql:1-136](file://migrations/20261205000009_contract_manufacturing.sql#L1-L136)
- [contract_manufacturing.rs:430-975](file://crates/qms-api/src/routes/contract_manufacturing.rs#L430-L975)

## 性能与可重入性特征

- 列表接口采用 `limit` 分页，默认 100，上限 500。
- 协议详情在一个租户事务中依次读取绑定、确认、证据和报告义务。
- 提交报告义务使用行级锁保护已提交检查，防止并发重复上报。
- 大多数接口支持 `dry_run`，可在不写库的情况下预览副作用。
- 同一个协议引用在同租户内唯一，插入冲突会返回明确错误码。
- 工作日计算循环最多遍历一定数量天，避免极端情况下死循环，同时在边界处返回合理时间点。
- 所有表开启行级安全策略，按 `tenant_id` 做物理隔离。

**章节来源**
- [contract_manufacturing.rs:430-975](file://crates/qms-api/src/routes/contract_manufacturing.rs#L430-L975)
- [contract_manufacturing.sql:1-136](file://migrations/20261205000009_contract_manufacturing.sql#L1-L136)

## 常见问题与排障建议

### 未按序提交 submit 导致失败

**现象**

- 报告义务不存在：`404 NOT_FOUND`
- 同一义务再次提交：`409 CONFLICT`
- 不是义务持有者：`403 FORBIDDEN`

**排查步骤**

1. 先用 `GET /api/v1/contract-manufacturing/report-obligations?limit=100` 查找义务 ID。
2. 确认 `party_role` 与实际调用主体一致。
3. 检查是否存在 `reported_at`；已提交的任务不能再提交。
4. 如果是 Agent 或源系统令牌调用，应先切换到具备 `SubmitRegulatoryReport` 闸门的主体。

**章节来源**
- [contract_manufacturing.rs:840-975](file://crates/qms-api/src/routes/contract_manufacturing.rs#L840-L975)

### 证据缺失导致无法继续审计

**现象**

协议可能处于 `DRAFT`，也可能已是 `CONFIRMED`，但缺少必要的证据链。

**原因分析**

`evidence` 与 `confirmations` 是两个独立集合。添加证据不会影响协议状态；同样，确认也不会自动补全证据。因此，仅看到协议状态为 `CONFIRMED` 并不足以证明审计完整性。

**排障建议**

1. 调用 `GET /api/v1/contract-manufacturing/agreements/{id}`。
2. 检查 `confirmations` 是否为两条不同的 `party_role`。
3. 检查 `evidence` 是否包含生产检验、放行检验、留样等关键类型。
4. 若是标签审查证据，检查 `duty_basis` 是否包含当前生效的命令。
5. 对 `labels_duty_basis` 为空或过期的情况，重新记录 `LABEL_REVIEW_VERSION`。

**章节来源**
- [contract_manufacturing.rs:600-735](file://crates/qms-api/src/routes/contract_manufacturing.rs#L600-L735)

### 报告义务截止日期与假期设置

**现象**

报告义务显示 `OVERDUE`，但 `due_at` 看起来不够接近当天。

**原因分析**

截止日期按工作日计算，跳过周末和配置的假期。未配置假期的租户会以日历工作日推进；配置了假期后 `due_at` 会顺延。

**排障建议**

1. 调用报告义务列表接口查看 `working_days` 和 `holidays`。
2. 检查 `change_at` 是否与业务真实变更日期一致。
3. 如果需要更精确的管辖日历，在请求中传入准确的 `holidays`。
4. 历史任务即使已经逾期，也仍可提交；提交后状态立即变为 `REPORTED`。

**章节来源**
- [contract_manufacturing.rs（内核）:20-120](file://crates/qms-kernel/src/contract_manufacturing.rs#L20-L120)
- [contract_manufacturing.rs（接口测试）:400-460](file://crates/qms-api/tests/contract_manufacturing.rs#L400-L460)

### 合同条款不能转移召回责任

**现象**

协议写入 `contractual_recall_party = CONTRACTOR`，但 `recall_responsible_party` 仍是 `PRINCIPAL`。

**原因分析**

这是设计行为。法律召回责任不受合同影响，系统只记录该约定以便追溯，并将其标记为未被认可。

**建议**

审计时应直接使用 `recall_responsible_party` 作为召回责任判定依据。

**章节来源**
- [contract_manufacturing.rs（内核）:120-153](file://crates/qms-kernel/src/contract_manufacturing.rs#L120-L153)

### 代理或源系统令牌被拒绝

**现象**

创建协议、确认、提交报告时收到 `AGENT_G3_REJECTED`、`SYSTEM_NOT_PERMITTED` 或 `INSUFFICIENT_GATE`。

**原因分析**

委托制造协议的高风险操作要求真实的人类主体或经审批的源系统主体，并通过相应闸门授权。普通代理令牌不能代表高风险签名场景。

**建议**

1. 不要使用 `AGENT_TOKEN` 创建或提交监管报告。
2. 若确需委托，先检查 `delegations` 接口中的可委派操作范围。
3. 对必须人工确认的动作，切换到具备合适闸门身份的调用者。

**章节来源**
- [delegations.rs:1-120](file://crates/qms-api/src/routes/delegations.rs#L1-L120)
- [contract_manufacturing.rs（接口测试）:100-180](file://crates/qms-api/tests/contract_manufacturing.rs#L100-L180)

## 结论

委托制造协议不是单一状态字段，而是由协议、绑定、确认、证据、报告义务和审计事件组成的复合流程。正确的调用顺序应为：

1. 创建协议并取得 `agreement_id`。
2. 为协议添加关键证据。
3. 委托方和受托方分别调用确认接口。
4. 为每一方创建报告义务。
5. 由对应主体提交报告义务。
6. 通过协议详情和报告义务列表核对 `both_parties_confirmed`、`status` 和 `report_ref`。

证据缺失不会自动阻止确认写入，但会造成审计缺口；报告义务缺失会使监管任务不可见；未按序提交会导致 `NOT_FOUND`、`FORBIDDEN` 或 `CONFLICT`。建议在业务侧增加前置检查，确保协议、证据、确认与报告义务四者齐全后再进入下游 Source 数据接收与监管归档环节。