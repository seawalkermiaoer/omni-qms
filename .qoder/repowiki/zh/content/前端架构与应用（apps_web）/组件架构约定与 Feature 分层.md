# 组件架构约定与 Feature 分层

<cite>
**本文档引用的文件**
- [main.tsx](file://apps/web/src/main.tsx)
- [App.tsx](file://apps/web/src/App.tsx)
- [WorkbenchPage.tsx](file://apps/web/src/features/workbench/WorkbenchPage.tsx)
- [EventWorkbench.tsx](file://apps/web/src/features/events/EventWorkbench.tsx)
- [SignaturePanel.tsx](file://apps/web/src/features/events/SignaturePanel.tsx)
- [TransitionPanel.tsx](file://apps/web/src/features/events/TransitionPanel.tsx)
- [CapaSection.tsx](file://apps/web/src/features/capa/CapaSection.tsx)
- [CapaPanel.tsx](file://apps/web/src/features/capa/CapaPanel.tsx)
- [ContainmentPanel.tsx](file://apps/web/src/features/containment/ContainmentPanel.tsx)
- [ObjectsSection.tsx](file://apps/web/src/features/objects/ObjectsSection.tsx)
- [OutboxSection.tsx](file://apps/web/src/features/outbox/OutboxSection.tsx)
- [RecallSection.tsx](file://apps/web/src/features/recalls/RecallSection.tsx)
- [SourceFreshnessSection.tsx](file://apps/web/src/features/sync/SourceFreshnessSection.tsx)
- [LoginForm.tsx](file://apps/web/src/features/auth/LoginForm.tsx)
- [AutoOqPanel.tsx](file://apps/web/src/features/autooq/AutoOqPanel.tsx)
- [types.ts](file://apps/web/src/shared/types.ts)
- [navigation.ts](file://apps/web/src/shared/navigation.ts)
- [client.ts](file://apps/web/src/shared/api/client.ts)
- [data.ts](file://apps/web/src/shared/api/data.ts)
- [session.tsx](file://apps/web/src/shared/auth/session.tsx)
- [ErrorBoundary.tsx](file://apps/web/src/shared/components/ErrorBoundary.tsx)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心组件职责](#核心组件职责)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录：新增 Feature 标准清单](#附录新增-feature-标准清单)

## 引言

本仓库采用基于能力分区的 Web 前端架构。`src/features` 按业务领域划分，每个 Feature 负责自己的 UI、局部状态和远端交互；`src/shared` 提供 API、认证上下文、全局类型、国际化、可复用控件以及导航定义。页面以 `*Page.tsx` 作为编排层，面板以 `*Panel.tsx` 为展示或交互式子区域，`*Section.tsx` 代表一个完整业务区块，表单则以 `*Form.tsx` 封装输入校验与提交契约。

系统以 `@tanstack/react-query` 管理远端数据缓存，仅将用户输入、选择状态和界面开关保留在本地 `useState` 中。API 层统一通过 `ApiClient` 发出请求并使用 Zod 进行响应契约校验，错误会包装成带 HTTP 状态、错误码与请求标识的 `ApiError`，便于界面翻译与追踪。

## 项目结构

```mermaid
graph TB
    Main["入口 main.tsx"]
    AppRoot["应用 App.tsx"]
    Router["路由与 Shell"]
    Session["SessionProvider<br/>会话上下文"]
    QueryClient["QueryClientProvider<br/>查询缓存"]

    subgraph "业务功能"
        Auth["auth<br/>登录表单"]
        Workbench["workbench<br/>事件编排页"]
        Events["events<br/>事件详情、签名、状态迁移"]
        Capa["capa<br/>纠正预防措施"]
        Containment["containment<br/>围堵动作"]
        Objects["objects<br/>对象记录工作区"]
        Outbox["outbox<br/>出站消息重放"]
        Recalls["recalls<br/>召回事项"]
        Sync["sync<br/>源数据新鲜度"]
        AutoOQ["autooq<br/>自动化资格确认"]
        Audit["audit<br/>审计校验"]
    end

    subgraph "共享能力"
        SharedAPI["shared/api<br/>客户端与数据契约"]
        SharedAuth["shared/auth<br/>会话 Provider"]
        SharedTypes["shared/types<br/>跨组件公共类型"]
        SharedUI["shared/components<br/>错误边界等通用组件"]
        SharedNav["shared/navigation<br/>导航定义"]
    end

    Main --> AppRoot
    AppRoot --> QueryClient
    AppRoot --> Session
    Session --> Router
    Router --> Workbench
    Router --> Objects
    Router --> Outbox
    Router --> Recalls
    Router --> Sync
    Router --> AutoOQ
    Router --> Audit
    Router --> Auth

    Workbench --> Events
    Workbench --> Capa
    Workbench --> Containment
    Events --> SharedTypes
    Capa --> SharedTypes
    Outbox --> SharedTypes
    Objects --> SharedAPI
    SharedAPI --> SharedTypes
    Session --> SharedAPI
    SharedNav --> Router
```

**图表来源**
- [main.tsx:1-30](file://apps/web/src/main.tsx#L1-L30)
- [App.tsx:1-70](file://apps/web/src/App.tsx#L1-L70)
- [navigation.ts:1-55](file://apps/web/src/shared/navigation.ts#L1-L55)
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)

项目结构的核心是三层职责分离：

| 层级 | 目录 | 职责 |
|---|---|---|
| 应用装配层 | `main.tsx`、`App.tsx` | 创建客户端、QueryClient、会话 Provider、路由、布局外壳 |
| 业务能力层 | `src/features/*` | 页面编排、面板渲染、表单输入、远端查询与变更 |
| 共享层 | `src/shared/*` | API 客户端、数据类型、认证上下文、通用 UI、导航表与国际化 |

**章节来源**
- [main.tsx:1-30](file://apps/web/src/main.tsx#L1-L30)
- [App.tsx:1-70](file://apps/web/src/App.tsx#L1-L70)
- [navigation.ts:1-55](file://apps/web/src/shared/navigation.ts#L1-L55)

## 核心组件职责

### Feature 目录与职责边界

Feature 名称应与业务能力一致，并遵循以下约定。

| 目录 | 主要职责 | 典型导出 | 关键实现文件 |
|---|---|---|---|
| `features/auth` | 登录凭证输入、登录失败显示、密码规则提示 | `LoginForm` | [LoginForm.tsx](file://apps/web/src/features/auth/LoginForm.tsx) |
| `features/workbench` | 以事件为核心的工作区编排 | `WorkbenchPage` | [WorkbenchPage.tsx](file://apps/web/src/features/workbench/WorkbenchPage.tsx) |
| `features/events` | 质量事件详情、引用证据、闭包阻塞判断、签名和状态迁移 | `EventWorkbench`、`SignaturePanel`、`TransitionPanel` | [EventWorkbench.tsx](file://apps/web/src/features/events/EventWorkbench.tsx)、[SignaturePanel.tsx](file://apps/web/src/features/events/SignaturePanel.tsx)、[TransitionPanel.tsx](file://apps/web/src/features/events/TransitionPanel.tsx) |
| `features/capa` | CAPA 计划录入与有效性评估 | `CapaSection`、`CapaPanel`、`CapaPlanForm` | [CapaSection.tsx](file://apps/web/src/features/capa/CapaSection.tsx)、[CapaPanel.tsx](file://apps/web/src/features/capa/CapaPanel.tsx) |
| `features/containment` | 围堵动作创建与执行结果展示 | `ContainmentPanel`、`ContainmentForm` | [ContainmentPanel.tsx](file://apps/web/src/features/containment/ContainmentPanel.tsx) |
| `features/objects` | 对象类型、记录列表、创建、跳转、链接与状态流转 | `ObjectsSection` | [ObjectsSection.tsx](file://apps/web/src/features/objects/ObjectsSection.tsx) |
| `features/outbox` | 未发送出站消息列表及手动重放 | `OutboxSection` | [OutboxSection.tsx](file://apps/web/src/features/outbox/OutboxSection.tsx) |
| `features/recalls` | 召回创建、范围与级别维护、数量对账 | `RecallSection`、`RecallPanel` | [RecallSection.tsx](file://apps/web/src/features/recalls/RecallSection.tsx) |
| `features/sync` | 数据源同步健康度与升级责任人 | `SourceFreshnessSection` | [SourceFreshnessSection.tsx](file://apps/web/src/features/sync/SourceFreshnessSection.tsx) |
| `features/autooq` | 运行自动资格确认报告 | `AutoOqPanel` | [AutoOqPanel.tsx](file://apps/web/src/features/autooq/AutoOqPanel.tsx) |
| `features/audit` | 审计链校验结果呈现 | `AuditVerifyPanel` | [AuditVerifyPanel.tsx](file://apps/web/src/features/audit/AuditVerifyPanel.tsx) |

命名约定如下：

1. **页面编排**使用 `*Page.tsx`，例如 `WorkbenchPage`。它聚合查询、变更和子组件，不承载深层表单逻辑。
2. **业务分区**使用 `*Section.tsx`，例如 `CapaSection`、`RecallSection`、`OutboxSection`、`SourceFreshnessSection`、`ObjectsSection`。它负责整块业务的读取、选择态和命令。
3. **子面板**使用 `*Panel.tsx`，例如 `CapaPanel`、`ContainmentPanel`、`AutoOqPanel`、`SignaturePanel`、`TransitionPanel`，用于渲染单条实体、单项操作或一组关联字段。
4. **表单**使用 `*Form.tsx`，例如 `CapaPlanForm`、`ContainmentForm`，只负责把用户输入组装成父级定义的输入接口。
5. **纯函数与领域常量**放在同目录下的 `.ts` 文件中，例如 `closure.ts`、`recall.ts`、`status.ts`、`objects.ts`。
6. **测试**以 `*.test.tsx` 或 `*.test.ts` 与源码同级放置。

**章节来源**
- [App.tsx:1-40](file://apps/web/src/App.tsx#L1-L40)
- [WorkbenchPage.tsx:1-40](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L1-L40)
- [CapaSection.tsx:1-20](file://apps/web/src/features/capa/CapaSection.tsx#L1-L20)
- [OutboxSection.tsx:1-25](file://apps/web/src/features/outbox/OutboxSection.tsx#L1-L25)
- [ObjectsSection.tsx:1-40](file://apps/web/src/features/objects/ObjectsSection.tsx#L1-L40)

### shared 共享能力分类

| 共享分类 | 职责 | 复用规则 |
|---|---|---|
| `shared/api` | HTTP 客户端、Schema 与 API 接口定义 | Feature 不得绕过 `ApiClient` 直接 `fetch`；必须传入 Zod Schema 验证返回结构 |
| `shared/auth` | 会话恢复、登录、登出、Actor 信息 | 登录后才能访问业务 Shell；`useSession` 必须在 `SessionProvider` 内调用 |
| `shared/components` | 错误边界、证据引用行等可复用 UI | 错误边界挂载到最外层，Feature 内部仍要显式处理可恢复错误 |
| `shared/lib` | 工具库（当前为空节点） | 仅放无视图副作用的纯函数与格式化辅助 |
| `shared/locales` | 多语言键值 | 新增标签应优先加入对应语言文件，不在组件内硬编码中文或英文 |

`shared/types.ts` 定义跨 Feature 共享的数据模型；`shared/api/data.ts` 定义前端消费的后端数据接口。`QmsDataApi` 是业务功能的主要数据契约；具体 HTTP 行为由 `shared/api/client.ts` 承担。

**章节来源**
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)
- [data.ts:1-73](file://apps/web/src/shared/api/data.ts#L1-L73)
- [session.tsx:1-98](file://apps/web/src/shared/auth/session.tsx#L1-L98)
- [types.ts:1-80](file://apps/web/src/shared/types.ts#L1-L80)

## 架构总览

整体请求生命周期如下：

```mermaid
sequenceDiagram
    participant Entry as "入口 main.tsx"
    participant App as "App.tsx"
    participant Query as "QueryClientProvider"
    participant Session as "SessionProvider"
    participant Route as "工作区页面"
    participant Feature as "feature 面板"
    participant Data as "QmsDataApi"
    participant Client as "ApiClient"
    participant Server as "后端 API"

    Entry->>App: 构造 api、dataApi、objectsApi、storage
    App->>Query: 创建 QueryClient 并注入
    App->>Session: 提供 api 与 storage
    Session-->>App: 恢复已保存 token
    App->>Route: 进入工作区页面
    Route->>Data: listEvents()
    Data->>Client: request(path, { schema })
    Client->>Server: GET /... + Authorization
    Server-->>Client: JSON
    Client->>Client: zod.safeParse
    Client-->>Data: 校验后的 QualityEvent[]
    Data-->>Route: 缓存数据
    Route->>Feature: 传入 event、onSave、blockers
    Feature->>Data: createContainmentAction(...)
    Data->>Client: request with idempotency
    Client-->>Data: 成功或 ApiError
    Data-->>Feature: 触发 onSuccess 或 onError
    Route->>Query: invalidateQueries([event, audit, containment])
```

**图表来源**
- [main.tsx:10-30](file://apps/web/src/main.tsx#L10-L30)
- [App.tsx:56-80](file://apps/web/src/App.tsx#L56-L80)
- [WorkbenchPage.tsx:22-75](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L22-L75)
- [client.ts:45-83](file://apps/web/src/shared/api/client.ts#L45-L83)

### Props 传递约定

页面组合遵循“数据与命令分离”的原则：

| 组件类型 | 输入来源 | 常见 Props | 输出路径 |
|---|---|---|---|
| `*Page` | router、api、actor | `api`、`actorType` | 调用子组件并转发 onXxx |
| `*Section` | 所属页面的 query/mutation | `api`、`eventId` 或其他资源 ID | 自身持有 mutation，回调子表单 |
| `*Panel` | 具体数据与事件回调 | `capa`、`result`、`event`、`onSubmitEffectiveness` | 向父层暴露单一输入结构 |
| `*Form` | 用户输入 | `eventId`、业务必填字段 | 将表单对象交给父层 mutation |
| 表单控件 | 共享组件 | `rows`、`onChange`、`labelPrefix` | 通过回调更新局部状态 |

`EventWorkbenchProps` 声明 `event` 与 `onSave(input)`；`CapaPanelProps` 声明 `onSubmitEffectiveness(input)`；`SignaturePanelProps` 声明 `onSign(input)`；`TransitionPanelProps` 声明 `onTransition(input)`。这种单向 props 流避免了面板之间互相调用远端方法。

**章节来源**
- [EventWorkbench.tsx:1-25](file://apps/web/src/features/events/EventWorkbench.tsx#L1-L25)
- [CapaPanel.tsx:1-25](file://apps/web/src/features/capa/CapaPanel.tsx#L1-L25)
- [SignaturePanel.tsx:1-30](file://apps/web/src/features/events/SignaturePanel.tsx#L1-L30)
- [TransitionPanel.tsx:1-25](file://apps/web/src/features/events/TransitionPanel.tsx#L1-L25)

## 详细组件分析

### 编排页面示例：WorkbenchPage

`WorkbenchPage` 是本次约定的代表性编排页。它接收 `QmsDataApi` 和 `ActorType`，自己维护所选事件的本地 id，然后并发获取事件详情、围堵动作和审计轨迹。

```mermaid
flowchart TD
    Start(["WorkbenchPage 初始化"]) --> Select["选中 eventId 或默认第一个事件"]
    Select --> EventList["查询事件列表"]
    EventList --> Detail["根据 activeId 查询事件详情"]
    Detail --> Containment["查询围堵动作"]
    Detail --> Audit["查询审计条目"]
    Containment --> Render["渲染事件列表与详情"]
    Audit --> Render
    Render --> UserSelection{"用户切换事件"}
    UserSelection -->|"是"| Detail
    UserSelection -->|"否"| Mutation
    Mutation["修订、签名、迁移、创建围堵"] --> Revalidate["使相关 queryKey 失效"]
    Revalidate --> Detail
    Revalidate --> Containment
    Revalidate --> Audit
```

**图表来源**
- [WorkbenchPage.tsx:20-42](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L20-L42)
- [WorkbenchPage.tsx:44-75](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L44-L75)
- [WorkbenchPage.tsx:77-135](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L77-L135)

关键约定包括：

1. **远端列表与详情分开查询。** `['events']` 与 `['event', activeId]`、`['containment', activeId]`、`['audit', activeId]` 使用稳定且随上下文变化的 queryKey。
2. **详情按需请求。** `getEvent` 通过 `enabled: activeId !== null` 避免空 ID 请求。
3. **所有写操作通过 mutation 完成。** 修订、签名、状态迁移和围堵创建分别映射到对应的 API。
4. **成功后主动失效关联查询。** `onSuccess` 同时刷新事件、事件列表和审计，保证组合界面一致。
5. **错误通过 `translateError` 转语言键。** `ApiError` 携带服务端错误或协议错误码。
6. **本地状态仅保存交互瞬态值。** `selectedId` 控制活动项，其余数据来自 `react-query`。
7. **导航栏使用 `aria-label` 与 `aria-current`。** 按钮型列表提供键盘可达的当前项指示。
8. **可观察内容使用语义标签。** 事件详情用 `article`，列表分组用 `nav`，审计区用 `section` 和 `h3`。

#### WorkbenchPage 与子组件组合

```mermaid
classDiagram
    class WorkbenchPage {
        +api QmsDataApi
        +actorType ActorType
        +selectedId string | null
        +handleSave(eventId, version, description, reasonForChange) Promise
        +handleSign(eventId, input) Promise
        +handleTransition(eventId, input) Promise
        +handleCreateContainment(eventId, input) Promise
    }
    class EventWorkbench {
        +event QualityEvent
        +onSave(input) Promise~void~
    }
    class SignaturePanel {
        +actorType ActorType
        +blockers string[]
        +onSign(input) Promise~void~
    }
    class TransitionPanel {
        +currentStatus EventStatus
        +onTransition(input) void
    }
    class ContainmentPanel {
        +action ContainmentAction
    }
    class CapaSection {
        +api QmsDataApi
        +eventId string | null
    }

    WorkbenchPage --> EventWorkbench : "事件详情与修订"
    WorkbenchPage --> SignaturePanel : "签署与闭包阻塞检查"
    WorkbenchPage --> TransitionPanel : "状态迁移"
    WorkbenchPage --> ContainmentPanel : "显示已有围堵"
    WorkbenchPage --> CapaSection : "CAPA 区块"
```

**图表来源**
- [WorkbenchPage.tsx:15-40](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L15-L40)
- [EventWorkbench.tsx:12-25](file://apps/web/src/features/events/EventWorkbench.tsx#L12-L25)
- [SignaturePanel.tsx:12-30](file://apps/web/src/features/events/SignaturePanel.tsx#L12-L30)
- [TransitionPanel.tsx:12-25](file://apps/web/src/features/events/TransitionPanel.tsx#L12-L25)
- [CapaSection.tsx:1-20](file://apps/web/src/features/capa/CapaSection.tsx#L1-L20)

### 事件工作区：EventWorkbench

`EventWorkbench` 不是远端数据的拥有者，它只负责显示质量事件的描述、引用证据和行业特征，并把修改原因与版本传给父层的修订 mutation。

它的本地状态包括：描述文本、变更原因、当前选中的引用证据、以及用户尚未提交时的错误。校验失败时保留结构化错误键，避免语言切换后错误丢失。

**章节来源**
- [EventWorkbench.tsx:1-40](file://apps/web/src/features/events/EventWorkbench.tsx#L1-L40)

### 签名与状态迁移

`SignaturePanel` 负责：

1. 展示当前 Actor 类型。
2. 让用户选择审查或关闭含义。
3. 校验密码。
4. 根据闭包阻塞项禁用关闭动作。
5. 将 `{ password, signingMeaning }` 通过 `onSign` 上抛。

`TransitionPanel` 根据当前状态过滤目标状态，并要求迁移理由非空，再把 `{ toState, reason }` 交给父层。

**章节来源**
- [SignaturePanel.tsx:1-73](file://apps/web/src/features/events/SignaturePanel.tsx#L1-L73)
- [TransitionPanel.tsx:1-65](file://apps/web/src/features/events/TransitionPanel.tsx#L1-L65)

### CAPA 分区

`CapaSection` 持有 CAPA 计划、有效性结果与错误三个本地状态，并通过两个 mutation 连接后端：

1. `createCapa`：提交根因、标准、指标与评审人。
2. `submitCapaEffectiveness`：提交有效性结果与证据。

`CapaPanel` 完成有效性表单的本地校验，包括证据引用、评审人、审核时间必须位于观测窗口之后、以及度量结果不能为空。

**章节来源**
- [CapaSection.tsx:1-75](file://apps/web/src/features/capa/CapaSection.tsx#L1-L75)
- [CapaPanel.tsx:1-60](file://apps/web/src/features/capa/CapaPanel.tsx#L1-L60)

### 围堵动作

`ContainmentPanel` 是无副作用展示组件，它通过 `action` 属性渲染指令、状态、指令 ID、源系统、真实状态、验证时间与可选升级信息。当 `actualState` 为空时，显示未回执提示；对 `MANUAL_FALLBACK` 等词表外的值也提供兜底渲染。

**章节来源**
- [ContainmentPanel.tsx:1-50](file://apps/web/src/features/containment/ContainmentPanel.tsx#L1-L50)

### 对象工作区

`ObjectsSection` 是较复杂的对象工作区。它加载对象合同、记录列表、单条记录详情，支持创建、链接、状态转移与电子签名。其重要约定是：

- 工作流状态属于后端契约，前端不得直接写入 `status`。
- 绑定对象类型的页面必须严格匹配合同，不展示其他契约。
- 查询 key 包含 `object-contracts`、`object-records`、`object-record` 及外链对象类型，以便独立失效。
- 错误保持 cause 引用，让界面可用 `translateError` 翻译。

**章节来源**
- [ObjectsSection.tsx:1-90](file://apps/web/src/features/objects/ObjectsSection.tsx#L1-L90)

### 出站消息重放

`OutboxSection` 过滤掉已发布消息，只显示仍可能人工干预的消息。它使用选择态 `activeId`、重放原因和错误态。提交前先校验原因非空，再调用 `replayOutboxMessage`，成功后清空原因并使 outbound 查询失效。

**章节来源**
- [OutboxSection.tsx:1-80](file://apps/web/src/features/outbox/OutboxSection.tsx#L1-L80)

### 召回分区

`RecallSection` 管理召回级别、范围与开始时间，列出既有召回项，并在用户确认后提交数量对账。成功时设置余额结果并清除错误；失败时通过 `errorMessage` 尝试解析 API 错误码，再用 i18n 回退。

**章节来源**
- [RecallSection.tsx:1-70](file://apps/web/src/features/recalls/RecallSection.tsx#L1-L70)

### 数据源新鲜度

`SourceFreshnessSection` 是典型的只读查询区块。它为每个源系统计算限制是否达成、列出未对账运行、风险等级、责任人与升级对象。当责任方为空时仍如实展示空态，而不隐藏数据。

**章节来源**
- [SourceFreshnessSection.tsx:1-82](file://apps/web/src/features/sync/SourceFreshnessSection.tsx#L1-L82)

### 自动资格确认

`AutoOqPanel` 是一个被动展示的 Panel。它接收 `pending`、`report` 与 `onRun`，计算通过/失败的数量并展示黄金循环步骤。失败项以 `role="alert"` 高亮，但不会自行发起请求。

**章节来源**
- [AutoOqPanel.tsx:1-40](file://apps/web/src/features/autooq/AutoOqPanel.tsx#L1-L40)

## 依赖关系分析

```mermaid
graph LR
    Types["shared/types.ts"]
    DataApi["shared/api/data.ts"]
    Client["shared/api/client.ts"]
    Session["shared/auth/session.tsx"]
    ErrorBoundary["shared/components/ErrorBoundary.tsx"]
    Navigation["shared/navigation.ts"]

    Auth["auth/LoginForm.tsx"]
    Workbench["workbench/WorkbenchPage.tsx"]
    Events["events/*Panel.tsx"]
    Capa["capa/*Section.tsx & *Panel.tsx"]
    Containment["containment/*Panel.tsx"]
    Objects["objects/ObjectsSection.tsx"]
    Outbox["outbox/OutboxSection.tsx"]
    Recalls["recalls/RecallSection.tsx"]
    Sync["sync/SourceFreshnessSection.tsx"]
    AutoOQ["autooq/AutoOqPanel.tsx"]

    Auth --> Types
    Auth --> Session
    Workbench --> DataApi
    Workbench --> Events
    Workbench --> Capa
    Workbench --> Containment
    Events --> Types
    Events --> Session
    Capa --> Types
    Capa --> DataApi
    Objects --> DataApi
    Objects --> Types
    Outbox --> DataApi
    Outbox --> Types
    Recalls --> DataApi
    Recalls --> Types
    Sync --> DataApi
    Sync --> Types
    AutoOQ --> Types
    Application["App.tsx"] --> Navigation
    Application --> Session
    Application --> ErrorBoundary
    Client --> Types
```

**图表来源**
- [types.ts:1-80](file://apps/web/src/shared/types.ts#L1-L80)
- [data.ts:1-73](file://apps/web/src/shared/api/data.ts#L1-L73)
- [client.ts:1-30](file://apps/web/src/shared/api/client.ts#L1-L30)
- [App.tsx:1-20](file://apps/web/src/App.tsx#L1-L20)
- [WorkbenchPage.tsx:1-20](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L1-L20)

### 分层依赖原则

1. `shared` 不得反向依赖 `features`。例如 `shared/api/data.ts` 只引入极少量真正属于数据契约的类型，不应成为 Feature 间通信通道。
2. Feature 只能通过 `shared/types.ts` 或 `shared/api/*.ts` 交换类型与 API 方法。
3. 页面级组合由 `App.tsx` 和路由壳决定，不要在 Feature 内 import 其他 Feature 的路由配置。
4. 会话、QueryClient、i18n 通过 Context 或 hook 获取，不要逐层透传多余参数。
5. 导航配置集中在 `shared/navigation.ts`，页面标题、图标、路径都从该表导出。

**章节来源**
- [App.tsx:1-40](file://apps/web/src/App.tsx#L1-L40)
- [navigation.ts:1-55](file://apps/web/src/shared/navigation.ts#L1-L55)

## 性能考量

当前前端已在多个位置实现了合理策略：

1. **查询启用条件：** 详情类查询通过 `enabled` 阻止无效请求。
2. **缓存键颗粒化：** `['event', activeId]`、`['containment', activeId]`、`['audit', activeId]` 保证只有受影响区块失效。
3. **只读页面无需 mutation：** `SourceFreshnessSection` 仅使用 `useQuery`。
4. **列表+详情模式：** 列表一次加载，点击后再拉取详情。
5. **Mutation 后置失效：** 写操作完成后才失效相关 queryKey，避免全量重载。
6. **`queryClient.clear()` 在登出时清理缓存。**

优化建议：

- 如果事件列表持续增长，应考虑分页或滚动加载。
- 高频状态变更的表单可以考虑 `useMemo` 或受控字段延迟校验，减少每轮 render。
- 对外部大图或长证据文本，建议懒加载或折叠展开。
- 大型对象工作区的表格可以进一步做虚拟滚动，但需先确保列宽与无障碍标签稳定。

本节为一般性指导，不直接分析特定文件。

## 故障排查指南

### 常见反模式与替代方案

| 反模式 | 表现 | 推荐做法 |
|---|---|---|
| 组件内直接使用 `fetch` | 无法共享缓存、无法触发全局查询失效、缺少 Zod 校验 | 统一通过 `QmsDataApi` 和 `ApiClient` 发出请求 |
| 跨 Feature 共享 State | 一个 Feature 修改另一个 Feature 的状态 | 改为通过路由参数、URL、父层 props 或 API 层返回新数据 |
| 循环依赖 | A Feature import B，B 又 import A 的组件 | 将公共数据结构放入 `shared/types.ts` 或提取独立模块 |
| 把服务端状态放入本地 state | 刷新后丢失、不同组件状态不一致 | 使用 `react-query` queryKey 存储数据 |
| 忽略错误契约 | 网络异常导致运行时崩溃 | 捕获 `ApiError`，并用 `translateError` 转为语言键 |
| 表单无 label 与 aria | 辅助技术无法识别字段 | 使用 `htmlFor`、`id`、`aria-invalid`、`role="alert"` |

### 认证异常流程

```mermaid
stateDiagram-v2
    [*] --> 匿名
    匿名 --> 恢复中 : "恢复 sessionStorage 令牌"
    恢复中 --> 已认证 : "me 查询成功"
    恢复中 --> 匿名 : "令牌失效"
    已认证 --> 恢复中 : "刷新 token"
    匿名 --> 已认证 : "login 成功"
    已认证 --> 匿名 : "logout 与清理缓存"
```

**图表来源**
- [session.tsx:25-65](file://apps/web/src/shared/auth/session.tsx#L25-L65)
- [App.tsx:80-130](file://apps/web/src/App.tsx#L80-L130)

### 可访问性与样式隔离约定

可访问性要求：

1. 所有表单输入必须有对应 `label`。
2. `label` 使用 `htmlFor` 或包裹元素，避免孤儿 `<span>`。
3. 错误信息使用 `role="alert"`。
4. 动态列表使用 `aria-label` 标注目的。
5. 活动项使用 `aria-current`。
6. 图片与图标若有纯装饰用途，使用 `aria-hidden`；若表达含义，使用标题或描述。
7. 导航跳过链接应指向主内容。
8. 密码字段添加 `autoComplete="current-password"`。
9. 输入无效时使用 `aria-invalid`，错误段落使用唯一 id 并通过 `aria-describedby` 关联。
10. 键盘可达：按钮、select、input 均使用原生语义元素，不使用自定义不可聚焦 div 模拟按钮。

样式隔离约定：

1. CSS 类名使用小写字母、单词和短横线，例如 `workbench-page`、`workbench-detail`、`containment-panel`、`outbox-section`、`transition-panel`、`signature-panel`、`capa-section`。
2. 类名描述视觉区块，不包含业务状态词；状态变化通过 JS 切换 class 或使用颜色、边框表达。
3. 组件样式与组件同名，方便查找与维护。
4. 共享样式放置在 `styles.css`，Feature 专属样式放在 Feature 目录内，避免跨领域污染。
5. 不要把业务文案写进 class；文案一律走 i18n。

**章节来源**
- [LoginForm.tsx:45-66](file://apps/web/src/features/auth/LoginForm.tsx#L45-L66)
- [WorkbenchPage.tsx:115-135](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L115-L135)
- [OutboxSection.tsx:120-145](file://apps/web/src/features/outbox/OutboxSection.tsx#L120-L145)
- [ErrorBoundary.tsx:25-39](file://apps/web/src/shared/components/ErrorBoundary.tsx#L25-L39)

### 错误处理层次

`ErrorBoundary` 拦截 React 树中的渲染错误，并展示重试入口。应用顶层还有一层 `QueryClient` 全局重试与取消策略。HTTP 层的 `ApiClient` 会把协议错误和服务器错误规范化为 `ApiError`，而 Feature 层把 `ApiError` 映射为 i18n 键。

**章节来源**
- [ErrorBoundary.tsx:1-39](file://apps/web/src/shared/components/ErrorBoundary.tsx#L1-L39)
- [client.ts:1-44](file://apps/web/src/shared/api/client.ts#L1-L44)
- [App.tsx:56-72](file://apps/web/src/App.tsx#L56-L72)

## 结论

这套架构的关键是清晰的边界：`src/shared` 提供平台能力，`src/features` 表达业务能力，`src/App.tsx` 负责装配和 Shell。`*Page` 负责编排，`*Section` 负责一块业务，`*Panel` 展示单个领域对象，`*Form` 把用户输入规整为父级契约。所有远端数据使用 `react-query`，本地 state 只用于短暂交互。错误、认证、国际化、类型与导航都进入共享层，从而降低 Feature 之间的耦合。

遵循这些约定后，新增业务能力时只需要新建一个 feature 目录、一份 API 方法、若干 Panel 与 Section，并把新路由纳入导航表即可。

## 附录：新增 Feature 标准清单

新增一个完整 Feature 时，建议按以下清单准备。

| 文件 | 必要性 | 职责 |
|---|---:|---|
| `src/features/<feature>/<Feature>Section.tsx` | 必选 | 页面级编排：查询、选择态、mutation 与子组件 |
| `src/features/<feature>/<Feature>Panel.tsx` | 常用 | 单条记录或单次操作的展示与输入 |
| `src/features/<feature>/<Feature>Form.tsx` | 表单复杂时 | 表单输入与字段级校验，返回约定输入对象 |
| `src/features/<feature>/<feature>.ts` | 需要时 | 纯函数、枚举映射、领域常量 |
| `src/features/<feature>/<Feature>.test.tsx` | 必选 | 测试 Panel 或 Form |
| `src/features/<feature>/<Feature>Section.test.tsx` | 必选 | 测试 Section 的组合与 mutation 流程 |
| `src/shared/types.ts` 或 `src/shared/api/*.ts` | 按数据契约 | 新增共享类型或 API 方法 |
| `src/shared/locales/*.ts` | 必选 | 新增 i18n 键 |
| `src/shared/navigation.ts` | 新增可访问菜单时 | 注册路径、标签与图标 |
| 组件样式文件 | 建议 | 放在同一 feature 目录内 |

推荐的创建顺序：

1. 先在 `shared/types.ts` 或 `shared/api/data.ts` 声明输入输出类型。
2. 在 Feature 目录创建 `*Section.tsx`，建立 queryKey 和 mutation。
3. 创建 `*Panel.tsx`，接收数据与回调。
4. 创建 `*Form.tsx`，封装字段校验。
5. 补充 i18n 键与测试。
6. 将新路由接入 `App.tsx` 和 `navigation.ts`。
7. 在 Page 中使用 `QmsDataApi`，而不是直接调用底层 `fetch`。
8. 最后运行相关 test，确认查询失效与错误提示符合预期。

**章节来源**
- [App.tsx:1-30](file://apps/web/src/App.tsx#L1-L30)
- [navigation.ts:1-55](file://apps/web/src/shared/navigation.ts#L1-L55)
- [WorkbenchPage.tsx:1-182](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L1-L182)