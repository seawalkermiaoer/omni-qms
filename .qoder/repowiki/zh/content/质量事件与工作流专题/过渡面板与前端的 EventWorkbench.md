# 过渡面板与前端的 EventWorkbench

<cite>
**本文引用的文件**   
- [TransitionPanel.tsx](file://apps/web/src/features/events/TransitionPanel.tsx)
- [EventWorkbench.tsx](file://apps/web/src/features/events/EventWorkbench.tsx)
- [status.ts](file://apps/web/src/features/events/status.ts)
- [closure.ts](file://apps/web/src/features/events/closure.ts)
- [ClosureGate.tsx](file://apps/web/src/features/events/ClosureGate.tsx)
- [SignaturePanel.tsx](file://apps/web/src/features/events/SignaturePanel.tsx)
- [WorkbenchPage.tsx](file://apps/web/src/features/workbench/WorkbenchPage.tsx)
- [App.tsx](file://apps/web/src/App.tsx)
- [navigation.ts](file://apps/web/src/shared/navigation.ts)
- [client.ts](file://apps/web/src/shared/api/client.ts)
- [qmsData.ts](file://apps/web/src/shared/api/qmsData.ts)
- [data.ts](file://apps/web/src/shared/api/data.ts)
- [types.ts](file://apps/web/src/shared/types.ts)
- [act-as-delegation.spec.ts](file://apps/web/e2e/act-as-delegation.spec.ts)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构与边界](#项目结构与边界)
3. [核心组件职责](#核心组件职责)
4. [架构总览](#架构总览)
5. [关键组件分析](#关键组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能与刷新机制](#性能与刷新机制)
8. [典型用户操作路径](#典型用户操作路径)
9. [常见问题排查](#常见问题排查)
10. [结论](#结论)

## 简介

本文聚焦质量事件处理前端中的两个相邻但职责清晰的前端能力：

- **过渡面板 `TransitionPanel`**：用于展示当前事件允许的目标状态，校验流转原因，并调用服务端的 `transition` 接口。它不直接操作网络，而是通过 React 组件属性把用户选择上抛给父级工作台。
- **工作台 `EventWorkbench`**：负责渲染单个事件的完整描述、来源证据、引证、修订保存表单；状态切换、签署、围堵和审计轨迹由更外层的 `WorkbenchPage` 统一管理。

需要特别说明的是，代码库中事件列表的当前实现使用 `QueryClient` 缓存 `events` 查询键。现有查询并未在构造 URL 时拼接 `type=`、`status=`、`?from-source=` 之类的搜索或分页参数，也没有使用无限滚动。因此本文将准确说明已有行为：服务端请求是固定限制长度的一次性列表拉取，前端按租户/对象标识在服务端侧进行数据隔离，而不是在当前文件中进行客户端分页筛选。

## 项目结构与边界

相关文件集中在 React 应用 `apps/web` 下，分为三类：

| 层次 | 主要文件 | 责任 |
|---|---|---|
| 路由与登录外壳 | [App.tsx](file://apps/web/src/App.tsx)、[navigation.ts](file://apps/web/src/shared/navigation.ts) | 注册 `/` 与 `/events` 路由，解析导航菜单，注入 API 实例 |
| 工作台中枢 | [WorkbenchPage.tsx](file://apps/web/src/features/workbench/WorkbenchPage.tsx) | 拉取事件列表、选中事件、挂载 `EventWorkbench`、`TransitionPanel`、签署与审计 |
| 事件细节面板 | [EventWorkbench.tsx](file://apps/web/src/features/events/EventWorkbench.tsx)、[TransitionPanel.tsx](file://apps/web/src/features/events/TransitionPanel.tsx)、[status.ts](file://apps/web/src/features/events/status.ts)、[closure.ts](file://apps/web/src/features/events/closure.ts) | 事件描述、状态标签、状态选项、关闭阻断项文案 |
| 数据与网络封装 | [client.ts](file://apps/web/src/shared/api/client.ts)、[qmsData.ts](file://apps/web/src/shared/api/qmsData.ts)、[data.ts](file://apps/web/src/shared/api/data.ts)、[types.ts](file://apps/web/src/shared/types.ts) | HTTP 请求包装、Zod schema 验证、类型定义与具体业务 API |

```mermaid
graph TB
    App["应用外壳<br/>App.tsx"] --> Navigation["导航配置<br/>navigation.ts"]
    App --> Workbench["工作台容器<br/>WorkbenchPage.tsx"]
    Workbench --> EventDetails["事件详情面板<br/>EventWorkbench.tsx"]
    Workbench --> Transition["状态过渡面板<br/>TransitionPanel.tsx"]
    Transition --> Status["状态词表<br/>status.ts"]
    Workbench --> Audit["审计轨迹"]
    Workbench --> DataApi["QmsDataApi 实现<br/>qmsData.ts"]
    DataApi --> HttpClient["统一 HTTP 客户端<br/>client.ts"]
    DataApi --> Types["业务类型<br/>types.ts"]
```

**图示来源**

- [App.tsx:200-250](file://apps/web/src/App.tsx#L200-L250)
- [navigation.ts:1-55](file://apps/web/src/shared/navigation.ts#L1-L55)
- [WorkbenchPage.tsx:1-182](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L1-L182)
- [TransitionPanel.tsx:1-65](file://apps/web/src/features/events/TransitionPanel.tsx#L1-L65)
- [client.ts:40-83](file://apps/web/src/shared/api/client.ts#L40-L83)
- [qmsData.ts:140-240](file://apps/web/src/shared/api/qmsData.ts#L140-L240)

**章节来源**

- [App.tsx:1-200](file://apps/web/src/App.tsx#L1-L200)
- [navigation.ts:1-55](file://apps/web/src/shared/navigation.ts#L1-L55)
- [WorkbenchPage.tsx:1-182](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L1-L182)

## 核心组件职责

### TransitionPanel：只做状态过渡的用户界面

`TransitionPanel` 接收当前事件状态，并通过 `onTransition` 回调把用户意图上抛。它的职责包括：

1. **过滤目标状态**：从全局事件状态列表 `eventStatuses` 中剔除当前状态，只暴露可达目标。默认值优先取剩余第一个状态，回退到 `'OPEN'`。
2. **表单校验**：提交前检查原因字段。若去除首尾空白后为空，则设置 `error` 显示国际化错误提示，不会调用外部回调。
3. **本地状态管理**：用 `useState` 维护 `toState`、`reason` 和 `error`，不持有远程数据。
4. **无副作用调用**：组件内部不调用 API，也不触发列表刷新；成功刷新由父级 `WorkbenchPage` 的 react-query mutation 完成。

需要注意一个边界条件：如果当前所有状态都被排除导致 `targets` 为空数组，初始选择会回退到 `'OPEN'`。此时仍可通过下拉框选择其他可用状态。

```mermaid
flowchart TD
    Start["打开过渡面板"] --> LoadTargets["从 eventStatuses 中剔除当前状态"]
    LoadTargets --> SetDefaults["初始化目标状态与原因"]
    SetDefaults --> WaitSubmit["等待用户填写原因并提交"]
    WaitSubmit --> Validate["校验原因是否为空"]
    Validate --> IsEmpty{"是否仅含空白？"}
    IsEmpty -->|是| ShowError["设置错误提示"]
    IsEmpty -->|否| ClearError["清空错误提示"]
    ClearError --> CallCallback["调用 onTransition"]
    ShowError --> End["保持当前视图"]
    CallCallback --> End
```

**图示来源**

- [TransitionPanel.tsx:18-35](file://apps/web/src/features/events/TransitionPanel.tsx#L18-L35)
- [status.ts:1-17](file://apps/web/src/features/events/status.ts#L1-L17)

**章节来源**

- [TransitionPanel.tsx:1-65](file://apps/web/src/features/events/TransitionPanel.tsx#L1-L65)
- [status.ts:1-17](file://apps/web/src/features/events/status.ts#L1-L17)

### EventWorkbench：事件详情与变更记录

`EventWorkbench` 不是事件列表组件。它接收已经选中的 `QualityEvent`，并渲染：

- 当前状态的可视化标签。
- 业务编号或事件标识。
- 来源引用列表。
- 行业特质引用及其负载。
- 可展开的引证区块。
- 描述文本区与变更原因输入框。
- 版本号的提交入口。

提交时先判断变更原因是否非空，再把 `{ description, reasonForChange, version }` 交给外层传入的 `onSave`。失败时包装为 `{ key, cause }` 的统一错误对象，交由 i18n 的 `translateError` 展示。

它不包含列表查询、分页、`type=` 或 `status=` 筛选，这些逻辑不在本组件内。

**章节来源**

- [EventWorkbench.tsx:1-102](file://apps/web/src/features/events/EventWorkbench.tsx#L1-L102)

### WorkbenchPage：列表、选中态与真实刷新点

`WorkbenchPage` 是本次专题的实际数据枢纽：

- 使用 `useQuery` 以 `['events']` 为查询键拉取事件列表。
- 从结果中选择第一个事件 id 作为默认活动事件。
- 使用 `[activeId]` 变化驱动的单独查询取得事件详情、围堵动作与审计记录。
- 使用 `invalidateQueries` 在修订、签署、状态过渡、围堵创建成功后主动刷新事件、审计等查询键。
- 将 `event.status` 和 `onTransition` 传给 `TransitionPanel`。
- 将 `blockers` 与 `actorType` 分别传给签署组件与关闭相关 UI。

这意味着：真正让“过渡按钮之后列表更新”生效的地方是 mutation 的 `onSuccess`，而不是组件自身。

**章节来源**

- [WorkbenchPage.tsx:1-182](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L1-L182)

## 架构总览

下面的序列图描述了一次完整的状态过渡调用链。前端组件只是数据与操作的中间层，真正的服务契约在 `qmsData.ts` 与 HTTP 客户端中完成。

```mermaid
sequenceDiagram
    participant User as "用户"
    participant TP as "TransitionPanel"
    participant WBP as "WorkbenchPage"
    participant MQ as "react-query Mutation"
    participant QMS as "createQmsDataApi.transitionEvent"
    participant Client as "createApiClient.request"
    participant Server as "服务端 transition 接口"

    User->>TP: "选择目标状态并填写原因"
    TP->>TP: "校验原因非空"
    TP->>WBP: "调用 onTransition"
    WBP->>MQ: "mutate(eventId + toState + reason)"
    MQ->>QMS: "transitionEvent(input)"
    QMS->>Client: "POST /api/v1/events/{id}/transition"
    Client->>Server: "HTTP 请求"
    Server-->>Client: "HTTP 响应 + Zod 契约"
    Client-->>QMS: "解析后的数据或 ApiError"
    QMS-->>MQ: "成功返回"
    MQ->>WBP: "onSuccess 回调"
    WBP->>WBP: "刷新 events、event、audit 查询键"
    WBP-->>User: "新的状态与列表可见"
```

**图示来源**

- [TransitionPanel.tsx:20-35](file://apps/web/src/features/events/TransitionPanel.tsx#L20-L35)
- [WorkbenchPage.tsx:70-90](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L70-L90)
- [qmsData.ts:218-236](file://apps/web/src/shared/api/qmsData.ts#L218-L236)
- [client.ts:40-83](file://apps/web/src/shared/api/client.ts#L40-L83)

## 关键组件分析

### 状态与关闭判定工具

状态词表集中在 `status.ts`，包含 AI 草稿、受理、围堵、调查、CAPA、有效性评审、关闭与取消等完整状态枚举。对外只暴露状态数组和 `statusLabel` 函数，所有状态展示都经过 i18n 翻译。

`closure.ts` 提供关闭阻断项翻译。它把服务端的阻断码转换为可读文案；当存在 detail 时合并为带明细的可读消息；未知编码保留原始码而非留白。测试覆盖了中英文切换、空 detail、已知码以及新码回退策略。

```mermaid
classDiagram
    class QualityEvent {
        +string id
        +string bizCode
        +string title
        +Severity severity
        +EventStatus status
        +number version
        +Citation[] citations
        +SourceReference[] sourceRefs
        +ClosureAssessment closure
    }

    class ClosureBlocker {
        +string code
        +string detail
    }

    class TransitionPanelProps {
        +EventStatus currentStatus
        +Function onTransition
    }

    class TransitionInput {
        +EventStatus toState
        +string reason
    }

    class ClosureAssessment {
        +boolean isClear
        +ClosureBlocker[] blockers
    }

    QualityEvent "1" o-- "many" Citation : "包含"
    QualityEvent "1" o-- "many" SourceReference : "来源引用"
    QualityEvent "1" o-- "1" ClosureAssessment : "关闭评估"
    ClosureAssessment "1" o-- "many" ClosureBlocker : "阻断项"
    TransitionPanelProps --> TransitionInput : "上抛"
    QualityEvent --> EventStatus : "使用"
```

**图示来源**

- [EventWorkbench.tsx:1-102](file://apps/web/src/features/events/EventWorkbench.tsx#L1-L102)
- [TransitionPanel.tsx:1-65](file://apps/web/src/features/events/TransitionPanel.tsx#L1-L65)
- [status.ts:1-17](file://apps/web/src/features/events/status.ts#L1-L17)
- [closure.ts:1-11](file://apps/web/src/features/events/closure.ts#L1-L11)
- [types.ts:1-100](file://apps/web/src/shared/types.ts#L1-L100)

**章节来源**

- [status.ts:1-17](file://apps/web/src/features/events/status.ts#L1-L17)
- [closure.ts:1-11](file://apps/web/src/features/events/closure.ts#L1-L11)
- [closure.test.ts:1-44](file://apps/web/src/features/events/closure.test.ts#L1-L44)
- [types.ts:1-120](file://apps/web/src/shared/types.ts#L1-L120)

### HTTP 与错误处理管线

`client.ts` 提供了统一的 `ApiClient`：

- 从 `getToken()` 注入 Bearer token。
- 可选写入幂等键、`If-Match` 与 `Content-Type`。
- 对非成功响应做错误体结构化解析，抛出 `ApiError`。
- 对成功响应强制要求 Zod schema，否则直接报错。
- 错误响应无法解析时生成 `INVALID_ERROR_ENVELOPE`，保证上层至少能拿到请求标识。

`qmsData.ts` 的 `transitionEvent` 把前端输入的 `toState` 与 `reason` 映射为后端请求体，附加幂等键与 `dry_run: false`，并使用 `revisionResponseWireSchema` 做响应校验。这是过渡动作实际落库前的最后防线。

`signEvent` 有一个特殊语义：当签署含义为 `CLOSE` 时，额外附带 `to_state = 'CLOSED'`，然后调用 `esign` 接口。这一点对于“评审 → 关闭”流程很重要，因为前端并不直接调用关闭状态接口。

**章节来源**

- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)
- [qmsData.ts:204-236](file://apps/web/src/shared/api/qmsData.ts#L204-L236)
- [data.ts:40-73](file://apps/web/src/shared/api/data.ts#L40-L73)

### 路由与页面绑定

`navigation.ts` 定义了导航项，其中 `nav.quality` 下的第一条就是 `/events`，指向“事件”。

`App.tsx` 中的 `<Routes>` 同时把根路径 `/` 和 `/events` 都渲染成同一个 `WorkbenchPage`。因此这两个路由在前端行为上等价：都会拉取事件列表，进入左侧列表与工作台的布局。

需要澄清一点：当前前端没有读取 `location.search` 中的 `?type=` 或 `?status=` 来改变列表视图。列表查询键是固定的 `['events']`，事件列表请求也是固定的 `/api/v1/events?limit=100`。若未来要按类型、状态或分页控制视图，应由 `WorkbenchPage` 扩展查询键与查询函数，而不是只改 URL。

**章节来源**

- [navigation.ts:13-21](file://apps/web/src/shared/navigation.ts#L13-L21)
- [App.tsx:228-240](file://apps/web/src/App.tsx#L228-L240)

## 依赖关系分析

```mermaid
graph LR
    Navigation["navigation.ts"] --> AppShell["ApplicationShell"]
    AppShell --> WorkbenchPage["WorkbenchPage.tsx"]
    WorkbenchPage --> EventWorkbench["EventWorkbench.tsx"]
    WorkbenchPage --> TransitionPanel["TransitionPanel.tsx"]
    TransitionPanel --> Status["status.ts"]
    WorkbenchPage --> DataApi["qmsData.ts"]
    DataApi --> ApiClient["client.ts"]
    DataApi --> DataTypes["data.ts"]
    DataApi --> Types["types.ts"]
    AppShell --> Session["SessionProvider"]
    Session --> LoginForm["LoginForm"]
```

**图示来源**

- [navigation.ts:1-55](file://apps/web/src/shared/navigation.ts#L1-L55)
- [App.tsx:1-120](file://apps/web/src/App.tsx#L1-L120)
- [WorkbenchPage.tsx:1-30](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L1-L30)
- [qmsData.ts:1-40](file://apps/web/src/shared/api/qmsData.ts#L1-L40)
- [client.ts:40-83](file://apps/web/src/shared/api/client.ts#L40-L83)

组件耦合关系可以总结为：

| 组件 | 向上依赖 | 向下依赖 |
|---|---|---|
| `TransitionPanel` | React 表单状态、i18n | `status.ts` 的状态词表和标签 |
| `EventWorkbench` | i18n、`status.ts` | 外部传入的 `onSave` |
| `WorkbenchPage` | react-query、事件相关子组件 | `QmsDataApi` |
| `QmsDataApi` | `ApiClient`、wire schema | HTTP 协议与后端路径 |
| `ApiClient` | zod、`types.ts` 中的 `ApiErrorBody` | Web Fetch |

**章节来源**

- [WorkbenchPage.tsx:1-182](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L1-L182)
- [qmsData.ts:140-502](file://apps/web/src/shared/api/qmsData.ts#L140-L502)

## 性能与刷新机制

当前实现的主要性能特征如下：

1. **一次性列表拉取**：事件列表通过 `listEvents` 请求固定上限，当前限制为 100 条，并在前端直接映射为 `QualityEvent[]`。
2. **查询缓存**：`['events']` 是唯一的全局事件列表键，详情使用 `['event', activeId]` 等复合键。
3. **主动失效刷新**：修订、签署、过渡和围堵成功后，显式使相关查询失效，从而触发下次访问自动重新拉取。
4. **重试关闭**：应用级 `QueryClient` 默认禁用查询与变更重试，降低重复风暴，便于手动失效驱动刷新。
5. **租户隔离**：当前前端没有根据角色动态添加租户查询参数；租户与服务范围隔离应理解为由服务端基于认证会话、委托与对象范围控制，而列表请求本身不带租户查询字符串。

如果未来要引入服务端分页，建议把 `listEvents` 改为支持页码与大小参数的工厂方法；如果引入客户端筛选，必须把筛选条件加入 react-query 键，避免共享缓存污染。

**章节来源**

- [qmsData.ts:155-172](file://apps/web/src/shared/api/qmsData.ts#L155-L172)
- [WorkbenchPage.tsx:20-90](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L20-L90)
- [App.tsx:57-70](file://apps/web/src/App.tsx#L57-L70)

## 典型用户操作路径

以下路径以端到端方式描述当前前端实现的数据流，不包含任何尚未在代码中出现的 URL 搜索参数逻辑。

### 登录 → 智能工作台 → 打开事件 → 评审 → 关闭

```mermaid
flowchart TD
    Login["登录表单"] --> Session["恢复或建立会话"]
    Session --> Home["渲染 ApplicationShell"]
    Home --> Menu["点击导航中的 事件"]
    Menu --> EventsRoute["路由匹配 WorkbenchPage"]
    EventsRoute --> ListQuery["useQuery 拉取 ['events']"]
    ListQuery --> DetailQuery["useQuery 拉取所选事件详情"]
    DetailQuery --> Panel["渲染 EventWorkbench"]
    Panel --> Review["填写描述并提交变更"]
    Review --> ReviseMutation["PATCH 修订事件"]
    ReviseMutation --> RefreshList["失效 events 与 event 缓存"]
    RefreshList --> Transition["使用 TransitionPanel 发起过渡"]
    Transition --> TransitionMutation["POST 过渡接口"]
    TransitionMutation --> Audit["加载审计轨迹"]
    Audit --> Close["评审或关闭流程"]
```

**图示来源**

- [App.tsx:90-130](file://apps/web/src/App.tsx#L90-L130)
- [App.tsx:228-240](file://apps/web/src/App.tsx#L228-L240)
- [WorkbenchPage.tsx:20-120](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L20-L120)
- [EventWorkbench.tsx:28-56](file://apps/web/src/features/events/EventWorkbench.tsx#L28-L56)
- [TransitionPanel.tsx:18-35](file://apps/web/src/features/events/TransitionPanel.tsx#L18-L35)
- [qmsData.ts:204-236](file://apps/web/src/shared/api/qmsData.ts#L204-L236)

#### 各阶段行为说明

| 阶段 | 前端动作 | 关键调用或状态变化 |
|---|---|---|
| 登录 | `LoginForm` 提交凭证 | 会话恢复失败时显示错误信息 |
| 工作台 | 打开 `/events` | 触发 `listEvents` 与首个事件详情查询 |
| 打开事件 | 点击左侧列表条目 | 计算 `activeId` 并更新详情、围堵与审计查询 |
| 评审 | `EventWorkbench` 提交描述与变更原因 | `reviseEvent`，携带版本号与 `If-Match` |
| 过渡 | `TransitionPanel` 提交目标状态与原因 | `transitionEvent`，携带 `dry_run: false` |
| 关闭 | 签署接口收到 `CLOSE` 时会附加目标关闭状态 | `signEvent` 调用 `esign`，再由服务端推进关闭 |
| 刷新 | mutation `onSuccess` | 刷新 `events`、`event`、`audit` 等查询 |

#### e2e 场景佐证

端到端测试演示了 Agent 起草、人工在界面上受理草稿、升级严重度、委托授予与撤销，以及审计链路可见性。这说明：

- 过渡界面确实被验收用例直接操作。
- 状态从草稿进入后续评审分支后，仍可继续通过修订、过渡、审计链路推进。
- 服务端拒绝、授权撤销等信息会通过 HTTP 状态与错误码回到前端。

**章节来源**

- [act-as-delegation.spec.ts:1-146](file://apps/web/e2e/act-as-delegation.spec.ts#L1-L146)
- [WorkbenchPage.tsx:60-140](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L60-L140)

## 常见问题排查

### 问题一：过渡按钮存在，但列表没有刷新

**可能原因**

1. 过渡请求返回了 HTTP 非成功状态，`onSuccess` 未被调用，因此 `invalidateQueries` 也不会执行。
2. 服务端返回了有效 HTTP 状态，但响应体不符合 `revisionResponseWireSchema`，统一客户端直接抛错。
3. 前端使用了共享的 `['events']` 缓存，但某次 mutation 未刷新该键。

**排查步骤**

1. 打开浏览器开发者工具的 Network，确认 POST 的请求路径是 `/api/v1/events/{eventId}/transition`。
2. 检查请求头是否携带 Authorization 令牌、幂等键和 JSON body。
3. 查看响应状态与响应体是否包含 `code`、`message` 与 `request_id`。
4. 若响应非成功且无法解析错误体，客户端会抛出包含 `INVALID_ERROR_ENVELOPE` 的错误。
5. 确认 `WorkbenchPage.transitionMutation` 的 `onSuccess` 已覆盖 `events`、`event` 与 `audit` 查询键。

**修复要点**

- 不能只刷新详情页；必须同时刷新 `['events']`，否则左侧列表不会变化。
- 后端错误体结构应与 `ApiErrorBody` 一致，或前端需在 `qmsData.ts` 中调整 schema。
- 若将来新增列表查询键，也要在同一 `onSuccess` 中失效。

**章节来源**

- [qmsData.ts:218-236](file://apps/web/src/shared/api/qmsData.ts#L218-L236)
- [client.ts:40-83](file://apps/web/src/shared/api/client.ts#L40-L83)
- [WorkbenchPage.tsx:70-90](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L70-L90)

### 问题二：过渡按钮灰色或不可点击

需要区分两种情况：

1. **页面元素始终不可见或不可交互**：`TransitionPanel` 渲染的是一个普通 `<button type="button">`，其可见性与可用性取决于 React 渲染树是否正确包含该组件。如果 `WorkbenchPage` 没有渲染 `TransitionPanel`，就不会有入口。
2. **提交被拦截**：组件内部只有在原因是空字符串或纯空白时才阻止提交。若原因栏为空，错误提示会显示，按钮本身仍可能被点击，但不会触发 `onTransition`。

此外，如果用户在没有任何有效目标状态下提交，初始选择也可能是一个非预期回退值。虽然这不会阻止提交，却可能造成状态切换不符合预期。

**排查步骤**

1. 检查页面 DOM 是否存在 `transition-panel` 区域和提交按钮。
2. 检查下拉框中的目标选项是否因当前状态被过滤为单一值。
3. 在控制台观察 `handleSubmit` 是否因 `error` 提前返回。
4. 确认父级 `onTransition` 未被改写为同步抛错或静默忽略返回值。

**章节来源**

- [TransitionPanel.tsx:18-65](file://apps/web/src/features/events/TransitionPanel.tsx#L18-L65)
- [status.ts:1-17](file://apps/web/src/features/events/status.ts#L1-L17)
- [WorkbenchPage.tsx:130-150](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L130-L150)

### 问题三：租户数据错位

当前前端的事件列表请求是 `/api/v1/events?limit=100`，没有客户端租户筛选参数。因此“租户数据错位”通常不是前端列表过滤逻辑造成的，而更可能来自：

1. 认证会话对应的账号、租户或服务范围不正确。
2. Agent 凭据被用在非预期的租户上下文中。
3. 服务端 RLS 或对象作用域过滤没有按照期望隔离数据。
4. 多个 tab 或并发页面复用了同一个全局 `events` 查询缓存。
5. 某个 mutation 刷新了错误的对象查询键。

**排查步骤**

1. 打开 Network 面板，核对每个请求携带的 Authorization 令牌是否与预期租户对应。
2. 检查是否有跨会话复用 `QueryClient` 的场景。应用目前在每个 `App` 实例中创建独立 query client，但若外部注入共享实例，缓存可能被误共享。
3. 比较服务端事件列表返回的对象标识、创建者、来源系统与租户上下文，确认错位发生在网络响应到达前端之前还是之后。
4. 如果怀疑缓存污染，暂时清空浏览器查询缓存并刷新页面，再对比前后两次列表。
5. 若同一事件在其他租户中出现，应先核查服务端的 `object_id` 过滤、来源系统隔离与认证中间件，而非仅在 `WorkbenchPage` 中添加客户端过滤。

**章节来源**

- [qmsData.ts:155-172](file://apps/web/src/shared/api/qmsData.ts#L155-L172)
- [WorkbenchPage.tsx:20-40](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L20-L40)
- [App.tsx:57-70](file://apps/web/src/App.tsx#L57-L70)

### 问题四：URL 参数如 `?type=&status=` 没有影响列表

这是正确现象，而非 Bug。当前前端：

- 没有解析 `location.search` 或 `location.hash`。
- 使用固定查询键 `['events']`。
- 直接拼接固定地址 `/api/v1/events?limit=100`。

若要支持这些参数，需要先在路由或查询钩子中读取 URL 参数，然后把它们编入 react-query 键和 `listEvents` 的查询字符串；同时要谨慎处理空串、多值和缓存隔离。

**章节来源**

- [App.tsx:228-240](file://apps/web/src/App.tsx#L228-L240)
- [qmsData.ts:155-165](file://apps/web/src/shared/api/qmsData.ts#L155-L165)

## 结论

`TransitionPanel` 是一个轻量、高内聚的状态过渡输入控件：它不负责网络、不负责刷新，只负责把“目标状态 + 流转原因”组合成一个清晰的表单体验，并由外层 `WorkbenchPage` 承担数据刷新。

`EventWorkbench` 专注于单个事件的事实描述、来源引用、引证与变更记录，把状态流转、审计、围堵和关闭逻辑继续交由 `WorkbenchPage` 和工作台外部协调。

真正决定前端刷新效果的是 `WorkbenchPage` 中的 mutation 与 `QueryClient.invalidateQueries`。`qmsData.ts` 中的 `transitionEvent` 与 `signEvent` 承担了前端输入到服务端请求体的最后转换，`client.ts` 则统一处理令牌、幂等、错误信封和 Zod 契约校验。

对于未来的增强，建议明确区分“服务端支持的列表筛选与分页”和“前端展示筛选”，并把搜索结果纳入 react-query 键与路由参数。当前仓库未实现 `?type=`、`?status=` 及 `from-source` 查询参数，因此不应把这些 URL 写法当成既有行为。