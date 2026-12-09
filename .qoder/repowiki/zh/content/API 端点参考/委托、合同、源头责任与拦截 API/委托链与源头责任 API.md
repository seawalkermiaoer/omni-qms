# 委托链与源头责任 API

<cite>
**本文引用的文件**
- [delegations.rs](file://crates/qms-api/src/routes/delegations.rs)
- [responsibility.rs](file://crates/qms-api/src/routes/responsibility.rs)
- [contract.rs](file://crates/qms-api/src/routes/contract.rs)
- [source.rs](file://crates/qms-api/src/routes/source.rs)
- [act_as_delegations.sql](file://migrations/20261205000002_act_as_delegations.sql)
- [source_responsibilities.sql](file://migrations/20261206000015_source_responsibilities.sql)
- [source_data_contracts.sql](file://migrations/20261206000018_source_data_contracts.sql)
- [data-contract.spec.ts](file://apps/web/e2e/data-contract.spec.ts)
- [source-responsibility.spec.ts](file://apps/web/e2e/source-responsibility.spec.ts)
- [api.ts](file://apps/web/e2e/support/api.ts)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [端点详细说明](#端点详细说明)
6. [依赖关系与调用顺序](#依赖关系与调用顺序)
7. [RLS 租户隔离的影响](#rls-租户隔离的影响)
8. [常见问题排查](#常见问题排查)
9. [性能注意事项](#性能注意事项)
10. [结论](#结论)

## 引言

本 API 面向质量管理系统中的三件事：

- **委托链**。系统管理员把 G2 级别的记录写入权限以“按身份”方式授予智能体；该委托只通过唯一 ID 引用，不携带身份断言。被委托人发起的源系统写入会改变后续数据来源的责任归属判定。
- **源头责任矩阵**。每个源系统的业务负责人、接口负责人、主数据系统、访问范围、质量用途、保留要求与风险等级都只能由人工登记；它是平台判断数据能否支撑质量决定的默认依据。
- **源系统数据契约**。契约声明某个源系统必须包含哪些字段、如何映射、完整率分母是什么、时效与历史范围是多少；就绪检查据此评估已摄入数据。

这三个概念不是独立的配置表，而是一套从授权到问责再到数据约束的连续控制链：先约定数据契约 → 用就绪检查确认接入条件 → 在责任矩阵中明确责任人 → 再允许或监督数据摄入；当智能体通过委托发起操作时，责任判定需要识别这条委托链路。

**本节来源**
- [delegations.rs:1-20](file://crates/qms-api/src/routes/delegations.rs#L1-L20)
- [responsibility.rs:1-15](file://crates/qms-api/src/routes/responsibility.rs#L1-L15)
- [contract.rs:1-15](file://crates/qms-api/src/routes/contract.rs#L1-L15)

## 项目结构

与委托链和源头责任相关的实现主要分布在三层：

| 层级 | 文件 | 职责 |
|---|---|---|
| HTTP 路由层 | `delegations.rs` | 处理 `/api/v1/delegations`、撤销与列表请求 |
| HTTP 路由层 | `responsibility.rs` | 处理 `/api/v1/source-responsibilities` 的创建与查询 |
| HTTP 路由层 | `contract.rs` | 处理 `/api/v1/source-contracts` 及就绪诊断 |
| HTTP 路由层 | `source.rs` | 接收源系统记录，并根据契约读取变更方案 |
| 数据库迁移 | `act_as_delegations.sql` | 委托表、索引与 RLS 策略 |
| 数据库迁移 | `source_responsibilities.sql` | 责任矩阵表及 RLS 策略 |
| 数据库迁移 | `source_data_contracts.sql` | 数据契约表、分母与版本方案字段 |
| 端到端测试 | `data-contract.spec.ts` | 契约设置、就绪结果与缺口码 |
| 端到端测试 | `source-responsibility.spec.ts` | 责任矩阵人工限制与升级场景 |
| 端到端支持 | `api.ts` | 客户端封装与调用约定 |

```mermaid
graph TB
    Client["外部客户端"]
    Auth["身份与审计上下文"]
    DelegateRoute["委托路由<br/>create / list / revoke"]
    ResponsibilityRoute["责任路由<br/>list / set"]
    ContractRoute["契约路由<br/>list / set / readiness"]
    SourceRoute["源摄入路由<br/>source-records"]
    DelegationTable[("act_as_delegations")]
    ResponsibilityTable[("source_responsibilities")]
    ContractTable[("source_data_contracts")]
    RecordTables[("source_records<br/>source_record_versions")]

    Client --> Auth
    Auth --> DelegateRoute
    Auth --> ResponsibilityRoute
    Auth --> ContractRoute
    Client --> SourceRoute
    DelegateRoute --> DelegationTable
    ResponsibilityRoute --> ResponsibilityTable
    ContractRoute --> ContractTable
    SourceRoute --> RecordTables
    SourceRoute -.使用契约查询.-> ContractTable
    DelegateRoute -.RLS 过滤.-> DelegationTable
    ResponsibilityRoute -.RLS 过滤.-> ResponsibilityTable
    ContractRoute -.RLS 过滤.-> ContractTable
```

**图表来源**
- [delegations.rs:224-448](file://crates/qms-api/src/routes/delegations.rs#L224-L448)
- [responsibility.rs:117-231](file://crates/qms-api/src/routes/responsibility.rs#L117-L231)
- [contract.rs:155-492](file://crates/qms-api/src/routes/contract.rs#L155-L492)
- [source.rs:1-70](file://crates/qms-api/src/routes/source.rs#L1-L70)

**本节来源**
- [delegations.rs:1-448](file://crates/qms-api/src/routes/delegations.rs#L1-L448)
- [responsibility.rs:1-231](file://crates/qms-api/src/routes/responsibility.rs#L1-L231)
- [contract.rs:1-492](file://crates/qms-api/src/routes/contract.rs#L1-L492)
- [source.rs:1-200](file://crates/qms-api/src/routes/source.rs#L1-L200)

## 核心组件

### 委托链组件

委托是“主体将自身可委派的操作授予智能体”的服务端授权。它满足以下设计要点：

1. 委托记录只有 ID 和有限元数据，不承载调用者的身份断言。
2. 委托必须由人工主体签发。
3. 被委托人必须是当前租户内存在的活跃智能体身份。
4. 允许的动作集合不能包含不可委派的动作。
5. 动作类型与对象类型都必须非空且去重。
6. 过期时间必须晚于创建时间。
7. 撤销后委托仍然保留，但不再有效。

相关约束定义在迁移文件中，包括委托双方不得为同一主体、至少一个动作与一个对象类型、过期时间有效性，以及基于 `tenant_id` 的 RLS 行级隔离。

**本节来源**
- [delegations.rs:201-240](file://crates/qms-api/src/routes/delegations.rs#L201-L240)
- [delegations.rs:320-448](file://crates/qms-api/src/routes/delegations.rs#L320-L448)
- [act_as_delegations.sql:1-43](file://migrations/20261205000002_act_as_delegations.sql#L1-L43)

### 源头责任组件

源头责任是一个每源系统一行的表格，记录数据归谁负责。它的核心语义是：只有平台能够指出业务负责人与接口负责人时，数据集才能用于质量决定。

实现上对写入做了两类限制：

- 非人工主体一律返回 `RESPONSIBILITY_HUMAN_ONLY`，并记录安全审计事件。
- 字段值由数据库 CHECK 与 API 校验共同保证，包括 `risk_level` 必须在 `LOW`、`MEDIUM`、`HIGH`、`CRITICAL` 中取值，且所有业务字段都不能是空白字符串。

查询按 `tenant_id` + `source_system` 定位，列表按 `source_system` 升序返回。

**本节来源**
- [responsibility.rs:1-116](file://crates/qms-api/src/routes/responsibility.rs#L1-L116)
- [responsibility.rs:117-231](file://crates/qms-api/src/routes/responsibility.rs#L117-L231)
- [source_responsibilities.sql:1-31](file://migrations/20261206000015_source_responsibilities.sql#L1-L31)

### 数据契约与就绪诊断组件

数据契约定义了某源系统记录的“契约化”要求。它不仅是 schema 描述，还承担以下职责：

- 声明必填字段及其期望类型。
- 声明已知映射字段。
- 声明完整率计算的分母是声明记录数还是实际摄入记录数。
- 声明最低完整率。
- 可选声明最大年龄。
- 可选声明历史记录区间。
- 显式声明版本变更方案，避免平台为无版本源系统凭空构造版本号。

就绪检查会读取契约、扫描对应源系统的记录版本，并与契约做比对。它可以限定某个同步运行窗口，也可以扫描该系统全部已摄入记录。如果没有指定同步运行，分母将被标记为未知，而不是替调用方推算分母。

**本节来源**
- [contract.rs:1-154](file://crates/qms-api/src/routes/contract.rs#L1-L154)
- [contract.rs:155-350](file://crates/qms-api/src/routes/contract.rs#L155-L350)
- [contract.rs:353-492](file://crates/qms-api/src/routes/contract.rs#L353-L492)
- [source_data_contracts.sql:1-31](file://migrations/20261206000018_source_data_contracts.sql#L1-L31)

## 架构总览

三个配置域之间并非完全独立。源摄入在确定变更记录的变更方案时会读取数据契约；就绪检查会扫描实际记录；责任矩阵则作为质量决策与责任升级的依据。

```mermaid
sequenceDiagram
    participant Admin as "管理员"
    participant Contracts as "源数据契约接口"
    participant Responsibilities as "源头责任接口"
    participant Readiness as "就绪诊断接口"
    participant Ingest as "源摄入接口"
    participant DB as "租户隔离存储"

    Admin->>Contracts: PUT 设置源数据契约
    Contracts->>DB: 写入选区中的契约
    Admin->>Readiness: GET 就绪检查
    Readiness->>DB: 加载契约并扫描记录
    Readiness-->>Admin: 就绪结果与缺口
    Admin->>Responsibilities: PUT 登记负责方
    Responsibilities->>DB: 写入责任矩阵
    Admin->>Ingest: POST 摄入源记录
    Ingest->>DB: 读取契约的变更方案
    Ingest->>DB: 写入追加版本记录
```

**图表来源**
- [contract.rs:155-325](file://crates/qms-api/src/routes/contract.rs#L155-L325)
- [contract.rs:455-492](file://crates/qms-api/src/routes/contract.rs#L455-L492)
- [responsibility.rs:117-231](file://crates/qms-api/src/routes/responsibility.rs#L117-L231)
- [source.rs:55-105](file://crates/qms-api/src/routes/source.rs#L55-L105)

## 端点详细说明

### 委托链

#### 创建委托

| 属性 | 值 |
|---|---|
| HTTP 方法 | POST |
| URL 模式 | `/api/v1/delegations` |
| 认证要求 | Bearer Token |
| 资源标识 | 无 |
| 请求头 | `Content-Type: application/json` |
| 幂等键 | 可选 |

**请求体字段**

| 字段 | 类型 | 是否必需 | 说明 |
|---|---|---:|---|
| `delegate_actor_id` | UUID | 是 | 被委托的智能体身份 ID，必须在当前租户存在、类型为智能体且处于启用状态 |
| `actions` | 字符串数组 | 是 | 可委派动作列表，不能为空，每项必须为合法动作，且不能包含不可委派动作 |
| `object_types` | 字符串数组 | 是 | 可操作的对象类型列表，不能为空，空白项会被拒绝 |
| `expires_at` | RFC 3339 时间戳 | 是 | 必须晚于当前服务器时间 |
| `reason` | 字符串 | 是 | 委托原因，裁剪后不能为空 |
| `dry_run` | 布尔值 | 否 | 传入 true 时不会落库 |

**成功响应**

状态码为 `201 Created`，响应体为委托记录。关键字段包括：

| 字段 | 类型 | 说明 |
|---|---|---|
| `id` | UUID | 服务端生成的委托 ID |
| `tenant_id` | UUID | 所属租户 |
| `delegator_actor_id` | UUID | 委托方身份 |
| `delegate_actor_id` | UUID | 被委托方智能体 |
| `actions` | 字符串数组 | 最终保存的有效动作 |
| `object_types` | 字符串数组 | 最终保存的对象类型 |
| `reason` | 字符串 | 委托原因 |
| `created_at` | 时间戳 | 创建时间 |
| `expires_at` | 时间戳 | 过期时间 |
| `revoked_at` | 可空时间戳 | 通常为 null |

若 `dry_run` 为 true，状态码变为 `200 OK`，并在响应体中添加 `dry_run: true`。

**错误码**

| 状态码 | 错误码 | 触发条件 |
|---|---|---|
| 403 | 安全拒绝 | 请求主体不是人类或没有 `ACT_AS_DELEGATION` 写权限 |
| 404 | `DELEGATION_DELEGATE_NOT_FOUND` | 被委托人不存在、不属于当前租户 |
| 422 | `DELEGATION_SCOPE_REQUIRED` | `actions` 或 `object_types` 缺失或为空 |
| 422 | `DELEGATION_ACTION_INVALID` | 动作不是字符串，或不是已知动作 |
| 422 | `DELEGATION_ACTION_NOT_DELEGABLE` | 动作不允许被委派 |
| 422 | `DELEGATION_OBJECT_TYPE_INVALID` | 对象类型不是非空字符串 |
| 422 | `DELEGATION_EXPIRY_IN_PAST` | `expires_at` 早于当前时间 |
| 422 | `DELEGATION_REASON_REQUIRED` | `reason` 为空 |
| 422 | `DELEGATION_INVALID` | 违反数据库约束 |

**curl 示例**

```bash
curl -X POST http://localhost:8081/api/v1/delegations \
  -H "Authorization: Bearer ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "delegate_actor_id": "AGENT_ID",
    "actions": ["G2_RECORD_WRITE"],
    "object_types": ["QUALITY_EVENT"],
    "reason": "批量采集任务需要写入质量事件",
    "expires_at": "2026-12-31T23:59:59Z",
    "dry_run": false
  }'
```

#### 列出委托

| 属性 | 值 |
|---|---|
| HTTP 方法 | GET |
| URL 模式 | `/api/v1/delegations?limit=N` |
| 认证要求 | Bearer Token |
| 资源标识 | 无 |

**查询参数**

| 参数 | 类型 | 默认值 | 说明 |
|---|---|---:|---|
| `limit` | 整数 | 100 | 最多返回记录数，上限为 1000 |

**成功响应**

状态码 `200 OK`：

| 字段 | 类型 | 说明 |
|---|---|---|
| `items` | 委托数组 | 最近创建的委托优先，最多 `limit` 条 |
| `total` | 整数 | 实际返回条数 |

**curl 示例**

```bash
curl http://localhost:8081/api/v1/delegations?limit=50 \
  -H "Authorization: Bearer ADMIN_TOKEN"
```

#### 撤销委托

| 属性 | 值 |
|---|---|
| HTTP 方法 | POST |
| URL 模式 | `/api/v1/delegations/{id}/revoke` |
| 认证要求 | Bearer Token |
| 资源标识 | 路径中的委托 ID |
| 请求头 | `Content-Type: application/json` |

**路径参数**

| 参数 | 类型 | 说明 |
|---|---|---|
| `id` | UUID | 要撤销的委托 ID |

**请求体字段**

| 字段 | 类型 | 是否必需 | 说明 |
|---|---|---:|---|
| `reason` | 字符串 | 否 | 撤销原因，未提供时使用默认值“revoked” |

**作用范围与权限要求**

撤销必须满足三点：

1. 当前主体具有对该委托对象的写访问权限，资源 ID 即委托 ID。
2. 当前主体必须是人工身份，智能体无法撤销委托。
3. 目标委托必须存在在当前租户中且尚未被撤销。

撤销不会删除记录，而是写入 `revoked_at`，使委托继续留在审计轨迹中。

**成功响应**

状态码 `200 OK`，返回更新后的委托记录，其中 `revoked_at` 有值。

**错误码**

| 状态码 | 错误码 | 触发条件 |
|---|---|---|
| 403 | 安全拒绝 | 缺少权限或不是人工主体 |
| 404 | `DELEGATION_NOT_FOUND` | 委托不在当前租户 |
| 409 | `DELEGATION_ALREADY_REVOKED` | 已经撤销过 |

**curl 示例**

```bash
curl -X POST http://localhost:8081/api/v1/delegations/DELEGATION_ID/revoke \
  -H "Authorization: Bearer ADMIN_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "reason": "采集任务已完成，停止自动代理写入"
  }'
```

**委托链如何影响后续源头数据的责任归属判定**

委托本身只声明“可以按此智能体身份执行哪些 G2 写入”，它不直接修改责任矩阵。真正的作用发生在数据摄入与质量事件链路中：

- 如果一条源系统事实是由被委托人发起的写入所产生，那么后续对这条数据来源的审核不应仅停留在原始协议主体或连接器身份上，而应沿委托链条回退到发出操作的实际委托方。
- 当某次写入被判定为受委托覆盖时，责任判定应当切换到被委托方，也就是真正的数据提供方，以便质量控制把问题追溯到真实的数据所有者。
- 如果委托已经撤销，那么之后的操作不能再使用该委托；但已有写入的历史仍应保留审计信息，便于追溯。

这一判定的关键在于区分三种身份：

| 身份类型 | 是否可能成为最终责任人 |
|---|---|
| 原始源系统连接身份 | 通常是数据提供方，但不一定是质量责任方 |
| 智能体身份 | 是被委托人，应作为操作执行者参与责任回溯 |
| 委托方或人工管理员 | 是授权方，应在授权范围、生命周期与撤销流程上承担管理责任 |

```mermaid
flowchart TD
    Start["写入请求进入"] --> LoadDelegation["根据 x-Act-As-Delegation 头加载委托"]
    LoadDelegation --> Valid{"委托是否存在<br/>且未过期且未撤销？"}
    Valid -->|"否"| UseCaller["使用调用方原始身份"]
    Valid -->|"是"| CheckActions["核验动作与对象类型是否匹配"]
    CheckActions --> Match{"是否匹配委托范围？"}
    Match -->|"否"| UseCaller
    Match -->|"是"| EffectiveDelegate["使用被委托智能体作为委托方"]
    EffectiveDelegate --> Assign["后续责任判定指向被委托方"]
    UseCaller --> Assign
```

**图表来源**
- [delegations.rs:224-448](file://crates/qms-api/src/routes/delegations.rs#L224-L448)
- [delegations.rs:72-110](file://crates/qms-api/src/routes/delegations.rs#L72-L110)

**本节来源**
- [delegations.rs:1-448](file://crates/qms-api/src/routes/delegations.rs#L1-L448)
- [act_as_delegations.sql:1-43](file://migrations/20261205000002_act_as_delegations.sql#L1-L43)

### 源头责任

#### 登记源头责任

| 属性 | 值 |
|---|---|
| HTTP 方法 | PUT |
| URL 模式 | `/api/v1/source-responsibilities/{source_system}` |
| 认证要求 | Bearer Token |
| 资源标识 | 路径中的源系统名称 |
| 请求头 | `Content-Type: application/json` |

**路径参数**

| 参数 | 类型 | 说明 |
|---|---|---|
| `source_system` | 字符串 | 源系统标识，用作租户内的唯一键 |

**请求体字段**

| 字段 | 类型 | 是否必需 | 说明 |
|---|---|---:|---|
| `dataset` | 字符串 | 是 | 数据集名称 |
| `master_system` | 字符串 | 是 | 主数据系统 |
| `business_owner` | 字符串 | 是 | 业务负责人 |
| `interface_owner` | 字符串 | 是 | 接口负责人 |
| `access_scope` | 字符串 | 是 | 访问范围 |
| `quality_purpose` | 字符串 | 是 | 质量用途 |
| `retention_requirement` | 字符串 | 是 | 数据保留要求 |
| `risk_level` | 枚举 | 是 | 风险等级 |
| `dry_run` | 布尔值 | 否 | 传入 true 时不落库 |

`risk_level` 允许值为 `LOW`、`MEDIUM`、`HIGH`、`CRITICAL`。任何非白名单值都会返回 422 校验错误。

**成功响应**

状态码 `200 OK`，响应体包括：

| 字段 | 类型 | 说明 |
|---|---|---|
| `source_system` | 字符串 | 源系统 |
| `dataset` | 字符串 | 数据集 |
| `master_system` | 字符串 | 主数据系统 |
| `business_owner` | 字符串 | 业务负责人 |
| `interface_owner` | 字符串 | 接口负责人 |
| `access_scope` | 字符串 | 访问范围 |
| `quality_purpose` | 字符串 | 质量用途 |
| `retention_requirement` | 字符串 | 保留要求 |
| `risk_level` | 字符串 | 风险等级 |

重复写入会使用幂等插入语句覆盖这些字段，同时记录审计条目，因此该接口既是“新建”也是“更新”。

**错误码**

| 状态码 | 错误码 | 触发条件 |
|---|---|---|
| 403 | `RESPONSIBILITY_HUMAN_ONLY` | 调用方不是人工身份 |
| 422 | 校验相关错误 | 字段缺失、空白或风险等级非法 |

**curl 示例**

```bash
curl -X PUT http://localhost:8081/api/v1/source-responsibilities/LIMS \
  -H "Authorization: Bearer QA_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "dataset": "微生物检验结果",
    "master_system": "LIMS",
    "business_owner": "qa-lims-owner@example.test",
    "interface_owner": "lims-data-owner@example.test",
    "access_scope": "读取 SITE-A 的检验结果",
    "quality_purpose": "放行决策与 CAPA 证据",
    "retention_requirement": "批有效期后保留 3 年",
    "risk_level": "HIGH"
  }'
```

#### 列出源头责任

| 属性 | 值 |
|---|---|
| HTTP 方法 | GET |
| URL 模式 | `/api/v1/source-responsibilities` |
| 认证要求 | Bearer Token |
| 资源标识 | 无 |

**成功响应**

状态码 `200 OK`：

| 字段 | 类型 | 说明 |
|---|---|---|
| `items` | 责任记录数组 | 按 `source_system` 升序 |
| `total` | 整数 | 返回条数 |

**curl 示例**

```bash
curl http://localhost:8081/api/v1/source-responsibilities \
  -H "Authorization: Bearer QA_TOKEN"
```

**作为默认责任归属表的语义**

该表表达的是“这个源系统的数据质量由谁负责”，而不是“谁有权写入”。它属于质量决策的前置条件：

- 平台需要能够指明业务负责人与接口负责人。
- 责任矩阵中的风险等级会参与数据新鲜度与同步差异的职责升级。
- 接口只接受人类身份写入，自动化连接器不能自己宣称责任方。
- 责任矩阵与数据契约共享同一个 `source_system` 维度，但语义不同：契约定义数据结构与健康阈值，责任矩阵定义人类问责边界。

**本节来源**
- [responsibility.rs:1-231](file://crates/qms-api/src/routes/responsibility.rs#L1-L231)
- [source_responsibilities.sql:1-31](file://migrations/20261206000015_source_responsibilities.sql#L1-L31)
- [source-responsibility.spec.ts:33-76](file://apps/web/e2e/source-responsibility.spec.ts#L33-L76)

### 源系统数据契约

#### 列出数据契约

| 属性 | 值 |
|---|---|
| HTTP 方法 | GET |
| URL 模式 | `/api/v1/source-contracts` |
| 认证要求 | Bearer Token |
| 资源标识 | 无 |

**成功响应**

状态码 `200 OK`：

| 字段 | 类型 | 说明 |
|---|---|---|
| `items` | 契约数组 | 按 `source_system` 升序 |
| `total` | 整数 | 返回条数 |

每条契约包含 `source_system`、`dataset`、`risk_level`、`required_fields`、`mapped_fields`、`denominator`、`minimum_completeness_bps`、`max_age_seconds`、`history_from`、`history_to` 与 `version_scheme`。

**curl 示例**

```bash
curl http://localhost:8081/api/v1/source-contracts \
  -H "Authorization: Bearer QA_TOKEN"
```

#### 设置源系统数据契约

| 属性 | 值 |
|---|---|
| HTTP 方法 | PUT |
| URL 模式 | `/api/v1/source-contracts/{source_system}` |
| 认证要求 | Bearer Token |
| 资源标识 | 路径中的源系统名称 |
| 请求头 | `Content-Type: application/json` |

**路径参数**

| 参数 | 类型 | 说明 |
|---|---|---|
| `source_system` | 字符串 | 契约覆盖的源系统 |

**请求体字段**

| 字段 | 类型 | 是否必需 | 说明 |
|---|---|---:|---|
| `dataset` | 字符串 | 是 | 数据集名称 |
| `risk_level` | 枚举 | 是 | 风险等级，取值同责任矩阵 |
| `required_fields` | 对象数组 | 是 | 必填字段 |
| `mapped_fields` | 字符串数组 | 是 | 已知的映射字段 |
| `denominator` | 枚举 | 是 | 完整率分母 |
| `minimum_completeness_bps` | 整数 | 是 | 最低完整率，单位为万分比 |
| `max_age_seconds` | 整数 | 否 | 可选的最大年龄 |
| `history_from` | 时间戳 | 否 | 历史范围起点 |
| `history_to` | 时间戳 | 否 | 历史范围终点 |
| `version_scheme` | 字符串 | 否 | 变更方案，缺省视为基于源版本 |
| `dry_run` | 布尔值 | 否 | 传入 true 不落库 |

`required_fields` 每项需要 `path` 和 `kind`，`kind` 目前支持 `TEXT`、`NUMBER`、`TIMESTAMP`、`BOOLEAN`。`denominator` 支持 `DECLARED_RECORDS` 与 `INGESTED_RECORDS`。

**成功响应**

状态码 `200 OK`，返回持久化的契约内容。重复写入会按 `(tenant_id, source_system)` 覆盖，并记录 `SOURCE_CONTRACT_SET` 审计事件。

**错误码**

| 状态码 | 错误码 | 触发条件 |
|---|---|---|
| 403 | `CONTRACT_HUMAN_ONLY` | 调用方不是人工身份 |
| 422 | 契约校验错误 | 必填字段、字段类型、分母、版本方案或风险等级无效 |
| 422 | 验证错误 | `required_fields` 或 `mapped_fields` 不是数组 |

**curl 示例**

```bash
curl -X PUT http://localhost:8081/api/v1/source-contracts/MES \
  -H "Authorization: Bearer QA_TOKEN" \
  -H "Content-Type: application/json" \
  -d '{
    "dataset": "微生物检验结果",
    "risk_level": "HIGH",
    "required_fields": [
      {"path": "sample_id", "kind": "TEXT"},
      {"path": "result_value", "kind": "NUMBER"},
      {"path": "tested_at", "kind": "TIMESTAMP"}
    ],
    "mapped_fields": ["sample_id", "result_value", "tested_at", "method"],
    "denominator": "DECLARED_RECORDS",
    "minimum_completeness_bps": 9000,
    "max_age_seconds": 86400
  }'
```

#### 检查接入就绪

| 属性 | 值 |
|---|---|
| HTTP 方法 | GET |
| URL 模式 | `/api/v1/source-contracts/{source_system}/readiness?sync_run_id=RUN_ID` |
| 认证要求 | Bearer Token |
| 资源标识 | 路径中的源系统名称 |

**路径参数**

| 参数 | 类型 | 说明 |
|---|---|---|
| `source_system` | 字符串 | 要检查契约的源系统 |

**查询参数**

| 参数 | 类型 | 说明 |
|---|---|---|
| `sync_run_id` | 字符串 | 可选；只评估该同步运行窗口 |

**成功响应**

状态码 `200 OK`。重要字段如下：

| 字段 | 类型 | 说明 |
|---|---|---|
| `source_system` | 字符串 | 源系统 |
| `dataset` | 字符串 | 数据集 |
| `risk_level` | 字符串 | 契约风险等级 |
| `sync_run_id` | 可空字符串 | 本次评估使用的同步运行 |
| `denominator_basis` | 字符串 | 分母类型 |
| `denominator` | 可空整数 | 声明分母 |
| `assessed_records` | 整数 | 参与评估的记录数 |
| `complete_records` | 整数 | 符合契约的记录数 |
| `completeness_bps` | 可空整数 | 万分数完整率 |
| `minimum_completeness_bps` | 整数 | 契约最低要求 |
| `field_anomaly_total` | 整数 | 字段异常总数 |
| `unmapped_fields` | 字符串数组 | 未被契约映射解释的字段 |
| `gaps` | 缺口对象数组 | 具体不符合项 |
| `ready` | 布尔值 | 是否满足契约约束 |
| `failure_samples` | 对象数组 | 前 50 个失败样本 |

**缺口码**

| 缺口码 | 含义 |
|---|---|
| `DENOMINATOR_UNKNOWN` | 指定了分母但未提供同步运行，因此分母未知 |
| `COMPLETENESS_BELOW_MINIMUM` | 实际完整率低于契约最低值 |
| `FIELD_ANOMALIES` | 出现字段缺失或类型不正确 |
| `UNMAPPED_FIELDS` | 载荷中存在契约映射中未解释的字段 |
| `HISTORY_NOT_COVERED` | 历史时间范围不完整 |

**错误码**

| 状态码 | 错误码 | 触发条件 |
|---|---|---|
| 404 | `SOURCE_CONTRACT_NOT_FOUND` | 该源系统没有已约定的契约 |
| 404 | `SYNC_RUN_NOT_FOUND` | 指定了 `sync_run_id` 但该同步运行不存在 |

**curl 示例**

```bash
curl "http://localhost:8081/api/v1/source-contracts/MES/readiness?sync_run_id=SYNC-CONTRACT-001" \
  -H "Authorization: Bearer QA_TOKEN"
```

如果没有同步运行，可省略查询参数：

```bash
curl http://localhost:8081/api/v1/source-contracts/MES/readiness \
  -H "Authorization: Bearer QA_TOKEN"
```

**就绪结果的语义**

`ready` 不是“该源系统是否在线”，而是“已摄入数据是否满足已约定契约”。例如：

- 完整率低于 `minimum_completeness_bps` 时，即使所有记录都有字段，`ready` 也会是 false。
- 存在缺失必填字段或类型错误时，字段异常计数会增加。
- 载荷中存在未在 `mapped_fields` 中的字段时，会出现在 `unmapped_fields`。
- 历史时间区间超出契约声明范围时，会报告 `HISTORY_NOT_COVERED`。
- 未提供 `sync_run_id` 且契约要求分母时，`denominator` 为 null，缺口中包含 `DENOMINATOR_UNKNOWN`。

**本节来源**
- [contract.rs:155-350](file://crates/qms-api/src/routes/contract.rs#L155-L350)
- [contract.rs:353-492](file://crates/qms-api/src/routes/contract.rs#L353-L492)
- [data-contract.spec.ts:120-200](file://apps/web/e2e/data-contract.spec.ts#L120-L200)
- [data-contract.spec.ts:200-265](file://apps/web/e2e/data-contract.spec.ts#L200-L265)
- [api.ts:470-551](file://apps/web/e2e/support/api.ts#L470-L551)

## 依赖关系与调用顺序

推荐的实施顺序如下：

```mermaid
flowchart LR
    A["第一步：设置数据契约"] --> B["第二步：摄入测试数据或导入存量数据"]
    B --> C["第三步：声明同步运行"]
    C --> D["第四步：调用就绪检查"]
    D --> E{"ready 是否为真？"}
    E -->|"否"| F["修复必填字段、类型、映射与历史范围"]
    F --> C
    E -->|"是"| G["第五步：登记源头责任"]
    G --> H["第六步：允许正式摄入并进入质量闭环"]
```

**关键依赖规则**

1. 必须先为源系统设置数据契约，否则 `readiness` 会返回 `SOURCE_CONTRACT_NOT_FOUND`。
2. 如果契约使用声明分母 `DECLARED_RECORDS`，应声明同步运行；否则完整率与分母可能不可用。
3. 就绪检查只报告现状，不会拦截写入。是否允许摄入应放在业务流程层或上游连接器中。
4. 责任矩阵不影响就绪诊断的数学结果，但它决定平台是否能指明业务负责人与接口负责人。
5. 数据摄入在读取记录的变更方案时会查询契约；契约中的 `version_scheme` 决定记录被视为版本化还是无版本。
6. 委托只在调用者传递 `x-Act-As-Delegation` 头并满足范围时才生效；否则使用原始调用方身份。

**本节来源**
- [contract.rs:455-492](file://crates/qms-api/src/routes/contract.rs#L455-L492)
- [source.rs:55-105](file://crates/qms-api/src/routes/source.rs#L55-L105)
- [data-contract.spec.ts:58-200](file://apps/web/e2e/data-contract.spec.ts#L58-L200)

## RLS 租户隔离的影响

三类配置表都启用了行级安全，并用 `qms_current_tenant()` 约束访问：

| 表 | RLS 行为 |
|---|---|
| `act_as_delegations` | 读取与写入时必须等于当前租户 |
| `source_responsibilities` | 读取与写入时必须等于当前租户 |
| `source_data_contracts` | 读取与写入时必须等于当前租户 |

因此，API 返回给调用方的结果天然局限于当前会话租户。即便调用者拥有跨租户能力，也不会通过这三个接口看到其他租户的委托、责任矩阵或契约。

**对列表接口的直接影响**

`GET /delegations`、`GET /source-responsibilities` 与 `GET /source-contracts` 均只读取 `tenant_id = ctx.tenant_id()` 的行。多租户环境下的分页 `limit` 只对当前租户结果集生效，不会跨租户累计。

**对查询结果的注意事项**

1. 删除委托不是物理删除，而是设置 `revoked_at`，但 RLS 仍会限制可见范围。
2. 责任矩阵与契约都以 `(tenant_id, source_system)` 作为主键或等效键，因此跨租户不可能互相覆盖同名源系统的配置。
3. 就绪诊断会在租户事务内扫描 `source_records` 与 `source_record_versions`，其可见性同样受 RLS 限制。
4. 如果调用方发现列表为空，应先确认是否使用了正确租户的令牌，而不是直接认为接口异常。

**本节来源**
- [act_as_delegations.sql:28-43](file://migrations/20261205000002_act_as_delegations.sql#L28-L43)
- [source_responsibilities.sql:19-31](file://migrations/20261206000015_source_responsibilities.sql#L19-L31)
- [source_data_contracts.sql:19-31](file://migrations/20261206000018_source_data_contracts.sql#L19-L31)
- [delegations.rs:296-318](file://crates/qms-api/src/routes/delegations.rs#L296-L318)
- [responsibility.rs:117-160](file://crates/qms-api/src/routes/responsibility.rs#L117-L160)
- [contract.rs:155-184](file://crates/qms-api/src/routes/contract.rs#L155-L184)

## 常见问题排查

### 撤销后委托仍然存在

这是预期行为。`POST /delegations/{id}/revoke` 设置 `revoked_at`，不删除行。这样设计是为了保留审计与合规轨迹。如果要判断委托是否仍然可用，必须同时检查：

1. `revoked_at` 是否为 null。
2. 当前时间是否早于 `expires_at`。
3. 当前请求是否携带正确的 `x-Act-As-Delegation` 头。
4. 当前动作与对象类型是否在委托的 `actions` 与 `object_types` 范围内。
5. 被委托身份仍处于启用状态。
6. 当前租户与该委托一致。

如果某个遗留委托不再适用却仍被使用，应优先排查调用方是否缓存了旧的委托 ID，或在业务侧是否仍有旧连接器、定时任务在重复提交该 ID。

### 就绪返回 not-ready

请按以下顺序检查：

| 排查项 | 查看位置 | 可能原因 |
|---|---|---|
| 契约是否存在 | `GET /source-contracts` | 未登记或源系统名称不一致 |
| 是否提供同步运行 | `?sync_run_id` | 使用声明分母但未声明窗口，导致分母未知 |
| 声明分母数量 | 同步运行记录 | 声明数量与实际摄入数量不一致 |
| 必填字段 | `gaps` 中的 `FIELD_ANOMALIES` | 出现 `MISSING` |
| 字段类型 | `gaps` 中的 `FIELD_ANOMALIES` | 出现 `WRONG_TYPE` |
| 未知字段 | `unmapped_fields` | 载荷中存在未列入 `mapped_fields` 的字段 |
| 完整率 | `completeness_bps` 与 `minimum_completeness_bps` | 低于契约要求 |
| 历史区间 | `HISTORY_NOT_COVERED` | `occurred_at` 范围未覆盖 `history_from` 或 `history_to` |

注意：`completion_rate` 不是固定指标，它以 `minimum_completeness_bps` 为基准；只有当 `is_ready()` 为 true 时，才算满足契约。

### 列表中没有目标数据

最常见原因是租户令牌错误。第二个常见原因是查询方向相反：`GET /source-contracts` 列出契约，不等于列出源记录。如果要看实际摄入记录，应使用源记录查询接口，而不是契约接口。

### 责任接口返回人工作业受限

如果收到 `RESPONSIBILITY_HUMAN_ONLY`，请确认请求使用的是人工账号的 Bearer Token，而不是智能体服务令牌。自动化任务不应自行登记责任矩阵；它可以通过审计日志或其他监控机制提醒人工维护。

### 同步运行的缺口一直存在

如果缺口长期存在，应先记录同步运行解释，说明记录数或数量差异的原因，并把责任人写明；随后重新核对源系统输出。只靠重试通常不会消除契约缺口，因为就绪检查比较的是结构与完整性，而不只是传输成功与否。

**本节来源**
- [delegations.rs:374-448](file://crates/qms-api/src/routes/delegations.rs#L374-L448)
- [contract.rs:353-492](file://crates/qms-api/src/routes/contract.rs#L353-L492)
- [data-contract.spec.ts:120-265](file://apps/web/e2e/data-contract.spec.ts#L120-L265)
- [source-responsibility.spec.ts:33-76](file://apps/web/e2e/source-responsibility.spec.ts#L33-L76)

## 性能注意事项

就绪检查每次都会：

1. 加载当前租户中的契约。
2. 读取对应的同步运行（如果提供了 `sync_run_id`）。
3. 扫描该源系统的最新记录版本载荷。
4. 计算字段异常、未知字段、历史覆盖范围与完整率。

因此，`GET /source-contracts/{source_system}/readiness` 的成本与记录规模正相关，尤其是未指定 `sync_run_id` 时会遍历整个源系统的已摄入记录。对于高吞吐源系统，频繁轮询会带来不必要的数据库扫描。

**建议的缓存策略**

| 策略 | 适用场景 | 理由 |
|---|---|---|
| 按源系统缓存就绪结果 | 界面展示或告警周期较长 | 契约与记录快照在短时间内的稳定性通常高于 UI 刷新频率 |
| 使用 `sync_run_id` 缩小范围 | 单次同步运行完成后复评 | 避免扫描全量记录 |
| 仅在契约变更后强制失效 | 契约写入会改变诊断语义 | 降低无意义的全量扫描 |
| 对前端改用定时拉取或事件推送 | 看板类需求 | 避免高频短轮询 |
| 将契约读结果纳入短期缓存 | 多次连续性检查 | `load_contract` 在同一请求内可能重复调用 |

**缓存失效时机**

1. 调用 `PUT /source-contracts/{source_system}` 成功后失效该源系统就绪缓存。
2. 责任矩阵变化不直接影响就绪诊断，但会影响责任归属与升级逻辑，因此责任缓存应有独立失效策略。
3. 委托撤销不会影响就绪检查，但它会影响调用身份的责任归属。
4. 如果有新的同步运行声明，应使针对该源的无参就绪缓存失效，因为有参就绪仍应以指定同步运行为准。

**其它性能建议**

- 列表接口已有默认排序与 `limit`，调用方不应去掉分页。
- 委托列表使用最近创建优先排序；大规模环境下应避免请求超大 `limit`。
- 源记录变更方案与契约读取在摄入与诊断路径中都可能发生，部署时应关注 PostgreSQL 上 `(tenant_id, source_system)` 索引使用情况。
- 就绪采样最多返回前 50 个失败样本，但仍会统计全部异常总数；不需要让调用方无限放大采样数量。

**本节来源**
- [contract.rs:455-492](file://crates/qms-api/src/routes/contract.rs#L455-L492)
- [delegations.rs:296-318](file://crates/qms-api/src/routes/delegations.rs#L296-L318)
- [api.ts:496-551](file://apps/web/e2e/support/api.ts#L496-L551)

## 结论

这套 API 由三条相互衔接的链路组成：

- 委托链解决“谁能以谁的名义写入 G2 数据”的问题，并通过 ID 引用、过期、撤销和动作/对象类型范围控制权限面。
- 源头责任矩阵解决“出了问题找谁”的问题，并明确人类是唯一可为源系统登记责任的主体。
- 数据契约解决“这条数据是否符合质量约定”的问题，就绪检查把契约转化为结构化诊断结果。

它们共同决定了后续质量决策中的数据来源可靠性与责任归属。实施时建议先设置契约并完成就绪校验，再登记责任矩阵，最后才将源系统投入正式质量流程。当智能体介入写入时，应将委托链纳入身份与责任判定，把最终责任落到真实的数据提供方。