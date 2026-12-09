# 数据与对象模型 API 封装

<cite>
**本文引用的文件**   
- [apps/web/src/shared/api/client.ts](file://apps/web/src/shared/api/client.ts)
- [apps/web/src/shared/api/data.ts](file://apps/web/src/shared/api/data.ts)
- [apps/web/src/shared/api/objects.ts](file://apps/web/src/shared/api/objects.ts)
- [apps/web/src/shared/api/qms.ts](file://apps/web/src/shared/api/qms.ts)
- [apps/web/src/shared/api/qmsData.ts](file://apps/web/src/shared/api/qmsData.ts)
- [apps/web/src/shared/api/schemas.ts](file://apps/web/src/shared/api/schemas.ts)
- [apps/web/src/shared/api/wire.ts](file://apps/web/src/shared/api/wire.ts)
- [apps/web/src/shared/types.ts](file://apps/web/src/shared/types.ts)
- [apps/web/src/features/events/SignaturePanel.tsx](file://apps/web/src/features/events/SignaturePanel.tsx)
- [apps/web/src/features/objects/objects.ts](file://apps/web/src/features/objects/objects.ts)
</cite>

## 目录

1. [介绍](#介绍)
2. [模块结构](#模块结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [端到端调用链示例](#端到端调用链示例)
8. [性能考量](#性能考量)
9. [常见错误排查](#常见错误排查)
10. [扩展新端点的完整步骤](#扩展新端点的完整步骤)
11. [结论](#结论)

### 介绍

本参考文档聚焦 `apps/web/src/shared/api` 中的上层前端数据抽象层。该层负责把后端 REST 响应转换为业务可读类型，再把表单输入转换为带幂等、版本控制和签名的服务端请求体。主要职责分为六类：

| 文件 | 职责 | 典型返回形态 |
|---|---|---|
| `client.ts` | HTTP 客户端、错误信封、Zod 成功响应契约校验、Token 与幂等头注入 | `Promise<T>`，失败时抛出结构化 `ApiError` |
| `schemas.ts` | 认证相关 Zod schema，定义 Actor、登录响应 | `Actor`、`LoginResponse` |
| `wire.ts` | 全部后端 wire type 的 Zod schema，对应 OpenAPI / 数据契约 | wire type 运行时校验结果 |
| `data.ts` | 质量域数据接口类型集合 | `QmsDataApi` |
| `qmsData.ts` | 事件、CAPA、召回、审计、Outbox、源系统新鲜度等数据方法实现 | `map*` 函数与 `createQmsDataApi` |
| `objects.ts` | 对象记录 CRUD、工作流转换、电子签名 | `ObjectRecord`、`createObjectsApi` |
| `qms.ts` | 认证入口的轻量封装 | `QmsApi` |

整体设计遵循“wire type → 业务类型”单向映射原则：后端字段名使用 snake_case，组件 Props 使用 camelCase，schema 是唯一的合法性边界。

**本节未直接分析具体代码行，因此不附“章节来源”。**

### 模块结构

```mermaid
graph TB
  UI["React 组件<br/>features/*"]
  Client["ApiClient<br/>client.ts"]
  Schemas["认证 schema<br/>schemas.ts"]
  Wire["Wire schema<br/>wire.ts"]
  DataApi["QmsDataApi 接口<br/>data.ts"]
  QmsData["QMS 数据实现<br/>qmsData.ts"]
  ObjectsApi["ObjectsApi 接口与实现<br/>objects.ts"]
  Qms["QmsApi 认证封装<br/>qms.ts"]

  UI --> DataApi
  UI --> ObjectsApi
  UI --> Qms
  DataApi --> QmsData
  QmsData --> Client
  QmsData --> Wire
  Qms --> Client
  Qms --> Schemas
  ObjectsApi --> Client
  ObjectsApi --> Wire
  Client --> Schemas
  QmsData --> Wire
```

**图源**

- [apps/web/src/shared/api/client.ts:35-83](file://apps/web/src/shared/api/client.ts#L35-L83)
- [apps/web/src/shared/api/qms.ts:1-31](file://apps/web/src/shared/api/qms.ts#L1-L31)
- [apps/web/src/shared/api/qmsData.ts:1-30](file://apps/web/src/shared/api/qmsData.ts#L1-L30)
- [apps/web/src/shared/api/objects.ts:1-8](file://apps/web/src/shared/api/objects.ts#L1-L8)

#### 导入边界说明

- `client.ts` 只依赖 zod 与通用错误体；它不感知任何质量域概念。
- `schemas.ts` 仅描述认证相关的 zod schema，不被 wire layer 引用。
- `wire.ts` 是所有后端字段的权威运行时契约，被 `qmsData.ts` 与 `objects.ts` 共享。
- `qmsData.ts` 同时引用 `data.ts` 的导出接口和 `types.ts` 的业务类型，承担多数 mapping 逻辑。
- `objects.ts` 只做对象记录路径与 map 逻辑，不直接引用业务质量域类型。
- `qms.ts` 位于最外层，仅依赖 `client.ts`、`schemas.ts` 以及登录表单类型。

**章节来源**

- [apps/web/src/shared/api/client.ts:1-10](file://apps/web/src/shared/api/client.ts#L1-L10)
- [apps/web/src/shared/api/schemas.ts:1-24](file://apps/web/src/shared/api/schemas.ts#L1-L24)
- [apps/web/src/shared/api/wire.ts:1-10](file://apps/web/src/shared/api/wire.ts#L1-L10)
- [apps/web/src/shared/api/data.ts:1-24](file://apps/web/src/shared/api/data.ts#L1-L24)

### 核心组件

#### ApiClient：统一请求与错误入口

`ApiClient.request` 承担以下职责：

1. 从 `getToken()` 读取 Bearer Token。
2. 写入 `Idempotency-Key`、`If-Match`、`Content-Type`。
3. 将非 2xx 响应解析为统一的错误结构，缺失合法错误信封时使用 `INVALID_ERROR_ENVELOPE`。
4. 成功响应必须提供 zod schema；未通过校验时返回明确的契约错误。

返回值始终由传入的 `schema` 决定，因此 `request<T>` 的泛型类型等于 wire 类型，而不是业务类型。业务类型在 `qmsData.ts` 或 `objects.ts` 中进一步映射。

```mermaid
flowchart TD
  Start(["请求发起"]) --> BuildHeaders["构造 Authorization<br/>Idempotency-Key<br/>If-Match<br/>Content-Type"]
  BuildHeaders --> Fetch["调用 fetchImpl"]
  Fetch --> Ok{"HTTP 是否成功？"}
  Ok -->|否| ParseError["尝试解析标准错误信封"]
  ParseError --> ErrorShape{"校验成功？"}
  ErrorShape -->|否| InvalidEnvelope["抛出 INVALID_ERROR_ENVELOPE"]
  ErrorShape -->|是| TypedError["抛出结构化 ApiError"]
  Ok -->|是| HasSchema{"是否指定 schema？"}
  HasSchema -->|否| NoSchemaError["抛出契约必填错误"]
  HasSchema -->|是| Validate["使用 zod.safeParse"]
  Validate --> Valid{"校验成功？"}
  Valid -->|否| ContractError["抛出 errors.contract"]
  Valid -->|是| ReturnTyped["返回已类型化响应"]
```

**图源**

- [apps/web/src/shared/api/client.ts:22-83](file://apps/web/src/shared/api/client.ts#L22-L83)

**章节来源**

- [apps/web/src/shared/api/client.ts:35-83](file://apps/web/src/shared/api/client.ts#L35-L83)

#### QmsApi：认证域轻量封装

`QmsApi` 目前只包含两个方法：

| 方法 | 后端端点 | 请求体 | 返回字段 |
|---|---|---|---|
| `login` | `POST /api/v1/auth/login` | `LoginCredentials` | `LoginResponse.token`、`LoginResponse.actor` |
| `me` | `GET /api/v1/auth/me` | 无 | `Actor` |

该实现不引入额外业务类型，只是用 zod schema 约束登录与当前主体响应。`me` 方法从响应对象中取出 `actor` 字段后再向上传递，属于“薄封装”风格。

**章节来源**

- [apps/web/src/shared/api/qms.ts:1-31](file://apps/web/src/shared/api/qms.ts#L1-L31)
- [apps/web/src/shared/api/schemas.ts:1-24](file://apps/web/src/shared/api/schemas.ts#L1-L24)

#### QmsDataApi：质量域数据接口语义层

`data.ts` 通过 `QmsDataApi` 声明了统一语义入口，包括事件、围堵、审计、自动 OQ、CAPA、召回、Outbox 与源系统新鲜度。这些方法不直接暴露后端 snake_case 字段，而是以业务动词命名，例如：

- `listEvents`、`getEvent`
- `listContainmentActions`、`createContainmentAction`
- `listAuditEntries`、`verifyAuditChain`
- `runAutoOq`
- `createCapa`、`submitCapaEffectiveness`
- `createRecall`、`listRecalls`、`submitRecallQuantities`
- `listOutboxMessages`、`replayOutboxMessage`
- `listSourceFreshness`

分页方面，当前事件查询使用 URL 参数形式，例如 `?limit=100`；后续扩展若引入游标列表，应沿用这一方式并保持 `qmsData.ts` 中的 wire 列表结构一致。

**章节来源**

- [apps/web/src/shared/api/data.ts:20-73](file://apps/web/src/shared/api/data.ts#L20-L73)
- [apps/web/src/shared/api/qmsData.ts:200-220](file://apps/web/src/shared/api/qmsData.ts#L200-L220)

#### ObjectsApi：对象记录与工作流封装

`objects.ts` 维护对象记录的统一 CRUD 与状态机操作。对外接口包括：

| 方法 | 后端端点 | 关键输入 | 返回类型 |
|---|---|---|---|
| `listContracts` | `GET /api/v1/objects` | 无 | `ObjectContractSummary[]` |
| `listRecords` | `GET /api/v1/objects/:objectType/records?limit=200` | 对象类型 | `ObjectRecord[]` |
| `getRecord` | `GET /api/v1/objects/:objectType/records/:recordId` | 对象类型、记录 ID | `ObjectRecord` |
| `createRecord` | `POST /api/v1/objects/:objectType/records` | 对象类型、payload | `ObjectRecord` |
| `reviseRecord` | `PATCH /api/v1/objects/:objectType/records/:recordId` | version、payloadPatch、linkedRefs | `ObjectRecord` |
| `transitionRecord` | `POST /api/v1/objects/:objectType/records/:recordId/transition` | toState、reason、可选 payloadPatch | `ObjectRecord` |
| `esignRecord` | `POST /api/v1/objects/:objectType/records/:recordId/esign` | password、signingMeaning、toState、reason | `ObjectRecord` |

所有写操作都生成随机幂等键，并默认带上 `dry_run: false`，避免测试场景误触发真实工作流。`transition` 与 `esign` 的区别在于：前者仅驱动状态迁移，后者附加密码与签名含义，并在服务侧完成签名约束检查。

对象类型路由参数通过 `objectType` 推导到后端地址段；对象合同则从 `/api/v1/objects` 获取可用 `transitions` 与 `states`。组件侧再结合当前 `status` 过滤出允许的动作。

**章节来源**

- [apps/web/src/shared/api/objects.ts:24-88](file://apps/web/src/shared/api/objects.ts#L24-L88)
- [apps/web/src/shared/api/objects.ts:89-247](file://apps/web/src/shared/api/objects.ts#L89-L247)
- [apps/web/src/features/objects/objects.ts:1-48](file://apps/web/src/features/objects/objects.ts#L1-L48)

### 架构总览

```mermaid
sequenceDiagram
    participant React as "React Hook 或组件"
    participant Data as "QmsDataApi / ObjectsApi"
    participant Client as "ApiClient.request"
    participant Server as "QMS 后端"
    participant Zod as "zod 运行时校验"

    React->>Data: "调用质量域或对象方法"
    Data->>Client: "携带 path、method、body、schema"
    Client->>Server: "发送 JSON 请求"
    Server-->>Client: "JSON 响应"
    Client->>Zod: "对成功响应执行 schema.parse"
    Zod-->>Client: "wire 类型或校验错误"
    Client-->>Data: "typed response"
    Data->>Data: "mapRecord / mapEvent / mapRecall"
    Data-->>React: "camelCase 业务类型"
```

**图源**

- [apps/web/src/shared/api/qmsData.ts:1-30](file://apps/web/src/shared/api/qmsData.ts#L1-L30)
- [apps/web/src/shared/api/objects.ts:120-247](file://apps/web/src/shared/api/objects.ts#L120-L247)
- [apps/web/src/shared/api/client.ts:35-83](file://apps/web/src/shared/api/client.ts#L35-L83)

### 详细组件分析

#### schemas.ts：认证契约与类型推导

`schemas.ts` 采用 zod 定义认证相关数据结构，并通过 `z.infer` 向前导出 TS 类型。

| Schema | 用途 | 关键字段 |
|---|---|---|
| `actorTypeSchema` | 限制 Actor 种类 | `HUMAN`、`AGENT`、`SYSTEM` |
| `actorSchema` | 登录后返回的主体信息 | `id`、`tenant_id`、`kind`、`display_name`、`roles`、`max_gate`、`allowed_source_systems` |
| `loginResponseSchema` | 登录响应契约 | `token`、`actor` |
| `meResponseSchema` | 当前主体响应契约 | `actor` |

`schemas.ts` 是认证域的底层契约，而 `qms.ts` 直接使用它完成类型安全封装。

```mermaid
classDiagram
    class Actor {
        +string id
        +string tenant_id
        +ActorType kind
        +string display_name
        +string[] roles
        +string max_gate
        +string[] allowed_source_systems
    }

    class LoginResponse {
        +string token
        +Actor actor
    }

    class Schemas {
        +actorTypeSchema
        +actorSchema
        +loginResponseSchema
        +meResponseSchema
    }

    Schemas : "infer" --> Actor
    Schemas : "infer" --> LoginResponse
```

**图源**

- [apps/web/src/shared/api/schemas.ts:1-24](file://apps/web/src/shared/api/schemas.ts#L1-L24)

**章节来源**

- [apps/web/src/shared/api/schemas.ts:1-24](file://apps/web/src/shared/api/schemas.ts#L1-L24)

#### wire.ts：后端 wire type 契约

`wire.ts` 定义所有后端响应的 zod schema，并大量使用 `z.looseObject`，使额外字段不会导致解析失败，适合与后端开放契约保持宽松兼容。

主要分组如下：

| 分组 | 代表 Schema | 说明 |
|---|---|---|
| 事件 | `eventWireSchema`、`eventListWireSchema` | 包含事件生命周期状态与闭包评估 |
| 围堵 | `containmentWireSchema`、`containmentListWireSchema` | 动作指令、证据与升级信息 |
| 审计 | `auditWireSchema`、`auditListWireSchema`、`auditVerifyWireSchema` | 审计条目与完整性校验 |
| CAPA | `capaWireSchema`、`effectivenessWireSchema` | 纠正预防措施计划与有效性结果 |
| 召回 | `recallWireSchema`、`recallListWireSchema`、`recallBalanceWireSchema` | 召回案例与数量平衡结果 |
| Outbox | `outboxWireSchema`、`outboxListWireSchema` | 异步投递消息 |
| 源系统健康 | `sourceFreshnessWireSchema`、`sourceFreshnessListWireSchema` | 同步新鲜度、责任矩阵与升级 |
| 对象记录 | `objectRecordWireSchema`、`objectRecordListWireSchema`、`objectContractWireSchema` | 对象记录、链接引用与工作流合同 |

对象工作流转换使用的 `objectTransitionWireSchema` 包含 `from`、`to`、`action`、`requires_signature`、`signing_meaning`，这是对象面板渲染可用 transition 的数据基础。

**章节来源**

- [apps/web/src/shared/api/wire.ts:1-303](file://apps/web/src/shared/api/wire.ts#L1-L303)

#### qmsData.ts：quality domain 数据方法与映射

`qmsData.ts` 集中实现了 `data.ts` 中声明的质量域方法。其关键映射函数为：

- `mapEvent`：把 `biz_code`、`trait_ref`、`closure_assessment`、`source_refs` 等 snake_case 字段转换为业务类型。
- `mapCapa`：用输入的 plan 内容回退缺失的服务端字段。
- `mapRecall`：处理 `recall_level`、`scope`、`started_at` 的空值。
- `mapContainment`：拼接可展示指令，并把证据数组映射为字符串列表。
- `mapOutbox`：从 `cloudevent.data` 中抽取命令与目标信息。

事件列表与单项事件的方法展示了标准的“wire → business type”模式：先按 `eventListWireSchema` 拿到列表，再逐项运行 `mapEvent`。

```mermaid
flowchart TD
  Request["listEvents / getEvent"] --> Fetch["client.request"]
  Fetch --> EventWire["eventListWireSchema / eventWireSchema"]
  EventWire --> MapEvent["mapEvent"]
  MapEvent --> BizEvent["QualityEvent"]
  BizEvent --> UI["事件列表与详情页组件"]
```

**图源**

- [apps/web/src/shared/api/qmsData.ts:31-104](file://apps/web/src/shared/api/qmsData.ts#L31-L104)
- [apps/web/src/shared/api/qmsData.ts:200-220](file://apps/web/src/shared/api/qmsData.ts#L200-L220)

**章节来源**

- [apps/web/src/shared/api/qmsData.ts:1-199](file://apps/web/src/shared/api/qmsData.ts#L1-L199)

#### objects.ts：对象记录映射与工作流转派

`objects.ts` 的核心是 `mapRecord`。它把蛇形字段如 `object_type`、`source_system`、`linked_refs` 转换为驼峰形式，并对空数组做防御性映射。

工作流能力通过 `listContracts` 获得 `states`、`initial_state` 和 `transitions`。组件层再根据当前 `status` 与 `availableTransitions` 计算下一步动作。创建、修订与状态切换都会把对象的 `version` 作为 `If-Match` 头传递，防止并发覆盖。

```mermaid
flowchart TD
  Start(["用户点击状态动作"]) --> ListContracts["listContracts"]
  ListContracts --> Transitions["根据当前 status 过滤 transitions"]
  Transitions --> Action{"是否需要签名？"}
  Action -->|否| Transition["POST transition"]
  Action -->|是| Esign["POST esign"]
  Transition --> MapRecord["mapRecord"]
  Esign --> MapRecord
  MapRecord --> Refresh["刷新 ObjectRecord"]
  Refresh --> UI["对象列表与详情"]
```

**图源**

- [apps/web/src/shared/api/objects.ts:120-247](file://apps/web/src/shared/api/objects.ts#L120-L247)
- [apps/web/src/features/objects/objects.ts:12-31](file://apps/web/src/features/objects/objects.ts#L12-L31)

**章节来源**

- [apps/web/src/shared/api/objects.ts:89-247](file://apps/web/src/shared/api/objects.ts#L89-L247)

#### SignaturePanel：签名交互到对象签名端的点

`SignaturePanel` 是前端状态签名的人机入口。它接收 `actorType`、阻塞清单与 `onSign`，内部校验密码后调用上层方法。对象记录的 `EsignObjectRecordInput` 与之对齐，包含 `password`、`signingMeaning`、`toState` 和 `reason`。

当 `CLOSE` 存在闭包阻塞时，界面禁止提交；提交失败后以错误键形式返回给 i18n 层。这与 `esignRecord` 的后端签名语义保持一致。

**章节来源**

- [apps/web/src/features/events/SignaturePanel.tsx:1-73](file://apps/web/src/features/events/SignaturePanel.tsx#L1-L73)
- [apps/web/src/shared/api/objects.ts:70-88](file://apps/web/src/shared/api/objects.ts#L70-L88)

### 依赖关系分析

```mermaid
graph LR
  Types["shared/types.ts"]
  Schemas["shared/api/schemas.ts"]
  Wire["shared/api/wire.ts"]
  Client["shared/api/client.ts"]
  DataApi["shared/api/data.ts"]
  QmsData["shared/api/qmsData.ts"]
  Objects["shared/api/objects.ts"]
  Qms["shared/api/qms.ts"]

  Types --> DataApi
  Types --> QmsData
  Schemas --> Qms
  Wire --> QmsData
  Wire --> Objects
  Client --> Qms
  Client --> QmsData
  Client --> Objects
  DataApi --> QmsData
```

**图源**

- [apps/web/src/shared/api/qmsData.ts:1-30](file://apps/web/src/shared/api/qmsData.ts#L1-L30)
- [apps/web/src/shared/api/objects.ts:1-8](file://apps/web/src/shared/api/objects.ts#L1-L8)
- [apps/web/src/shared/api/qms.ts:1-7](file://apps/web/src/shared/api/qms.ts#L1-L7)

依赖方向可归纳为三层：

1. **契约层**：`schemas.ts`、`wire.ts`、`types.ts` 不依赖其他 api 模块。
2. **客户端层**：`client.ts` 仅提供 `request`。
3. **业务客户端层**：`qms.ts`、`qmsData.ts`、`objects.ts` 组合 `client.ts` 与 schema，对外暴露 `QmsApi`、`QmsDataApi`、`ObjectsApi`。

反向依赖不应发生：`types.ts`、`schemas.ts`、`wire.ts`、`client.ts` 均不导入 `qmsData.ts` 或 `objects.ts`，这保证了契约可以独立于业务方法复用于 e2e 或服务端类型对照。

**章节来源**

- [apps/web/src/shared/api/data.ts:1-24](file://apps/web/src/shared/api/data.ts#L1-L24)
- [apps/web/src/shared/api/objects.ts:1-8](file://apps/web/src/shared/api/objects.ts#L1-L8)
- [apps/web/src/shared/api/qms.ts:1-7](file://apps/web/src/shared/api/qms.ts#L1-L7)

### 端到端调用链示例

以下以“列出质量事件”为例，说明一次完整调用如何贯穿各层。

```mermaid
sequenceDiagram
    participant Hook as "React Query hook"
    participant Layer as "createQmsDataApi.listEvents"
    participant Client as "createApiClient.request"
    participant Schema as "eventListWireSchema"
    participant Mapper as "mapEvent"
    participant Response as "QualityEvent[]"

    Hook->>Layer: "调用 listEvents"
    Layer->>Client: "GET /api/v1/events?limit=100"
    Client->>Client: "加入 Authorization 与 Content-Type"
    Client->>Schema: "校验响应 items 数组"
    Schema-->>Client: "事件 wire 条目"
    Client->>Mapper: "mapEvent"
    Mapper-->>Hook: "camelCase QualityEvent 列表"
    Hook-->>UI: "渲染事件表"
```

同样，对象记录的创建链如下：

```mermaid
sequenceDiagram
    participant UI as "对象创建表单"
    participant Objects as "createObjectsApi.createRecord"
    participant Client as "createApiClient.request"
    participant Wire as "objectRecordWireSchema"
    participant WireMap as "mapRecord"

    UI->>Objects: "CreateObjectRecordInput"
    Objects->>Client: "POST 对象类型记录"
    Client->>Wire: "校验 object_record_wire_schema"
    Wire-->>Client: "object_record wire"
    Client->>WireMap: "mapRecord"
    WireMap-->>Objects: "ObjectRecord"
    Objects-->>UI: "刷新对象记录"
```

关键约束：

- 所有成功响应都必须有 zod schema。
- 组件最终看到的属性名一律为驼峰。
- 后端 snake_case 字段仅在 wire 层出现。
- 版本号通过 `If-Match` 控制修订。
- 写请求统一附加幂等键与 `dry_run: false`。

[本节为调用链流程说明，图中节点来自实际模块，但流程图是整体调用示意，不逐行绑定源码，因此不附加图源。]

### 性能考量

当前前端层的几个实现特性有助于减少不必要开销：

- 列表查询直接指定 `limit`，避免服务端返回过大数据集。
- wire schema 使用 `z.looseObject`，降低因服务端新增字段而导致解析失败的概率。
- `optionalString` 等小工具避免在渲染路径上执行复杂条件分支。
- `mapOutbox` 对 CloudEvent data 做安全的 object 判断，避免类型异常导致的额外 re-render。

可扩展优化空间包括：

- 将 limit 纳入缓存 key，确保不同分页参数产生独立缓存。
- 对于事件、对象记录等大响应，可对 `payload` 按需展开而非全量 diff。
- 长轮询场景可在 `RequestOptions.signal` 中传入 AbortSignal，配合 React Query 的 `refetchOnWindowFocus` 配置做清理。

[本节为通用优化建议，不直接分析特定代码行，因此不附“章节来源”。]

### 常见错误排查

#### 422 或 schema 校验失败

如果 zod 校验失败，当前实现会进入成功响应分支，然后抛出明确错误。前端需要区分两类错误：

| 现象 | 可能原因 | 排查方式 |
|---|---|---|
| 抛出“契约必填错误” | 响应缺少 zod schema | 确认请求调用处传入了 `schema` |
| 抛出“errors.contract” | 响应字段名称或类型不符合 wire schema | 对比 `wire.ts` 中对应 schema 与后端响应 |
| 网络层抛 `ApiError` | HTTP 非 2xx | 查看 `code`、`message`、`details`、`requestId` |

特别注意：校验失败不是普通 HTTP 422，也可能是后端返回 200 但字段格式不对。应以 wire schema 作为第一诊断依据。

#### 分页游标错误

当前列表端点使用 `limit` 参数，例如事件列表 `?limit=100`、对象记录 `?limit=200`。若未来引入游标，需要满足：

- 请求体或查询参数明确携带游标。
- wire 层增加游标字段 schema。
- `map*` 函数保留原始游标或将其包装成新的业务游标类型。
- React Query 的查询 key 必须包含游标。

当前列表中不存在独立的 `cursor` 字段，若出现游标行为差异，应先检查实际后端响应是否与 `wire.ts` 中的 `items` + `total` 结构一致。

#### 租户隔离 403

403 通常来自平台侧的租户、站点或角色访问控制，不属于 `schemas.ts` 或 `wire.ts` 的职责。排查顺序应为：

1. 使用 `login` 返回的 `tenant_id` 确认当前会话所属租户。
2. 确认 `Actor.allowed_source_systems` 是否包含数据源。
3. 检查对象资源是否跨租户或超出 `max_gate`。
4. 查看服务器返回的错误信封，尤其是 `request_id`，便于服务端联查。
5. 对对象更新注意 `If-Match` 版本是否正确，版本不匹配也可能触发权限或冲突错误。

**章节来源**

- [apps/web/src/shared/api/client.ts:1-34](file://apps/web/src/shared/api/client.ts#L1-L34)
- [apps/web/src/shared/api/schemas.ts:1-24](file://apps/web/src/shared/api/schemas.ts#L1-L24)

### 扩展新端点的完整步骤

#### 第一步：定义 zod wire schema

在 `wire.ts` 中新增后端响应 schema，优先使用 `z.looseObject`，并对枚举值进行显式约束。如果响应为列表，请定义 `items` 数组 schema。

```mermaid
flowchart TD
  NewEndpoint["新增后端端点"] --> CheckExisting["是否存在已有 wire schema？"]
  CheckExisting -->|是| ExtendExisting["复用或扩展现有 schema"]
  CheckExisting -->|否| DefineSchema["定义 zod looseObject"]
  DefineSchema --> ListWrapper["为列表定义 items 包裹"]
  ExtendExisting --> NextStep["下一步：业务映射"]
  ListWrapper --> NextStep
```

**图源**

- [apps/web/src/shared/api/wire.ts:220-303](file://apps/web/src/shared/api/wire.ts#L220-L303)

#### 第二步：补充 wire 与 wire-to-busines 映射

如果新端点在质量域，建议在 `qmsData.ts` 中添加专用 map 函数，并对外暴露于 `QmsDataApi`。如果新端点是对象记录，则在 `objects.ts` 中添加 `map*` 或复用 `mapRecord`。

映射时应遵守 camelCase 约定，并对空值进行回退处理，避免 UI 收到 undefined。

#### 第三步：在 client 封装中定义 method

- 质量域方法放在 `QmsDataApi` 与 `createQmsDataApi`。
- 对象记录方法放在 `ObjectsApi` 与 `createObjectsApi`。
- 认证方法放在 `QmsApi` 与 `createQmsApi`。
- 每个写方法都应设置 `idempotencyKey` 与 `dry_run`，必要时设置 `ifMatch`。

#### 第四步：添加 React Query hook

在上层 feature 中引入对应 api 方法，并结合 `queryKey`、`refetchInterval`、`retry`、`AbortSignal` 管理缓存与取消。新查询应与旧查询保持相同命名规范，例如：

- `useListEvents`
- `useGetEvent`
- `useListObjects`
- `useGetObjectRecord`
- `useCreateObjectRecord`

#### 第五步：校验回归

新增 wire schema 后，建议为 `qmsData.ts` 或 `wire.ts` 添加测试用例，至少覆盖：

- 完整响应
- 可选字段缺失
- 枚举取值合法
- 嵌套数组为空
- 版本或时间字段形状变化

```mermaid
flowchart TD
  Step1["第一步：wire schema"] --> Step2["第二步：map 映射"]
  Step2 --> Step3["第三步：client 封装"]
  Step3 --> Step4["第四步：React Query hook"]
  Step4 --> Step5["第五步：回归测试"]
  Step5 --> Done["上线前核对 openapi 契约"]
```

**图源**

- [apps/web/src/shared/api/data.ts:20-73](file://apps/web/src/shared/api/data.ts#L20-L73)
- [apps/web/src/shared/api/objects.ts:24-88](file://apps/web/src/shared/api/objects.ts#L24-L88)
- [apps/web/src/shared/api/qms.ts:8-31](file://apps/web/src/shared/api/qms.ts#L8-L31)

**章节来源**

- [apps/web/src/shared/api/wire.ts:1-303](file://apps/web/src/shared/api/wire.ts#L1-L303)
- [apps/web/src/shared/api/data.ts:1-73](file://apps/web/src/shared/api/data.ts#L1-L73)
- [apps/web/src/shared/api/objects.ts:1-247](file://apps/web/src/shared/api/objects.ts#L1-L247)
- [apps/web/src/shared/api/qms.ts:1-31](file://apps/web/src/shared/api/qms.ts#L1-L31)

### 结论

该 API 封装层以 zod schema 为唯一数据契约，形成“wire type → 业务类型”清晰且可测试的转换边界。`client.ts` 保证请求结构正确，`schemas.ts` 保护认证契约，`wire.ts` 保护后端契约，`qmsData.ts` 与 `objects.ts` 分别负责质量域对象与领域对象的语义方法，`qms.ts` 提供最小化认证入口。

新增端点时应先在 wire 层声明契约，再编写映射函数，最后在业务 client 中注册方法并补充 query hook 和回归测试。这种分层方式既能防止前端直接散落 snake_case 字段，也能在后端变更时快速定位校验失败位置。

[本节为总结，不直接分析特定源码行，因此不附“章节来源”。]