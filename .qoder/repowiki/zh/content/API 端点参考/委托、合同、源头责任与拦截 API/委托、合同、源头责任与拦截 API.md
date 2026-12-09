# 委托、合同、源头责任与拦截 API

<cite>
**本文档引用的文件**
- [routes/delegations.rs](file://crates/qms-api/src/routes/delegations.rs)
- [routes/contract.rs](file://crates/qms-api/src/routes/contract.rs)
- [routes/responsibility.rs](file://crates/qms-api/src/routes/responsibility.rs)
- [routes/interception.rs](file://crates/qms-api/src/routes/interception.rs)
- [routes/contract_manufacturing.rs](file://crates/qms-api/src/routes/contract_manufacturing.rs)
- [routes/mod.rs](file://crates/qms-api/src/routes/mod.rs)
- [openapi.rs](file://crates/qms-api/src/openapi.rs)
- [kernel/responsibility.rs](file://crates/qms-kernel/src/responsibility.rs)
- [kernel/interception.rs](file://crates/qms-kernel/src/interception.rs)
- [kernel/source.rs](file://crates/qms-kernel/src/source.rs)
- [kernel/contract_manufacturing.rs](file://crates/qms-kernel/src/contract_manufacturing.rs)
- [migration/act_as_delegations.sql](file://migrations/20261205000002_act_as_delegations.sql)
- [migration/source_data_contracts.sql](file://migrations/20261206000018_source_data_contracts.sql)
- [migration/source_interception.sql](file://migrations/20261206000023_source_interception.sql)
</cite>

## 目录

1. [介绍](#介绍)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细端点说明](#详细端点说明)
6. [依赖关系分析](#依赖关系分析)
7. [性能考虑](#性能考虑)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)

## 介绍

本仓库实现了一个质量与安全事件平台，其数据面围绕四个相互关联的主题构建：

- **委托链路**：人类主体向代理授予有限、可过期、可撤销的 G2 写入能力。委托不能声明身份，也不能跨越委托者的访问门限；源系统事实的生成、G3 签名和保护性动作始终独立于委托之外。
- **源头数据契约**：每个源系统的数据集都必须声明必填字段、已映射字段、完成度分母、时效约束和版本方案。契约由人类设置，并由诊断过程在摄入时对已摄入记录进行校验。
- **源头责任矩阵**：每条源系统职责条目必须指明数据来源系统、主系统、业务负责人和接口负责人。没有明确责任方的数据集不得用于质量决策。
- **交付拦截承诺**：一个源系统只有在同时声明自身能力、并发拦截测试引用及处置或人工后备时，平台才可承诺“停发拦截”。

API 层负责认证、租户隔离、资源授权和错误信封；内核层负责业务规则、合法性验证、责任判定、契约诊断和拦截评估；数据库层通过行级安全策略保证多租户隔离。

本文档按对象划分端点、输入输出 Schema、错误码与 `curl` 示例，并重点说明委托链如何影响后续源数据的事件归属判断、契约校验如何在事件接收阶段生效，以及拦截如何暂停某源系统的摄入。

## 项目结构

委托、合同、责任和拦截能力分布在以下 Rust 模块中：

| 职责 | API 路由 | 内核实现 | 数据库迁移 |
|---|---|---|---|
| 委托创建、列表、撤销 | `delegations.rs` | 授权模型来自 `qms_kernel::gate`，撤销逻辑直接操作委托表 | `act_as_delegations.sql` |
| 源契约列出与设置 | `contract.rs` | 契约解析、字段校验和就绪诊断 | `source_data_contracts.sql` |
| 源头责任列出与设置 | `responsibility.rs` | 责任人结构与完整性校验 | `source_responsibilities.sql` |
| 拦截查询与设置 | `interception.rs` | 拦截能力、阻止因子与可用性评估 | `source_interception.sql` |
| 代工协议与报告义务 | `contract_manufacturing.rs` | 两方角色、工作日截止日、义务状态 | `contract_manufacturing.sql` |

```mermaid
graph TB
    A["外部客户端"] --> B["Axum HTTP 入口"]
    B --> C["请求上下文<br/>认证与会话"]
    C --> D["委托路由"]
    C --> E["源契约路由"]
    C --> F["源头责任路由"]
    C --> G["拦截路由"]
    C --> H["代工协议路由"]
    D --> I["委托表"]
    E --> J["源契约表"]
    F --> K["源头责任表"]
    G --> L["拦截表"]
    H --> M["代工协议与证据表"]
    D --> N["内核权限门"]
    E --> O["内核契约诊断"]
    F --> P["内核责任校验"]
    G --> Q["内核拦截评估"]
```

**图表来源**
- [routes/delegations.rs:209-447](file://crates/qms-api/src/routes/delegations.rs#L209-L447)
- [routes/contract.rs:149-200](file://crates/qms-api/src/routes/contract.rs#L149-L200)
- [routes/responsibility.rs:139-200](file://crates/qms-api/src/routes/responsibility.rs#L139-L200)
- [routes/interception.rs:150-200](file://crates/qms-api/src/routes/interception.rs#L150-L200)
- [routes/contract_manufacturing.rs:262-417](file://crates/qms-api/src/routes/contract_manufacturing.rs#L262-L417)

### 路由注册与统一上下文

所有受保护端点都经过统一的 `ReqCtx`。它同时携带当前 Actor、租户标识、请求相关 ID 以及可选的 `x-act-as-delegation` 代理委托信息。请求先解析认证上下文，再进入各功能路由中的显式 `authorize` 调用。

公共模块还定义了授权失败到 HTTP 状态码的映射、拒绝处理和安全审计辅助方法。代理委托使用的行为总是被审计，且需要满足委托者 Action 的可委托性约束。

**章节来源**
- [routes/mod.rs:1-120](file://crates/qms-api/src/routes/mod.rs#L1-L120)
- [openapi.rs:1-45](file://crates/qms-api/src/openapi.rs#L1-L45)

## 核心组件

### 委托与代理身份

委托不是身份令牌，而是服务端权限授予记录。它只包含委托记录 ID、委托者与受托者 Actor、允许的操作数组、对象类型数组、原因、创建时间、过期时间和撤销时间。数据库约束要求操作数组与对象类型数组非空、委托者与受托者不同、过期时间晚于创建时间。

关键特性如下：

| 特性 | 实现位置 | 含义 |
|---|---|---|
| 仅人类可创建 | `require_human_principal` | 源系统身份即使持有 G2 写入也不能发起或撤销委托 |
| 目标必须是代理 | `create_delegation` | 只能将委托授予活跃代理 Actor |
| Action 可委托性检查 | `parse_actions` | 不可委托动作会返回 `DELEGATION_ACTION_NOT_DELEGABLE` |
| 过期约束 | 数据库与请求校验 | 过期时间必须为未来值 |
| 幂等演练 | `dry_run` | 支持返回虚拟响应但不落库 |
| 审计记录 | `append_audit` | 创建和撤销均进入安全审计表 |

### 源契约与就绪诊断

源契约描述一条记录“必须有什么”和“多少算完整”。它包含来源系统、数据集名称、风险等级、必填字段集合、已映射字段集合、完成度分母、最小完成度‰、最大年龄秒数、历史区间和变更标识方案。

就绪诊断会将已配置契约与实际摄入数据比较，返回差异列、未映射列和样本错误；API 把首次异常作为失败样例返回，而不是无限列举，但总数保持准确。

### 源头责任

源头责任是数据所有权矩阵。每条记录都是人类手动登记的业务承诺，不允许连接器或自动化 Agent 自行声明负责人。验证失败时会返回带明确字段语义的错误代码。

### 拦截能力与承诺

拦截表声明某源系统在“停发”与发货并发竞争时的能力：原子拦截、非原子拦截或尚未声明。若声明原子能力，则必须提供并发测试引用；若非原子或未知能力，则必须有纠正措施或手工后备人员与指令。只有同时满足可用条件时，平台才可以承诺该源系统的 shipment block。

### 代工协议

代工协议区分委托方与受托方。法定召回责任不能被转移，标签法定义务也不得延期至更晚版本的标签法规。每方都有独立确认、独立保留副本引用和独立报告义务。

**章节来源**
- [routes/delegations.rs:1-447](file://crates/qms-api/src/routes/delegations.rs#L1-L447)
- [routes/contract.rs:1-200](file://crates/qms-api/src/routes/contract.rs#L1-L200)
- [routes/responsibility.rs:1-230](file://crates/qms-api/src/routes/responsibility.rs#L1-L230)
- [routes/interception.rs:1-200](file://crates/qms-api/src/routes/interception.rs#L1-L200)
- [kernel/contract_manufacturing.rs:1-153](file://crates/qms-kernel/src/contract_manufacturing.rs#L1-L153)

## 架构总览

下图展示一次受委托调用的典型控制流。请求头携带委托 ID 后，网关构造 `ActAsDelegation`，最终路由在授权阶段使用委托对 Action、对象类型和时间有效性进行判断。

```mermaid
sequenceDiagram
    participant Client as "代理客户端"
    participant Gateway as "HTTP 网关与中间件"
    participant Route as "委托相关路由"
    participant Kernel as "内核权限门"
    participant DB as "PostgreSQL 与行级安全策略"

    Client->>Gateway: POST /api/v1/delegations<br/>请求体包含 actions、object_types、expires_at、reason
    Gateway->>Route: 建立 ReqCtx，提取租户与 Actor
    Route->>Kernel: 校验 WriteRecord + ACT_AS_DELEGATION
    Route->>Route: 要求 Human Principal、校验目标 Actor、Action 可委托性
    Route->>DB: INSERT act_as_delegations
    DB-->>Route: 成功或触发数据库约束
    Route->>DB: 写入安全审计记录
    Route-->>Client: 201 Created 与委托记录
```

**图表来源**
- [routes/delegations.rs:209-363](file://crates/qms-api/src/routes/delegations.rs#L209-L363)
- [routes/mod.rs:93-167](file://crates/qms-api/src/routes/mod.rs#L93-L167)
- [migration/act_as_delegations.sql:7-34](file://migrations/20261205000002_act_as_delegations.sql#L7-L34)

委托链对后续 Source 数据的责任归属具有间接但严格的影响：

1. 委托只扩大 Agent 可写的 G2 对象范围，不改变数据本身的来源系统。
2. 源数据事实仍然包含 `source_system`、`source_record_id`、`sync_run_id` 和业务数量等信息。
3. 当某个源系统数据出现未对齐同步、从未同步、证据过期或契约不完整时，平台依据源头责任矩阵上报给业务负责人与接口负责人，而不是静默失效。
4. 如果接入就绪被拒绝，责任归因仍指向已登记的负责人，但上游数据契约缺陷会成为根因。

## 详细端点说明

### 委托链路

#### `POST /api/v1/delegations`

创建一条委托链。委托必须满足以下条件：

| 字段 | 类型 | 是否必填 | 说明 |
|---|---|---:|---|
| `delegate_actor_id` | UUID | 是 | 目标代理 Actor 标识，且必须在当前租户内 |
| `actions` | string[] | 是 | 可委托动作名称数组，至少包含一项 |
| `object_types` | string[] | 是 | 可操作的资源类型数组 |
| `expires_at` | datetime | 是 | 到期时间，必须为未来时间 |
| `reason` | string | 是 | 非空委托原因 |

除以上字段外，请求体还可传 `dry_run` 以执行演练模式。

预期响应格式如下：

| 字段 | 类型 | 说明 |
|---|---|---|
| `id` | UUID | 新委托记录 ID |
| `tenant_id` | UUID | 所属租户 |
| `delegator_actor_id` | UUID | 委托者 Actor |
| `delegate_actor_id` | UUID | 被委托代理 Actor |
| `actions` | string[] | 允许的动作 |
| `object_types` | string[] | 允许的对象类型 |
| `reason` | string | 委托原因 |
| `created_at` | datetime | 创建时间 |
| `expires_at` | datetime | 到期时间 |
| `revoked_at` | datetime \| null | 撤销时间 |

`curl` 示例：

```bash
curl --request POST \
  --url http://localhost:8080/api/v1/delegations \
  --header 'Content-Type: application/json' \
  --data '{
    "delegate_actor_id": "00000000-0000-0000-0000-000000000001",
    "actions": ["QUALITY_RECORD"],
    "object_types": ["RECORD"],
    "expires_at": "2027-01-01T00:00:00Z",
    "reason": "生产连接器批量写入"
  }'
```

典型错误码：

| 错误码 | HTTP 语义 | 触发条件 |
|---|---|---|
| `UNAUTHENTICATED` | 401 | 缺少认证 |
| `VALIDATION_FAILED` | 422 | JSON 结构无效 |
| `DELEGATION_SCOPE_REQUIRED` | 422 | `actions` 或 `object_types` 缺失或为空 |
| `DELEGATION_ACTION_INVALID` | 422 | 动作不是字符串或不属于已知动作 |
| `DELEGATION_ACTION_NOT_DELEGABLE` | 422 | Action 不可委托 |
| `DELEGATION_OBJECT_TYPE_INVALID` | 422 | 对象类型非法 |
| `DELEGATION_REASON_REQUIRED` | 422 | 原因为空 |
| `DELEGATION_EXPIRY_IN_PAST` | 422 | 到期时间为过去 |
| `DELEGATION_DELEGATE_NOT_FOUND` | 404 | 目标 Agent 不在本租户 |
| `DELEGATION_DELEGATE_NOT_AGENT` | 422 | 目标 Actor 不是 Agent |
| `DELEGATION_DELEGATE_INACTIVE` | 422 | 目标 Agent 非活跃 |
| `DELEGATION_INVALID` | 422 | 违反数据库约束，例如过期早于创建时间 |

#### `GET /api/v1/delegations?limit=N`

按创建时间倒序返回当前租户内的委托。`limit` 默认 100，上限 1000。

响应结构如下：

| 字段 | 类型 | 说明 |
|---|---|---|
| `items` | object[] | 委托记录数组 |
| `total` | integer | 返回项数量 |

`curl` 示例：

```bash
curl --request GET \
  --url "http://localhost:8080/api/v1/delegations?limit=50"
```

#### `POST /api/v1/delegations/{id}/revoke`

撤销委托。撤销必须使用人类 Actor，且该 Actor 对 `ACT_AS_DELEGATION` 拥有 `WriteRecord` 授权。可选的请求体字段是 `reason`，默认值为 `revoked`。

成功响应是撤销后的完整委托记录。如果目标委托不存在，返回 404；如果已撤销，返回冲突。

`curl` 示例：

```bash
curl --request POST \
  --url http://localhost:8080/api/v1/delegations/00000000-0000-0000-0000-000000000001/revoke \
  --header 'Content-Type: application/json' \
  --data '{ "reason": "连接器下线" }'
```

典型错误码：

| 错误码 | HTTP 语义 | 触发条件 |
|---|---|---|
| `UNAUTHENTICATED` | 401 | 缺少认证 |
| `VALIDATION_FAILED` | 422 | `id` 不是合法 UUID |
| `SYSTEM_NOT_PERMITTED` | 403 | 调用者不是人类 |
| `FORBIDDEN` | 403 | 缺少 `ACT_AS_DELEGATION` 写入权限 |
| `DELEGATION_NOT_FOUND` | 404 | 委托不在当前租户 |
| `DELEGATION_ALREADY_REVOKED` | 409 | 委托已被撤销 |

代理在后续事件中引用 `x-act-as-delegation` 时，网关把委托加入请求上下文，而内核会在每个可委托操作上检查委托的有效性、范围和过期时间。

**章节来源**
- [routes/delegations.rs:209-447](file://crates/qms-api/src/routes/delegations.rs#L209-L447)
- [routes/mod.rs:120-167](file://crates/qms-api/src/routes/mod.rs#L120-L167)
- [migration/act_as_delegations.sql:7-34](file://migrations/20261205000002_act_as_delegations.sql#L7-L34)

### 源契约

#### `GET /api/v1/source-contracts`

列出当前租户内所有已登记的源数据契约。调用者需要 `SOURCE_CONTRACT` 读权限。

响应结构：

| 字段 | 类型 | 说明 |
|---|---|---|
| `items` | object[] | 契约条目 |
| `total` | integer | 条目数量 |

每项包含 `source_system`、`dataset`、`risk_level`、`required_fields`、`mapped_fields`、`denominator`、`minimum_completeness_bps`、`max_age_seconds`、`history_from`、`history_to`、`version_scheme`。

`curl` 示例：

```bash
curl --request GET \
  --url http://localhost:8080/api/v1/source-contracts
```

#### `PUT /api/v1/source-contracts/{source_system}`

设置某源系统的数据契约。调用者必须是人类身份，并具有 `WriteRecord` 授权。所有字段都会进入审核记录，每次更新覆盖同一 `(tenant_id, source_system)` 主键。

| 字段 | 类型 | 是否必填 | 说明 |
|---|---|---:|---|
| `dataset` | string | 是 | 数据集名称 |
| `risk_level` | string | 是 | `LOW`、`MEDIUM`、`HIGH` 或 `CRITICAL` |
| `required_fields` | array | 是 | 每个元素含 `path` 和 `kind` |
| `mapped_fields` | string[] | 是 | 实际字段路径数组 |
| `denominator` | string | 是 | `DECLARED_RECORDS` 或 `INGESTED_RECORDS` |
| `minimum_completeness_bps` | integer | 是 | 千分比，取值 1 到 10000 |
| `max_age_seconds` | integer \| null | 否 | 数据可接受的最大年龄 |
| `history_from` | datetime \| null | 否 | 追溯历史起点 |
| `history_to` | datetime \| null | 否 | 追溯历史终点 |
| `version_scheme` | string | 是 | 变更标识方案 |
| `dry_run` | boolean | 否 | 演练模式不写库 |

典型错误码：

| 错误码 | 触发条件 |
|---|---|
| `SECURITY_CONTRACT_REJECTED` | 非人类尝试设置契约 |
| `FORBIDDEN` | 缺少写入权限 |
| `CONTRACT_RISK_LEVEL_INVALID` | 风险等级非法 |
| `CONTRACT_FIELD_KIND_INVALID` | `required_fields.kind` 不合法 |
| `CONTRACT_DENOMINATOR_INVALID` | 完成度分母非法 |
| `CONTRACT_VERSION_SCHEME_INVALID` | 版本方案非法 |
| `VALIDATION_FAILED` | `required_fields` 或 `mapped_fields` 结构无效 |

`curl` 示例：

```bash
curl --request PUT \
  --url http://localhost:8080/api/v1/source-contracts/erp-manufacturing \
  --header 'Content-Type: application/json' \
  --data '{
    "dataset": "iv_bag_production",
    "risk_level": "HIGH",
    "required_fields": [
      { "path": "lot", "kind": "STRING" },
      { "path": "quantity", "kind": "INTEGER" }
    ],
    "mapped_fields": ["lot", "qty"],
    "denominator": "DECLARED_RECORDS",
    "minimum_completeness_bps": 9500,
    "max_age_seconds": 3600,
    "version_scheme": "VERSION_NUMBER"
  }'
```

**章节来源**
- [routes/contract.rs:1-200](file://crates/qms-api/src/routes/contract.rs#L1-L200)
- [migration/source_data_contracts.sql:7-25](file://migrations/20261206000018_source_data_contracts.sql#L7-L25)

### 源头责任

#### `GET /api/v1/source-responsibilities`

列出当前租户的全部源头责任矩阵。调用者需要 `SOURCE_RESPONSIBILITY` 读权限。

响应格式：

| 字段 | 类型 | 说明 |
|---|---|---|
| `items` | object[] | 责任条目 |
| `total` | integer | 条目数量 |

#### `PUT /api/v1/source-responsibilities/{source_system}`

登记或删除某源系统的数据责任。该操作必须由人类执行；如果是 Agent 或连接器，请求会被记录为 `SECURITY_RESPONSIBILITY_REJECTED`，并返回禁止错误。

| 字段 | 类型 | 是否必填 | 说明 |
|---|---|---:|---|
| `dataset` | string | 是 | 数据集 |
| `master_system` | string | 是 | 主系统 |
| `business_owner` | string | 是 | 业务负责人 |
| `interface_owner` | string | 是 | 接口负责人 |
| `access_scope` | string | 是 | 访问范围 |
| `quality_purpose` | string | 是 | 质量用途 |
| `retention_requirement` | string | 是 | 保留要求 |
| `risk_level` | string | 是 | LOW、MEDIUM、HIGH、CRITICAL |
| `dry_run` | boolean | 否 | 演练返回渲染后的条目 |

成功或演练模式的响应格式：

| 字段 | 类型 | 说明 |
|---|---|---|
| `source_system` | string | 源头系统 |
| `dataset` | string | 数据集 |
| `master_system` | string | 主系统 |
| `business_owner` | string | 业务负责人 |
| `interface_owner` | string | 接口负责人 |
| `access_scope` | string | 访问范围 |
| `quality_purpose` | string | 质量用途 |
| `retention_requirement` | string | 保留要求 |
| `risk_level` | string | 风险等级 |
| `dry_run` | boolean | 演练响应时为 true |

`curl` 示例：

```bash
curl --request PUT \
  --url http://localhost:8080/api/v1/source-responsibilities/erp-manufacturing \
  --header 'Content-Type: application/json' \
  --data '{
    "dataset": "IV Bag Production Lots",
    "master_system": "ERP",
    "business_owner": "Plant Manager",
    "interface_owner": "Integration Team",
    "access_scope": "site-bound",
    "quality_purpose": "batch release evidence",
    "retention_requirement": "per product regulation",
    "risk_level": "HIGH"
  }'
```

典型错误码：

| 错误码 | 触发条件 |
|---|---|
| `RESPONSIBILITY_HUMAN_ONLY` | 非人类调用 |
| `FORBIDDEN` | 缺少 `WriteRecord` 权限 |
| `RESPONSIBILITY_SOURCE_SYSTEM_REQUIRED` | `source_system` 路径为空 |
| `RESPONSIBILITY_DATASET_REQUIRED` | 数据集缺失 |
| `RESPONSIBILITY_MASTER_SYSTEM_REQUIRED` | 主系统缺失 |
| `RESPONSIBILITY_BUSINESS_OWNER_REQUIRED` | 业务负责人缺失 |
| `RESPONSIBILITY_INTERFACE_OWNER_REQUIRED` | 接口负责人缺失 |
| `RESPONSIBILITY_ACCESS_SCOPE_REQUIRED` | 访问范围缺失 |
| `RESPONSIBILITY_QUALITY_PURPOSE_REQUIRED` | 质量用途缺失 |
| `RESPONSIBILITY_RETENTION_REQUIREMENT_REQUIRED` | 保留要求缺失 |
| `RESPONSIBILITY_RISK_LEVEL_INVALID` | 风险等级非法 |

**章节来源**
- [routes/responsibility.rs:70-230](file://crates/qms-api/src/routes/responsibility.rs#L70-L230)
- [kernel/responsibility.rs:1-200](file://crates/qms-kernel/src/responsibility.rs#L1-L200)

### 源头拦截

#### `GET /api/v1/source-interception/{source_system}`

读取某源系统的拦截设置及其可用性评估。

响应字段：

| 字段 | 类型 | 说明 |
|---|---|---|
| `source_system` | string | 源系统 |
| `may_promise_blocked` | boolean | 平台是否可以承诺停发拦截 |
| `blockers` | object[] | 阻止清单 |
| `entry` | object \| null | 已登记能力记录 |

阻止项可能包括能力未声明、能力未知、非原子拦截、缺少并发测试或缺少现场后备。

`curl` 示例：

```bash
curl --request GET \
  --url http://localhost:8080/api/v1/source-interception/warehouse-wms
```

#### `PUT /api/v1/source-interception/{source_system}`

登记或更新某源系统的交付拦截声明。同样必须由人类执行。

| 字段 | 类型 | 是否必填 | 说明 |
|---|---|---:|---|
| `capability` | string | 是 | `ATOMIC`、`NOT_ATOMIC` 或 `UNKNOWN` |
| `concurrency_test_ref` | string | ATOMIC 时建议 | 证明并发能力的测试引用 |
| `remediation` | string \| null | 非原子时建议使用 | 纠正措施 |
| `onsite_fallback.owner_name` | string | 有后备时必填 | 现场执行者姓名 |
| `onsite_fallback.instruction` | string | 有后备时必填 | 现场执行指令 |

成功响应为完整的拦截记录，包含 `established_at`。

`curl` 示例：

```bash
curl --request PUT \
  --url http://localhost:8080/api/v1/source-interception/warehouse-wms \
  --header 'Content-Type: application/json' \
  --data '{
    "capability": "NOT_ATOMIC",
    "remediation": "升级至容器级排他锁",
    "onsite_fallback": {
      "owner_name": "Shift Supervisor",
      "instruction": "发现滞留批次后立即冻结下一批出库单"
    }
  }'
```

典型错误码：

| 错误码 | 触发条件 |
|---|---|
| `INTERCEPTION_HUMAN_ONLY` | 非人类调用 |
| `FORBIDDEN` | 缺少写入权限 |
| `INTERCEPTION_SOURCE_SYSTEM_REQUIRED` | 来源系统非法 |
| `INTERCEPTION_CAPABILITY_INVALID` | `capability` 不是三个合法值之一 |
| `INTERCEPTION_FALLBACK_OWNER_REQUIRED` | 有后备但未填写所有者 |
| `INTERCEPTION_FALLBACK_INSTRUCTION_REQUIRED` | 有后备但未填写指令 |

### 代工制造协议

#### `POST /api/v1/contract-manufacturing/agreements`

创建代工协议，登记委托方、受托方、质量协议号、签约日期、产品参考号和契约召回方声明。

| 字段 | 类型 | 是否必填 | 说明 |
|---|---|---:|---|
| `agreement_ref` | string | 是 | 协议编号 |
| `product_ref` | string \| null | 否 | 产品编号 |
| `quality_agreement_ref` | string | 是 | 质量协议编号 |
| `contracted_at` | datetime | 是 | 签约时间 |
| `principal.party_ref` | string | 是 | 委托方对外标识 |
| `principal.actor_id` | UUID | 是 | 委托方 Actor |
| `contractor.party_ref` | string | 是 | 受托方对外标识 |
| `contractor.actor_id` | UUID | 是 | 受托方 Actor |
| `contractual_recall_party` | string \| null | 否 | 契约召回方声明，只能是 `PRINCIPAL` 或 `CONTRACTOR` |

创建后会为每方各自生成报告义务，法定召回责任始终是委托方。

#### `GET /api/v1/contract-manufacturing/agreements?limit=N`

列出协议。`limit` 默认 100，上限 500。

#### `GET /api/v1/contract-manufacturing/agreements/{id}`

查看协议详情，包括绑定关系、确认记录、证据和报告义务。

#### `POST /api/v1/contract-manufacturing/agreements/{id}/confirmations`

以一方角色确认协议。Actor 必须已在该协议的绑定表中，并且确认的角色与其绑定一致。

#### `POST /api/v1/contract-manufacturing/agreements/{id}/evidence`

记录证据，如企业资质、质量协议、合同报告、标签审查版本、委托方监督、受托方生产和出货检验以及留样。其中标签审查版本的 `duty_basis` 不能把当前有效的标签义务推迟到更晚法规。

#### `POST /api/v1/contract-manufacturing/agreements/{id}/obligations/report`

标记报告义务已经上报。提交后，该义务状态从 `PENDING` 变为 `REPORTED`，且已报告永远不算逾期。

报告截止日的计算由内核处理：从变更发生日起计算工作日，跳过周末和假期，默认 10 个工作日，最终落到当日 23:59:59 UTC。

**章节来源**
- [routes/contract_manufacturing.rs:262-704](file://crates/qms-api/src/routes/contract_manufacturing.rs#L262-L704)
- [kernel/contract_manufacturing.rs:1-153](file://crates/qms-kernel/src/contract_manufacturing.rs#L1-L153)

## 依赖关系分析

```mermaid
graph LR
    Auth["认证与请求上下文"] --> Routes["路由层"]
    Routes --> Delegation["委托路由"]
    Routes --> Contract["源契约路由"]
    Routes --> Responsibility["源头责任路由"]
    Routes --> Interception["拦截路由"]
    Routes --> Manufacturing["代工协议路由"]
    Delegation --> Gate["内核权限门"]
    Contract --> ContractCore["内核契约诊断"]
    Responsibility --> RespCore["内核责任校验"]
    Interception --> InterceptCore["内核拦截评估"]
    Manufacture --> MfgCore["内核代工规则"]
    Gate --> DB["PostgreSQL + RLS"]
    ContractCore --> DB
    RespCore --> DB
    InterceptCore --> DB
    MfgCore --> DB
```

**图表来源**
- [routes/mod.rs:84-167](file://crates/qms-api/src/routes/mod.rs#L84-L167)
- [routes/delegations.rs:209-363](file://crates/qms-api/src/routes/delegations.rs#L209-L363)
- [routes/contract.rs:149-200](file://crates/qms-api/src/routes/contract.rs#L149-L200)
- [routes/responsibility.rs:139-200](file://crates/qms-api/src/routes/responsibility.rs#L139-L200)
- [routes/interception.rs:150-200](file://crates/qms-api/src/routes/interception.rs#L150-L200)

### 责任归属判定流程

下图展示了平台在一次事件或同步失败时的责任判定路径。委托可以扩大写入能力，但不会改写数据本身的责任归属。

```mermaid
flowchart TD
    Start["收到源数据或同步结果"] --> Identify["识别 source_system、dataset 与 sync_run_id"]
    Identify --> Responsibility["查找源头责任矩阵"]
    Responsibility --> HasOwner{"是否有人命名的负责人？"}
    HasOwner -->|否| EscalateNoOwner["升级到未登记负责人的问题"]
    HasOwner -->|是| ContractCheck["检查契约与就绪诊断"]
    ContractCheck --> ContractOk{"契约是否就绪？"}
    ContractOk -->|否| ReportGap["记录契约未完成缺口"]
    ContractOk -->|是| Accept["进入质量对象生命周期"]
    ReportGap --> OwnerEscalation["上报给业务负责人和接口负责人"]
    EscalateNoOwner --> OwnerEscalation
    OwnerEscalation --> End["等待修正或降级"]
    Accept --> End
```

**图表来源**
- [kernel/responsibility.rs:1-200](file://crates/qms-kernel/src/responsibility.rs#L1-L200)
- [routes/responsibility.rs:106-160](file://crates/qms-api/src/routes/responsibility.rs#L106-L160)
- [kernel/source.rs:1-120](file://crates/qms-kernel/src/source.rs#L1-L120)

### 合同校验与事件接收

契约校验不是在设置契约时断言整个历史有效，而是在摄入事件到达时，把“契约规定的必填字段、映射字段、完成度分母、时效和历史区间”与实际数据进行比较。如果实际数据无法满足最低完成度或超出最大年龄，诊断器会产出差异清单。

```mermaid
sequenceDiagram
    participant Connector as "连接器"
    participant Events as "事件接收器"
    participant Contract as "源契约存储"
    participant Diagnostics as "契约诊断器"
    participant Responsibility as "责任矩阵"
    participant Queue as "事件队列"

    Connector->>Events: 推送源事实
    Events->>Contract: 读取 source_system 的已登记契约
    Events->>Diagnostics: 校验必填字段、映射字段、分母与时效
    Diagnostics-->>Events: 返回差异和样例
    Events->>Responsibility: 查找业务负责人与接口负责人
    Responsibility-->>Events: 负责人清单
    Events->>Queue: 将缺陷记录入处理队列
    Queue-->>Connector: 待处理的差异与回退路线
```

**图表来源**
- [routes/contract.rs:149-200](file://crates/qms-api/src/routes/contract.rs#L149-L200)
- [routes/responsibility.rs:139-200](file://crates/qms-api/src/routes/responsibility.rs#L139-L200)
- [kernel/source.rs:100-180](file://crates/qms-kernel/src/source.rs#L100-L180)

### 拦截如何暂停摄入

拦截不是直接删除源数据，而是一个能力承诺表。它的作用是回答一个问题：平台能否对该源系统的发货竞争场景做出可靠的“停发拦截”承诺。如果声明的能力不足以支撑自动阻断，或者缺少并发测试或现场后备，平台就不能声称已自动拦截。

```mermaid
stateDiagram-v2
    [*] --> 未登记
    未登记 --> 能力未知 : "登记 capability=UNKNOWN"
    能力未知 --> 非原子拦截 : "登记 NOT_ATOMIC 并补充后备"
    能力未知 --> 原子能力 : "登记 ATOMIC 并提供并发测试"
    非原子拦截 --> 非原子拦截 : "更新纠正措施或后备"
    原子能力 --> 已承诺 : "能力、测试、后备全部满足"
    原子能力 --> 非原子拦截 : "缺少证明后降级"
    已承诺 --> 已承诺 : "持续维持能力与后备"
```

**图表来源**
- [routes/interception.rs:106-200](file://crates/qms-api/src/routes/interception.rs#L106-L200)
- [kernel/interception.rs:1-200](file://crates/qms-kernel/src/interception.rs#L1-L200)

## 性能考虑

- 委托列表使用有序索引按租户与委托者排序，限制上限避免大量拉取。
- 委托列表、契约列表和责任矩阵都返回 `items` 与 `total`，前端可通过分页参数控制单次负载。
- 契约诊断只返回前 50 条失败样例，避免把海量字段异常一次性序列化为响应体。
- 契约、责任、拦截表和委托表都有租户行级安全策略，跨租户访问无法绕过。
- 创建委托、修订契约、登记责任、修改拦截都会在事务内追加审计记录，避免失败请求留下不一致的状态。

## 故障排查指南

| 现象 | 首要检查点 | 定位手段 |
|---|---|---|
| 创建委托返回 `DELEGATION_DELEGATE_NOT_AGENT` | 目标 Actor 类型不是 Agent | 查询 `actors` 表的 `kind` 与 `active` |
| 创建委托返回 `DELEGATION_EXPIRY_IN_PAST` | `expires_at` 早于服务器时间 | 对比 ISO 时间与服务器时钟 |
| 撤销委托返回 `DELEGATION_ALREADY_REVOKED` | `revoked_at` 已有值 | 查看最近一次撤销请求 |
| 设置契约失败 | `required_fields.kind` 或 `version_scheme` | 查看 `contract_error` 对应内核校验 |
| 设置责任返回 `RESPONSIBILITY_HUMAN_ONLY` | 调用者是 Agent 或连接器 | 检查认证主体类型 |
| 拦截诊断返回 `INTERCEPTION_NOT_ATOMIC` | 已登记非原子能力 | 提升能力或提供现场后备 |
| 报告义务显示过期 | 当前时间超过 `due_at` | 核对节假日和工作日计算 |
| 事件消费失败却无负责人 | 无该 `source_system` 的职责条目 | 先登记 `source-responsibilities` |
| 数据被判定为不完整 | `minimum_completeness_bps` 过高或缺失必填字段 | 调整契约并完成数据映射 |

所有被安全拒绝的请求都可能产生独立的 `SECURITY_*` 审计记录。遇到 `SECURITY_CONTRACT_REJECTED`、`SECURITY_RESPONSIBILITY_REJECTED`、`SECURITY_INTERCEPTION_REJECTED` 或 `ACT_AS_DELEGATION_USED` 时，应先查调用主体类型和当前租户。

**章节来源**
- [routes/mod.rs:100-167](file://crates/qms-api/src/routes/mod.rs#L100-L167)
- [routes/contract.rs:160-200](file://crates/qms-api/src/routes/contract.rs#L160-L200)
- [routes/responsibility.rs:160-230](file://crates/qms-api/src/routes/responsibility.rs#L160-L230)
- [routes/interception.rs:150-200](file://crates/qms-api/src/routes/interception.rs#L150-L200)
- [kernel/contract_manufacturing.rs:40-95](file://crates/qms-kernel/src/contract_manufacturing.rs#L40-L95)

## 结论

委托、源契约、源头责任和拦截构成一组互相依赖的质量治理边界：

- 委托链只扩展 Agent 的有限写入能力，不接管源数据、签名、保护动作或责任归属。
- 源契约是数据完整性的契约约定，真实校验发生在事件接收与摄入期间。
- 源头责任确保任何质量问题都能回溯到人；没有负责人就不应继续作为质量决策依据。
- 拦截能力决定了平台能否对发货竞争给出可靠承诺；无法原子阻断时必须用纠正措施或现场后备承担风险。
- 代工协议的两方确认、证据留存和报告义务遵循严格的角色隔离，法定召回责任不受合同约定影响。

在实际工程中，推荐先登记源头责任与契约，再配置拦截能力，最后才为连接器创建有限度的代理委托。这样既能保证责任可归属、契约可诊断，也能把代理能力控制在最小可行范围内。