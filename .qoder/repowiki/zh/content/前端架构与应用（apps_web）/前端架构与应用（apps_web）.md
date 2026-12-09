# 前端架构与应用（apps/web）

<cite>
**本文引用的文件**   
- [App.tsx](file://apps/web/src/App.tsx)
- [main.tsx](file://apps/web/src/main.tsx)
- [session.tsx](file://apps/web/src/shared/auth/session.tsx)
- [navigation.ts](file://apps/web/src/shared/navigation.ts)
- [i18n.ts](file://apps/web/src/shared/i18n.ts)
- [client.ts](file://apps/web/src/shared/api/client.ts)
- [qms.ts](file://apps/web/src/shared/api/qms.ts)
- [data.ts](file://apps/web/src/shared/api/data.ts)
- [qmsData.ts](file://apps/web/src/shared/api/qmsData.ts)
- [objects.ts](file://apps/web/src/shared/api/objects.ts)
- [schemas.ts](file://apps/web/src/shared/api/schemas.ts)
- [wire.ts](file://apps/web/src/shared/api/wire.ts)
- [WorkbenchPage.tsx](file://apps/web/src/features/workbench/WorkbenchPage.tsx)
- [LoginForm.tsx](file://apps/web/src/features/auth/LoginForm.tsx)
- [ErrorBoundary.tsx](file://apps/web/src/shared/components/ErrorBoundary.tsx)
- [styles.css](file://apps/web/src/styles.css)
- [vite.config.ts](file://apps/web/vite.config.ts)
- [tsconfig.json](file://apps/web/tsconfig.json)
- [package.json](file://apps/web/package.json)
- [setup.ts](file://apps/web/src/shared/test/setup.ts)
- [playwright.config.ts](file://apps/web/playwright.config.ts)
- [i18n.test.ts](file://apps/web/src/shared/i18n.test.ts)
- [App.test.tsx](file://apps/web/src/App.test.tsx)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [体系结构总览](#体系结构总览)
5. [组件与模块详解](#组件与模块详解)
6. [依赖关系分析](#依赖关系分析)
7. [性能考虑](#性能考虑)
8. [故障排查](#故障排查)
9. [结论](#结论)

## 简介

`apps/web` 是基于 React、TypeScript、Vite 和 TanStack Query 的质量管理系统前端。它负责用户登录、工作台事件处理、纠正预防措施、产品召回、对象记录查看、审计链验证、自动在线确认、同步源状态及外部消息投递等业务流程，同时提供中英文界面、可访问性支持、端到端测试以及严格的 API 数据契约校验。

项目的职责边界可以概括为：

| 层次 | 主要职责 | 关键位置 |
|---|---|---|
| 应用壳层 | 挂载全局上下文、错误边界、路由与环境初始化 | [App.tsx](file://apps/web/src/App.tsx)、[main.tsx](file://apps/web/src/main.tsx) |
| 会话与权限 | 保存凭证、恢复登录态、提供当前操作主体信息 | [session.tsx](file://apps/web/src/shared/auth/session.tsx) |
| 导航 | 用数据结构声明菜单分组、路径与图标 | [navigation.ts](file://apps/web/src/shared/navigation.ts) |
| 国际化 | 合并语言包、日期数字格式化、API 错误翻译 | [i18n.ts](file://apps/web/src/shared/i18n.ts) |
| API 客户端 | HTTP 封装、请求头、错误信封、Zod 响应校验 | [client.ts](file://apps/web/src/shared/api/client.ts) |
| API 领域层 | 认证域、业务数据域、对象域的分层接口 | [qms.ts](file://apps/web/src/shared/api/qms.ts)、[qmsData.ts](file://apps/web/src/shared/api/qmsData.ts)、[objects.ts](file://apps/web/src/shared/api/objects.ts) |
| 领域模式 | Zod wire schema、类型推断、领域数据映射 | [wire.ts](file://apps/web/src/shared/api/wire.ts)、[data.ts](file://apps/web/src/shared/api/data.ts) |
| 功能特性 | 按业务主题组织 React 页面与面板 | [features/**](file://apps/web/src/features) |
| 构建与测试 | Vite、Vitest jsdom、Playwright、严格 TypeScript | [vite.config.ts](file://apps/web/vite.config.ts)、[tsconfig.json](file://apps/web/tsconfig.json)、[playwright.config.ts](file://apps/web/playwright.config.ts) |

## 项目结构

`apps/web` 采用入口、共享库、业务特性与配置四层组织方式。

```mermaid
graph TB
    Main["main.tsx<br/>创建根节点与 API 客户端"] --> App["App.tsx<br/>错误边界、查询客户端、会话、路由"]
    App --> Session["SessionProvider<br/>凭证与登录主体"]
    App --> Router["HashRouter<br/>URL 与工作表分支"]
    App --> Shell["ApplicationShell<br/>侧边栏、多语言、标题、退出"]
    Router --> Workbench["workbench 工作区"]
    Router --> Objects["objects 对象清单"]
    Router --> Recall["recalls 召回"]
    Router --> Audit["system/audit 审计"]
    Router --> Validation["system/validation Auto-OQ"]
    Router --> Sync["system/sync 数据源新鲜度"]
    Router --> Outbox["system/outbox 外发队列"]
    Workbench --> ApiLayer["qmsDataApi 调用"]
    Objects --> ObjectLayer["objectsApi 调用"]
    Audit --> QmsLayer["qmsApi 调用"]
    ApiLayer --> Client["ApiClient<br/>zod 响应校验"]
    ObjectLayer --> Client
    QmsLayer --> Client
    Client --> Backend["后端 /api/v1/*"]
```

该图展示实际文件之间的调用关系：入口负责解析环境变量并构造三种 API；应用壳负责组合状态、语言和路由；导航数据决定业务页面分组。

**图表来源**
- [main.tsx:1-30](file://apps/web/src/main.tsx#L1-L30)
- [App.tsx:1-90](file://apps/web/src/App.tsx#L1-L90)
- [navigation.ts:1-55](file://apps/web/src/shared/navigation.ts#L1-L55)
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)

**本节来源**
- [main.tsx:1-30](file://apps/web/src/main.tsx#L1-L30)
- [App.tsx:1-130](file://apps/web/src/App.tsx#L1-L130)
- [navigation.ts:1-55](file://apps/web/src/shared/navigation.ts#L1-L55)

## 核心组件

### 应用入口与全局状态

`main.tsx` 是整个应用的初始化起点。它在 React 严格模式下创建 DOM 根节点，构造 `fetch` 代理客户端，并把三种能力注入应用：

- `createApiClient`：从环境变量读取后端地址，并以存储键读取令牌。
- `createQmsApi`：暴露认证域能力。
- `createQmsDataApi`：暴露质量事件、CAPA、召回、审计和外发队列等数据能力。
- `createObjectsApi`：暴露对象工作流与变更记录能力。

如果页面缺少 `#root`，会直接抛出错误，避免渲染出无意义的空页面。

`App` 组件承担三项核心全局职责：

1. **错误边界**：用 `ErrorBoundary` 包裹整个树，使子组件崩溃不影响整个应用。
2. **查询缓存**：通过 `QueryClient` 关闭默认重试、窗口焦点重新查询和 Mutation 重试，让异常由业务界面统一提示，而不是被静默重试污染。
3. **会话包装**：`SessionProvider` 在 `QueryClientProvider` 内提供当前认证主体、登录与登出方法。
4. **语言初始化**：应用启动时从存储读取上一次选择，并将页面 `<html>` 的 `lang` 与文档标题设置为当前语言。

```mermaid
flowchart TD
    Entry["main.tsx<br/>获取 #root 根节点"] --> CreateClient["构造 fetch 客户端<br/>baseUrl 与 getToken"]
    CreateClient --> Inject["将 QmsApi、QmsDataApi、ObjectsApi 注入 App"]
    Inject --> RootRender["StrictMode 中渲染 App"]
    RootRender --> ErrorBoundary["ErrorBoundary 保护整棵树"]
    ErrorBoundary --> QueryClient["QueryClient<br/>禁用默认重试"]
    QueryClient --> Session["SessionProvider<br/>恢复或设置会话"]
    Session --> Router["HashRouter<br/>未登录走登录页<br/>已登录走 ApplicationShell"]
```

**图表来源**
- [main.tsx:1-30](file://apps/web/src/main.tsx#L1-L30)
- [App.tsx:60-115](file://apps/web/src/App.tsx#L60-L115)

`SessionProvider` 是一个上下文提供者。初始状态下，若存储中没有令牌则标记为匿名；若有令牌，则进入恢复状态并调用 `/api/v1/auth/me` 取得当前用户。网络失败时会清理本地令牌并回到匿名状态。

登录成功后，令牌写入 `sessionStorage`。退出时同时清空令牌、主体、查询缓存，并回到匿名视图。这种“凭据只放在存储，主体放进 React 上下文”的设计，让表单组件、查询 Hook、导航组件都可以安全消费当前身份。

**本节来源**
- [main.tsx:1-30](file://apps/web/src/main.tsx#L1-L30)
- [App.tsx:60-130](file://apps/web/src/App.tsx#L60-L130)
- [session.tsx:1-98](file://apps/web/src/shared/auth/session.tsx#L1-L98)

### 路由与导航

路由采用 `react-router-dom` 的 `HashRouter`。业务菜单并非散落在组件中，而是集中在 `[navigation.ts](file://apps/web/src/shared/navigation.ts)` 中作为纯数据。这带来两个好处：

- 新增菜单只需修改一个数组，而不必改动外壳逻辑。
- 语言测试可直接遍历 `navigation`，保证每个导航项在两种语言中都存在对应文案。

导航数组包含以下分组：

| 分组 | 用途 | 典型路径 |
|---|---|---|
| 工作台 | 质量事件列表与详情 | `/` |
| 质量 | 事件、隔离措施、问题解决 | `/events`、`/objects/ContainmentAction`、`/objects/ProblemSolving` |
| 文档 | 受控文件、培训记录、变更控制 | `/objects/ControlledDocument`、`/objects/TrainingRecord`、`/objects/ChangeControl` |
| 保障 | 审计案例、风险条目、检验规范 | `/objects/AuditCase`、`/objects/RiskItem`、`/objects/InspectionSpec` |
| 供应 | 合规方、产品参考、批次谱系 | `/objects/ComplianceParty`、`/objects/ProductReference`、`/objects/LotGenealogy` |
| 系统 | 证据快照、审计、Auto-OQ、同步、外发队列 | `/system/audit`、`/system/validation`、`/system/sync`、`/system/outbox` |

`objectTypes` 常量定义了所有对象型资源的合法名称，用于判断 URL 中的对象名是否属于已知类型。未知路径会使用 “app.notFound” 翻译键显示占位标题。

应用外壳根据当前路径查找所属导航分组，从而计算面包屑或标题。折叠菜单时，会在侧边栏链接聚焦后计算浮动提示框位置，并使用键盘的 `Escape` 键隐藏提示。

**本节来源**
- [navigation.ts:1-55](file://apps/web/src/shared/navigation.ts#L1-L55)
- [App.tsx:130-200](file://apps/web/src/App.tsx#L130-L200)

### 国际化

国际化基于 `i18next` 与 `react-i18next`。资源按文件拆分后再合并：

- `coreMessages`：应用基础文案。
- `eventsMessages`：质量事件相关文案。
- `operationsMessages`：操作流程相关文案。
- `objectsMessages`：对象模型与字段文案。

合并策略是深拷贝后的浅合并，因此同名键会被覆盖，但业务模块应使用不同前缀避免冲突。配置中将语言回退设置为简体中文，仅加载当前语言，并禁用 i18next 自带的键值分隔符，改用完整键字符串。

提供的工具函数包括：

- `formatDateTime`：根据当前语言格式化日期，格式中包含短时分秒与时区，空值为 `—`。
- `formatNumber`：按当前区域设置格式化数字，最多保留六位小数。
- `translateError`：把 `Error` 或 `ApiError` 转换为可读文本。

`translateError` 的错误优先顺序如下：

1. 如果错误携带 `code`，尝试从 `errors.{code}` 取文案；找不到时返回错误原始消息，并追加错误码。
2. 如果是网络相关的 `TypeError`，返回通用网络错误。
3. 如果错误消息本身是有效的语言键，直接使用该文案。
4. 否则返回默认后备键。

单元测试确保中文与英文语言包的键集合一致、插值变量一致，且导航与对象类型的翻译键全部存在。

**本节来源**
- [i18n.ts:1-59](file://apps/web/src/shared/i18n.ts#L1-L59)
- [i18n.test.ts:1-47](file://apps/web/src/shared/i18n.test.ts#L1-L47)

### API 客户端封装

API 层分为四层：通用客户端、认证 API、业务数据 API、对象 API，以及两组 Zod 模式。

```mermaid
classDiagram
    class ApiClient {
        +request(path, options) Promise
    }

    class QmsApi {
        +login(credentials) LoginResponse
        +me() Actor
    }

    class QmsDataApi {
        +listEvents() QualityEvent[]
        +getEvent(id) QualityEvent
        +reviseEvent(input) void
        +signEvent(input) void
        +transitionEvent(input) void
        +createCapa(input) Capa
        +createRecall(input) RecallCase
        +listOutboxMessages() OutboxMessage[]
        +listSourceFreshness() SourceFreshness[]
    }

    class ObjectsApi {
        +listContracts() ObjectContractSummary[]
        +listRecords(objectType) ObjectRecord[]
        +getRecord(objectType, id) ObjectRecord
        +createRecord(input) ObjectRecord
        +reviseRecord(input) ObjectRecord
        +transitionRecord(input) ObjectRecord
        +esignRecord(input) ObjectRecord
    }

    ApiClient <.. QmsApi : "由 createQmsApi 创建"
    ApiClient <.. QmsDataApi : "由 createQmsDataApi 创建"
    ApiClient <.. ObjectsApi : "由 createObjectsApi 创建"
```

**图表来源**
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)
- [qms.ts:1-31](file://apps/web/src/shared/api/qms.ts#L1-L31)
- [data.ts:1-73](file://apps/web/src/shared/api/data.ts#L1-L73)
- [qmsData.ts:1-502](file://apps/web/src/shared/api/qmsData.ts#L1-L502)
- [objects.ts:1-247](file://apps/web/src/shared/api/objects.ts#L1-L247)

#### client.ts：HTTP 与契约校验基座

`createApiClient` 负责：

- 构造 `Authorization: Bearer`、幂等键、If-Match 条件版本号、`Content-Type` 与可选 AbortSignal。
- 捕获非成功 HTTP 状态，并解析后端错误信封。如果后端返回的 JSON 不是预期格式，会用 `INVALID_ERROR_ENVELOPE` 编码与 `x-request-id` 兜底。
- 对成功响应执行 `schema.safeParse`。没有提供 schema 的请求会抛错，这是“契约必须显式声明”的设计约束。
- 校验失败不会直接透传原始 JSON，而是以 `errors.contract` 错误键进入翻译流程。

**本节来源**
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)

#### qms.ts：认证域 API

`QmsApi` 定义登录与当前主体两个方法。`createQmsApi` 使用 `/api/v1/auth/login` 与 `/api/v1/auth/me`，其中 `me` 返回 `body.actor`，供会话恢复直接使用。

**本节来源**
- [qms.ts:1-31](file://apps/web/src/shared/api/qms.ts#L1-L31)
- [schemas.ts:1-24](file://apps/web/src/shared/api/schemas.ts#L1-L24)

#### data.ts：业务数据类型合约

`data.ts` 不发起网络请求，只定义领域输入输出类型。它集中了工作区、隔离措施、CAPA、召回、外发队列与审计等相关业务对象，例如：

- `ReviseEventInput`：修订质量事件描述与变更原因。
- `SignEventInput`：签名所需的事件 ID 和签名参数。
- `TransitionEventInput`：状态迁移目标状态与理由。
- `ReplayOutboxInput`：重放外发队列消息的理由。

类型合约使得上层组件与下层 API 实现之间不需要共享具体 URL 或 wire 字段名。

**本节来源**
- [data.ts:1-73](file://apps/web/src/shared/api/data.ts#L1-L73)

#### qmsData.ts：业务数据 API

`createQmsDataApi` 是工作量最大的实现层。它承担三类任务：

1. 调用 `ApiClient.request` 获取 wire 数据。
2. 调用 wire schema 进行运行时校验。
3. 把 snake_case 的 wire 对象映射为驼峰的领域对象。

它还做了若干容错映射，例如：

- `optionalString`：空字符串返回 `null`，避免 UI 出现空白占位文本。
- CAPA、召回、事件、隔离措施、外发队列消息都各自有独立映射函数。
- 创建与修订请求会生成随机幂等键，防止重复提交。
- 修订请求附带 `If-Match` 条件版本，配合后端做乐观并发保护。

**本节来源**
- [qmsData.ts:1-502](file://apps/web/src/shared/api/qmsData.ts#L1-L502)

#### objects.ts：对象域 API

对象 API 管理对象的元数据契约、对象记录、版本与电子签名。其特点包括：

- `ObjectContractSummary` 描述对象类型的状态机、来源系统、可执行动作和必填字段。
- `ObjectRecord` 聚合 `payload`、`linkedRefs`、`revisions` 和 `signatures`。
- `mapRecord` 把 wire 层的下划线字段转换为驼峰命名。
- 列出记录时使用 `limit=200`，创建、修订、迁移、签名分别对应不同 URL。
- 创建时向 payload 附加 `dry_run: false`，便于后端先进行预检与转换。

**本节来源**
- [objects.ts:1-247](file://apps/web/src/shared/api/objects.ts#L1-L247)

#### schemas.ts 与 wire.ts：校验契约分工

`schemas.ts` 定义的是**领域级类型**，例如 `Actor`、`LoginResponse`，它们通常直接面向业务代码。

`wire.ts` 定义的是**传输级 Zod schema**，例如事件列表、隔离措施、审计链、Auto-OQ 报告、CAPA、召回、外发队列、来源责任等。wire schema 更贴近后端 JSON 的实际形状，因此大量使用 `looseObject`，允许额外字段存在。

两层分开后，业务组件只消费驼峰领域的 TypeScript 类型，而字段命名细节被锁定在 `qmsData.ts` 与 `objects.ts` 的映射函数中。

**本节来源**
- [schemas.ts:1-24](file://apps/web/src/shared/api/schemas.ts#L1-L24)
- [wire.ts:1-303](file://apps/web/src/shared/api/wire.ts#L1-L303)

### 组件架构约定

`features/**` 按业务主题分组，每个目录通常包含：

- 一个页面或主区块组件。
- 一个或多个业务面板。
- 可选的类型、闭包逻辑或测试文件。
- 文件名后缀 `.test.tsx` 对应组件用例。

现有示例如下：

| 目录 | 职责 |
|---|---|
| `auth` | 邮箱密码登录及前置校验 |
| `workbench` | 质量事件列表、详情、状态迁移与审计追踪 |
| `audit` | 审计链验证结果展示 |
| `autooq` | 自动在线确认报告展示 |
| `capa` | CAPA 计划与有效性评价 |
| `containment` | 隔离措施列表与新建表单 |
| `events` | 事件工作台、证据引用、电子签名、状态迁移 |
| `objects` | 对象清单与记录 |
| `outbox` | 外部消息队列列表 |
| `recalls` | 召回计划与数量核对 |
| `sync` | 数据源新鲜度 |

`shared/**` 提供框架与横切能力：

| 目录 | 职责 |
|---|---|
| `api` | HTTP 客户端、认证、数据、对象 API、Zod schema |
| `auth` | 会话 Context 与令牌存储键 |
| `components` | 错误边界与共享表格行等元素 |
| `lib` | 通用库工具 |
| `locales` | 分模块语言资源 |
| `test` | Vitest jsdom 环境准备 |

`WorkbenchPage` 演示了典型的 React 组件职责划分：它只负责事件选择、查询与突变组合、错误文案显示、以及调用共享 API。具体交互由各子面板组件承担。

`LoginForm` 展示了前端校验约定：使用 zod 验证邮箱和密码长度，把错误信息直接当作语言键处理，并通过 `aria-invalid` 与 `role="alert"` 支持辅助技术。

```mermaid
sequenceDiagram
    participant User as "用户"
    participant Form as "LoginForm"
    participant App as "AppGate"
    participant Session as "SessionProvider"
    participant Api as "QmsApi.login"
    participant Storage as "sessionStorage"

    User->>Form: "输入邮箱与密码并提交"
    Form->>Form: "zod 校验登录表单"
    Form->>App: "调用 onSubmit"
    App->>Session: "login(credentials)"
    Session->>Api: "/api/v1/auth/login"
    Api-->>Session: "{ token, actor }"
    Session->>Storage: "保存 qms.session.token"
    Session-->>App: "更新上下文状态"
    App-->>User: "渲染工作台"
```

**图表来源**
- [LoginForm.tsx:1-66](file://apps/web/src/features/auth/LoginForm.tsx#L1-L66)
- [session.tsx:1-98](file://apps/web/src/shared/auth/session.tsx#L1-L98)
- [qms.ts:1-31](file://apps/web/src/shared/api/qms.ts#L1-L31)

**本节来源**
- [WorkbenchPage.tsx:1-182](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L1-L182)
- [LoginForm.tsx:1-66](file://apps/web/src/features/auth/LoginForm.tsx#L1-L66)

### 样式与错误边界

全局样式位于 `styles.css`。它以 CSS 自定义属性为中心，定义了浅色主题下的墨水色、纸面、信号色、风险色、警告色和字体栈。布局方面：

- `workbench` 作为全屏画布。
- `workbench-header` 使用 flex 排列菜单按钮、品牌、语言切换器、当前主体、退出按钮。
- `application-layout` 配合动态计算的 `--header-height`，让侧边栏能随头部高度变化调整滚动行为。
- `login-shell` 将登录卡片限制宽度并在垂直方向居中。
- `skip-link`、`menu-toggle`、`menu-toggle`、`skip-link`、`actor-type` 等类为可访问性与视觉层次服务。

`ErrorBoundary` 在应用最外层提供单点错误恢复。即使某个工作表或面板崩溃，其他导航仍可继续使用，登录页和错误提示信息也能继续渲染。

**本节来源**
- [styles.css:1-200](file://apps/web/src/styles.css#L1-L200)
- [App.tsx:60-130](file://apps/web/src/App.tsx#L60-L130)

## 体系结构总览

下面这个架构图展示从浏览器到后端的完整调用链条。

```mermaid
graph TB
    Browser["浏览器"] --> Main["main.tsx"]
    Main --> App["App.tsx"]
    App --> Session["SessionProvider"]
    App --> Query["QueryClientProvider"]
    App --> Router["HashRouter"]
    Router --> Workbench["features/workbench/WorkbenchPage"]
    Router --> Features["其他 features 页面"]
    Workbench --> DataApi["shared/api/qmsData.ts"]
    Features --> ObjectApi["shared/api/objects.ts"]
    Session --> QmsApi["shared/api/qms.ts"]
    QmsApi --> Client["shared/api/client.ts"]
    DataApi --> Client
    ObjectApi --> Client
    Client --> Z["Zod wire schema"]
    Client --> API["后端 /api/v1/*"]
```

**图表来源**
- [main.tsx:1-30](file://apps/web/src/main.tsx#L1-L30)
- [App.tsx:1-130](file://apps/web/src/App.tsx#L1-L130)
- [qms.ts:1-31](file://apps/web/src/shared/api/qms.ts#L1-L31)
- [qmsData.ts:1-200](file://apps/web/src/shared/api/qmsData.ts#L1-L200)
- [objects.ts:1-247](file://apps/web/src/shared/api/objects.ts#L1-L247)
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)

## 组件与模块详解

### 入口与状态组合

应用启动时的组合顺序非常重要：

1. `StrictMode` 检测潜在问题。
2. 创建根容器并强制存在。
3. 构造带有 baseUrl 与 token 读取函数的 `ApiClient`。
4. 实例化三个业务 API。
5. `ErrorBoundary` 包裹整棵组件树。
6. `QueryClientProvider` 提供查询与突变缓存。
7. `SessionProvider` 在查询客户端内部恢复登录态。
8. `HashRouter` 包裹 `AppGate` 和业务菜单。

这种顺序保证了：

- 组件在获取到查询客户端之前不会误读 undefined。
- 会话恢复期间可以正常渲染加载中提示。
- 注销时可以一次性清空所有查询缓存。

**本节来源**
- [main.tsx:1-30](file://apps/web/src/main.tsx#L1-L30)
- [App.tsx:60-130](file://apps/web/src/App.tsx#L60-L130)
- [session.tsx:1-98](file://apps/web/src/shared/auth/session.tsx#L1-L98)

### 工作区与查询协作

工作区使用多个 query key 管理状态，包括 `events`、`event`、`containment`、`audit`。每次写操作成功后，都会使相关查询失效，从而触发下次 `useQuery` 重新拉取。

这种设计把“刷新数据”的职责交给 React Query，而不是手动调用回调。它也有一个代价：当列表数据很大时，应根据实际后端分页能力进一步减少重复拉取。

```mermaid
sequenceDiagram
    participant Panel as "业务面板"
    participant Mut as "useMutation"
    participant DataApi as "QmsDataApi"
    participant Client as "ApiClient"
    participant Schema as "Zod wire schema"
    participant QueryCache as "React Query 缓存"

    Panel->>Mut: "提交修订、签名或状态迁移"
    Mut->>DataApi: "传入领域输入"
    DataApi->>Client: "request 带 schema"
    Client->>Schema: "safeParse wire 数据"
    Schema-->>Client: "领域对象"
    Client-->>DataApi: "驼峰对象"
    DataApi-->>Mut: "void 或领域结果"
    Mut->>QueryCache: "invalidate 相关 queryKey"
    QueryCache-->>Panel: "重新触发 useQuery"
```

**图表来源**
- [WorkbenchPage.tsx:1-182](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L1-L182)
- [qmsData.ts:1-200](file://apps/web/src/shared/api/qmsData.ts#L1-L200)
- [client.ts:40-83](file://apps/web/src/shared/api/client.ts#L40-L83)

**本节来源**
- [WorkbenchPage.tsx:1-182](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L1-L182)

### API 请求与校验流程图

```mermaid
flowchart TD
    Start(["发起 API 请求"]) --> Headers["添加 Authorization、Idempotency-Key、If-Match"]
    Headers --> Send["执行 fetch"]
    Send --> ResponseOk{"HTTP 是否正常"}
    ResponseOk -->|否| ParseError["解析错误信封"]
    ParseError --> UnknownError{"是否符合错误 schema"}
    UnknownError -->|否| FallbackError["抛出 INVALID_ERROR_ENVELOPE"]
    UnknownError -->|是| ApiError["抛出 ApiError"]
    ResponseOk -->|是| HasSchema{"是否提供 Zod schema"}
    HasSchema -->|否| MissingSchemaError["抛出契约缺失错误"]
    HasSchema -->|是| Validate["safeParse wire 数据"]
    Validate --> Valid{"校验通过"}
    Valid -->|否| ContractError["返回 errors.contract"]
    Valid -->|是| ReturnDomain["返回驼峰领域对象"]
    FallbackError --> End(["结束"])
    ApiError --> End
    MissingSchemaError --> End
    ContractError --> End
    ReturnDomain --> End
```

**图表来源**
- [client.ts:40-83](file://apps/web/src/shared/api/client.ts#L40-L83)

**本节来源**
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)

## 依赖关系分析

应用对外部依赖主要有六类：UI 运行期、状态缓存、路由、国际化、表单与验证、测试与构建。

```mermaid
graph LR
    React["react 与 react-dom"] --> App["应用与组件"]
    Router["react-router-dom"] --> App
    Query["@tanstack/react-query"] --> Workbench
    Form["react-hook-form"] --> FeatureForms
    I18n["i18next 与 react-i18next"] --> App
    Zod["zod"] --> Client
    Zod --><docs>
# 前端架构与应用（apps/web）

<cite>
**本文引用的文件**
- [main.tsx](file://apps/web/src/main.tsx)
- [App.tsx](file://apps/web/src/App.tsx)
- [App.test.tsx](file://apps/web/src/App.test.tsx)
- [session.tsx](file://apps/web/src/shared/auth/session.tsx)
- [navigation.ts](file://apps/web/src/shared/navigation.ts)
- [i18n.ts](file://apps/web/src/shared/i18n.ts)
- [i18n.test.ts](file://apps/web/src/shared/i18n.test.ts)
- [client.ts](file://apps/web/src/shared/api/client.ts)
- [data.ts](file://apps/web/src/shared/api/data.ts)
- [qmsData.ts](file://apps/web/src/shared/api/qmsData.ts)
- [qms.ts](file://apps/web/src/shared/api/qms.ts)
- [schemas.ts](file://apps/web/src/shared/api/schemas.ts)
- [wire.ts](file://apps/web/src/shared/api/wire.ts)
- [objects.ts](file://apps/web/src/shared/api/objects.ts)
- [LoginForm.tsx](file://apps/web/src/features/auth/LoginForm.tsx)
- [WorkbenchPage.tsx](file://apps/web/src/features/workbench/WorkbenchPage.tsx)
- [ErrorBoundary.tsx](file://apps/web/src/shared/components/ErrorBoundary.tsx)
- [setup.ts](file://apps/web/src/shared/test/setup.ts)
- [styles.css](file://apps/web/src/styles.css)
- [vite.config.ts](file://apps/web/vite.config.ts)
- [tsconfig.json](file://apps/web/tsconfig.json)
- [package.json](file://apps/web/package.json)
- [playwright.config.ts](file://apps/web/playwright.config.ts)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [应用入口与全局状态](#应用入口与全局状态)
4. [路由与导航](#路由与导航)
5. [国际化实现](#国际化实现)
6. [API 客户端封装](#api-客户端封装)
7. [组件架构约定](#组件架构约定)
8. [样式与错误边界](#样式与错误边界)
9. [构建、测试与端到端配置](#构建测试与端到端配置)
10. [依赖关系分析](#依赖关系分析)
11. [性能优化与可访问性](#性能优化与可访问性)
12. [故障排查](#故障排查)
13. [结论](#结论)

## 简介

`apps/web` 是 OMNI-QMS 的前端应用，使用 React、TypeScript、Vite、TanStack Query、React Router、i18next 和 Zod。它负责质量事件工作区、CAPA、召回、审计核查、对象生命周期、同步源新鲜度以及消息出站队列等业务能力，并与后端 QMS API 通过带 Zod 契约的 HTTP 客户端交互。

该文档从应用入口、全局状态、路由导航、国际化、API 客户端封装、组件组织、样式与错误边界、构建与测试配置入手，说明各层职责，并给出可视化模型。非面向具体代码实现细节，而是帮助理解整体运行方式。

```mermaid
graph TB
  Main["启动器 main.tsx"]
  App["应用外壳 App.tsx"]
  QueryClient["查询缓存 QueryClient"]
  Session["会话 SessionProvider"]
  Router["HashRouter"]
  Gate["认证门控 AppGate"]
  Shell["业务外壳 ApplicationShell"]
  Feature["功能面板 features/**"]
  Shared["共享能力 shared/**"]
  Api["HTTP 请求 client.ts"]
  Wire["网络数据 wire.ts"]
  Schema["业务校验 schemas.ts"]
  DataApi["领域适配器 data.ts 与 qmsData.ts"]
  ObjectsApi["对象适配器 objects.ts"]

  Main --> App
  App --> QueryClient
  App --> Session
  App --> Router
  Router --> Gate
  Gate --> Shell
  Shell --> Feature
  Feature --> Shared
  Feature --> DataApi
  Feature --> ObjectsApi
  DataApi --> Api
  ObjectsApi --> Api
  Api --> Wire
  Api --> Schema
```

[该图用于表达模块间概念关系，未直接映射到单一源码结构，因此不附带图表来源]

## 项目结构

应用根入口位于 `src/main.tsx`，它创建底层 HTTP 客户端、构造三个 API 适配器实例，并将它们作为 props 传入 `App`。应用自身在 `src/App.tsx` 中组合状态、语言、路由和业务外壳；业务页面按 `src/features` 目录分组；通用能力放在 `src/shared`。

| 目录 | 主要职责 |
|---|---|
| `src/main.tsx` | 创建 Vite 环境中的根组件、注入 API 与存储，挂载 DOM 根节点。 |
| `src/App.tsx` | 组装 QueryClient、SessionProvider、HashRouter、认证门控、语言切换与业务导航。 |
| `src/features/*` | 按质量业务分组的表单、面板与页面。 |
| `src/shared/api/*` | HTTP 传输层、类型定义、Schema 与业务接口适配器。 |
| `src/shared/auth/*` | 本地会话恢复、登录、登出与主题身份上下文。 |
| `src/shared/locales/*` | 中文与英文文案资源。 |
| `src/shared/components/*` | 错误边界等跨功能共享组件。 |
| `e2e/*` | Playwright 端到端用例。 |
| `vite.config.ts` | React 插件、别名、开发代理与 Vitest 配置。 |
| `tsconfig.json` | TypeScript 编译目标、严格模式与路径别名。 |
| `playwright.config.ts` | E2E 浏览器、截图、视频与工作进程。 |

```mermaid
graph LR
  Entry["main.tsx"]
  AppConfig["App.tsx"]
  Features["features 功能模块"]
  Shared["shared 共享能力"]
  TestSpec["tests 与 e2e"]

  Entry --> AppConfig
  AppConfig --> Features
  AppConfig --> Shared
  Features --> Shared
  TestSpec --> AppConfig
  TestSpec --> Shared
```

**章节来源**
- [main.tsx:1-30](file://apps/web/src/main.tsx#L1-L30)
- [package.json:1-38](file://apps/web/package.json#L1-L38)

## 应用入口与全局状态

### 运行时初始化

`main.tsx` 从 Vite 环境变量读取后端基础地址，使用 `window.sessionStorage` 保存登录令牌，再依次构建：

1. 一个通用 `ApiClient`。
2. `createQmsApi`。
3. `createQmsDataApi`。
4. `createObjectsApi`。

这些对象以 props 形式注入 `App`，随后由 React 19 根渲染器在 `<StrictMode>` 中挂载。当 DOM 根元素缺失时，启动过程会抛出明确错误。

**章节来源**
- [main.tsx:1-30](file://apps/web/src/main.tsx#L1-L30)

### 查询客户端策略

`App` 在首次渲染时通过懒初始化函数创建 `QueryClient`，其默认选项将查询与变异的自动重试都设为关闭，并且不在窗口焦点变化时重新抓取。这样可以让应用显式控制失效与刷新，避免登录后或用户切回时产生不必要的重复请求。

**章节来源**
- [App.tsx:60-80](file://apps/web/src/App.tsx#L60-L80)

### 会话上下文

`SessionProvider` 提供以下语义：

| 状态 | 含义 |
|---|---|
| `anonymous` | 没有可用令牌或令牌已失效。 |
| `restoring` | 尝试根据本地令牌恢复当前主体。 |
| `authenticated` | 调用 `/api/v1/auth/me` 成功。 |

恢复阶段会设置防释放标记，只有在组件仍活跃时才更新状态。如果恢复失败，会清除令牌并把主体恢复到匿名态。登录时将响应令牌写入 `qms.session.token`；登出时清空令牌、主体、缓存状态并返回匿名界面。

```mermaid
stateDiagram-v2
  [*] --> anonymous : "无本地令牌"
  [*] --> restoring : "存在本地令牌"
  anonymous --> authenticated : "登录成功"
  anonymous --> restoring : "刷新 token"
  restoring --> authenticated : "me 成功"
  restoring --> anonymous : "me 失败或令牌无效"
  authenticated --> anonymous : "注销或 me 再次失败"
```

**图表来源**
- [session.tsx:1-98](file://apps/web/src/shared/auth/session.tsx#L1-L98)

**章节来源**
- [session.tsx:1-98](file://apps/web/src/shared/auth/session.tsx#L1-L98)

### 应用门控

`AppGate` 依据 `status` 选择不同界面：

- 处于恢复期时显示可读的加载中状态。
- 匿名用户进入登录页。
- 已认证用户进入业务外壳。

登录失败时不会退出应用，而是在本地保留错误信息供 UI 展示。

**章节来源**
- [App.tsx:82-125](file://apps/web/src/App.tsx#L82-L125)

### 语言初始化与文档元信息

应用首次加载时：

1. 读取 `qms.locale`。
2. 仅在值为 `zh-CN` 或 `en` 时切换 i18n。
3. 把 HTML 根元素的 `lang` 设为解析后的语言。
4. 把页面标题设为当前语言的翻译键。

这样可以保证搜索引擎、屏幕阅读器和系统文本处理都能获得正确的语言提示。

**章节来源**
- [App.tsx:60-95](file://apps/web/src/App.tsx#L60-L95)

## 路由与导航

应用使用 `react-router-dom` 的 `HashRouter`。这适合将前端嵌入已有框架或缺少服务器重写能力的部署环境，也方便 Playwright 直接使用绝对 URL 访问。

业务菜单并非写在组件内部，而是集中声明于 `navigation.ts`。导航对象由“分组 → 子项”构成，每一项包含路径、文案键、可选图标和显示标签。`ApplicationShell` 根据当前路径计算：

- 当前分组。
- 当前活动项。
- 对象类型名称。
- 是否属于已知对象类型。
- 页面标题。

同时，侧边栏支持收起与悬浮标签提示，并在收起状态下利用 `ResizeObserver` 动态计算顶部高度变量，让导航文字完整显示。

```mermaid
flowchart TD
  Location["当前 Hash 路径"] --> FindGroup["查找所属导航分组"]
  FindGroup --> FindItem["查找活动链接项"]
  FindItem --> IsObject{"路径以 /objects/ 开头？"}
  IsObject -->|是| ExtractName["提取对象类型名"]
  IsObject -->|否| UseActiveLabel["使用活动项标题"]
  ExtractName --> KnownCheck{"是否在 objectTypes 中？"}
  KnownCheck -->|是| ObjectKey["翻译为 objectTypes.名称"]
  KnownCheck -->|否| NotFound["app.notFound"]
  ObjectKey --> Title["生成页面标题"]
  UseActiveLabel --> Title
```

**图表来源**
- [navigation.ts:1-55](file://apps/web/src/shared/navigation.ts#L1-L55)
- [App.tsx:127-190](file://apps/web/src/App.tsx#L127-L190)

**章节来源**
- [navigation.ts:1-55](file://apps/web/src/shared/navigation.ts#L1-L55)
- [App.tsx:127-190](file://apps/web/src/App.tsx#L127-L190)

## 国际化实现

i18n 基于 `i18next` 与 `react-i18next`。核心资源来自四个文案模块：

- `coreMessages`
- `eventsMessages`
- `operationsMessages`
- `objectsMessages`

两种语言的资源在运行时合并为一个扁平对象，分别注册到 `zh-CN` 和 `en` 命名空间。所有键都以 `translation` 子命名空间暴露，便于 `t()` 直接使用点分键。

`translateError` 支持多种输入：

| 输入特征 | 行为 |
|---|---|
| `ApiError` 且带有字符串 `code` | 优先使用 `errors.{code}`，否则返回原始消息并附加错误码。 |
| 网络类 `TypeError` | 使用通用网络错误文案。 |
| 消息本身是可解析键 | 直接翻译该键。 |
| 普通 `Error` | 退回原始消息。 |
| 其他值 | 使用传入的后备文案键。 |

此外，`formatDateTime` 使用 `Intl.DateTimeFormat`，英文环境使用 `en-US` 区域，其余情况使用 `zh-CN`；空白时间返回短横线。`formatNumber` 最多保留六位小数，并按当前语言做数字分组。

测试保证中英文键完全一致，每个导航项、对象类型均有对应文案，且插值变量在两种语言中保持形状相同。

```mermaid
sequenceDiagram
  participant User as "用户"
  participant UI as "UI 组件"
  participant I18n as "i18n.ts"
  participant Locales as "locales 资源"

  User->>UI: 触发界面动作
  UI->>I18n: t("nav.events")
  I18n->>Locales: 查找当前语言键
  Locales-->>I18n: 返回格式化文本
  I18n-->>UI: 本地化结果
  UI->>User: 渲染新文本
```

**图表来源**
- [i18n.ts:1-59](file://apps/web/src/shared/i18n.ts#L1-L59)

**章节来源**
- [i18n.ts:1-59](file://apps/web/src/shared/i18n.ts#L1-L59)
- [i18n.test.ts:1-47](file://apps/web/src/shared/i18n.test.ts#L1-L47)

## API 客户端封装

API 层采用“传输 → Schema → 领域适配器”的分层设计。

| 模块 | 职责 |
|---|---|
| `client.ts` | 发送 HTTP 请求、组装鉴权头、幂等键与 If-Match、解析错误体、抛出结构化 `ApiError`，并对成功响应执行 Zod 校验。 |
| `schemas.ts` | 定义鉴权相关 Schema，包括 Actor、登录响应与 me 响应。 |
| `wire.ts` | 定义与服务端原始字段一致的 JSON Schema，如事件、审计、容错措施、召回、出站消息等。 |
| `data.ts` | 描述 `QmsDataApi` 业务接口类型，例如列出事件、修订事件、签署、状态转移、CAPA、召回数量、出站队列与源新鲜度。 |
| `qmsData.ts` | 使用 `wire.ts` 校验后端数据后映射为 `data.ts` 中的干净领域类型，并填充业务表单所需的辅助字段。 |
| `qms.ts` | 实现登录与当前主体查询。 |
| `objects.ts` | 实现对象清单、记录清单、记录详情、创建、修订、状态转移与电子签名的对象专用接口。 |

### 请求协议与错误处理

`createApiClient.request` 的行为如下：

```mermaid
flowchart TD
  Start(["进入 request"]) --> Headers["组装 Authorization、Idempotency-Key、If-Match、Content-Type"]
  Headers --> Fetch["发起 fetch"]
  Fetch --> Ok{"HTTP 是否成功？"}
  Ok -->|否| ParseError["解析 errorSchema"]
  ParseError --> ErrorOk{"是否合法错误体？"}
  ErrorOk -->|否| InvalidEnvelope["抛出不合法的 INVALID_ERROR_ENVELOPE 请求错误"]
  ErrorOk -->|是| ApiError["抛出带 code、status、request_id 的 ApiError"]
  Ok -->|是| HasSchema{"是否携带 zod schema？"}
  HasSchema -->|否| MissingSchema["抛出缺少响应契约的错误"]
  HasSchema -->|是| Validate["safeParse 响应数据"]
  Validate --> Valid{"校验是否通过？"}
  Valid -->|否| ContractError["抛出 errors.contract"]
  Valid -->|是| Return["返回已验证的业务数据"]
```

**图表来源**
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)

### 数据流向

```mermaid
sequenceDiagram
  participant Panel as "功能面板"
  participant Adapter as "QmsDataApi"
  participant Client as "ApiClient.request"
  participant Backend as "QMS 后端"

  Panel->>Adapter: listEvents()
  Adapter->>Client: GET /api/v1/events?limit=100
  Client->>Backend: Bearer Token + application/json
  Backend-->>Client: wire 格式响应
  Client->>Client: eventListWireSchema.safeParse
  Client-->>Adapter: 已校验的 wire 数据
  Adapter->>Adapter: mapEvent 转换为 QualityEvent
  Adapter-->>Panel: 干净业务对象数组
```

**图表来源**
- [qmsData.ts:1-120](file://apps/web/src/shared/api/qmsData.ts#L1-L120)
- [client.ts:40-83](file://apps/web/src/shared/api/client.ts#L40-L83)

### 领域适配器的职责分工

`data.ts` 只声明抽象业务方法，不涉及网络协议细节；`qmsData.ts` 则完成字段重命名、空值规范化、枚举映射、证据拼接、版本 ETag 与幂等键等具体逻辑。`qms.ts` 仅负责认证；`objects.ts` 维护对象类型的记录、契约、签名和状态迁移，并使用统一的 `mapRecord` 将 wire 结构转为对象记录。

`data.ts` 暴露的接口类别包括：

| 接口类别 | 典型用途 |
|---|---|
| 事件管理 | 列表、详情、修订、签署、状态转移。 |
| 容错措施 | 查看与创建隔离、暂停、拦截等措施。 |
| CAPA | 创建纠正预防措施计划、提交有效性评估。 |
| 召回 | 创建召回、列出召回、提交数量平衡结果。 |
| 出站队列 | 列出、重放投递。 |
| 同步 | 查询源数据新鲜度。 |
| 审计 | 列出审计条目、验证审计链完整性。 |

**章节来源**
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)
- [data.ts:1-73](file://apps/web/src/shared/api/data.ts#L1-L73)
- [qmsData.ts:1-200](file://apps/web/src/shared/api/qmsData.ts#L1-L200)
- [qms.ts:1-31](file://apps/web/src/shared/api/qms.ts#L1-L31)
- [schemas.ts:1-24](file://apps/web/src/shared/api/schemas.ts#L1-L24)
- [wire.ts:1-303](file://apps/web/src/shared/api/wire.ts#L1-L303)
- [objects.ts:1-247](file://apps/web/src/shared/api/objects.ts#L1-L247)

## 组件架构约定

### 功能模块

`features/**` 下的组件按业务主题组织：

| 模块 | 职责 |
|---|---|
| `auth` | 邮箱密码登录、本地表单校验与错误展示。 |
| `workbench` | 质量事件主工作台，组合列表、详情、容错措施、签名、状态转移和审计流水。 |
| `events` | 事件工作区、证据引用行、签名面板、状态转移面板与关闭门限逻辑。 |
| `capa` | CAPA 计划、分区与表单。 |
| `containment` | 容错措施表单与面板。 |
| `recalls` | 召回创建、详情与清单。 |
| `audit` | 审计核验结果展示。 |
| `autooq` | 自动 OQ 报告。 |
| `objects` | 对象记录视图。 |
| `outbox` | 出站消息队列。 |
| `sync` | 同步源新鲜度。 |

### 共享能力

`shared/**` 提供被多个功能复用的能力：

- `api/*`：HTTP 传输与类型适配。
- `auth/session.tsx`：登录会话上下文。
- `components/ErrorBoundary`：捕获组件树错误。
- `i18n.ts`：翻译、格式化与错误翻译。
- `locales/*`：多语言资源。
- `navigation.ts`：业务菜单声明。
- `test/setup.ts`：测试环境与 i18n 初始化。

### 查询与变异协作

`WorkbenchPage` 体现了一个典型模式：用 `useQuery` 获取事件列表、事件详情、容错措施与审计流水；用 `useMutation` 发起修订、签署、状态转移与容错措施创建；成功后通过 `queryClient.invalidateQueries` 主动使查询失效，再由 TanStack Query 重新拉取最新数据。

```mermaid
flowchart TD
  LoadList["获取事件列表"] --> Select["选择当前事件"]
  Select --> LoadDetail["加载事件详情"]
  Select --> LoadContainment["加载容错措施"]
  Select --> LoadAudit["加载审计流水"]
  MutateRevise["修订事件"] --> Invalidate["使列表、详情与审计失效"]
  MutateSign["签署事件"] --> Invalidate
  MutateTransition["状态转移"] --> Invalidate
  MutateContainment["创建容错措施"] --> Invalidate
  Invalidate --> Reload["自动重新查询"]
```

**图表来源**
- [WorkbenchPage.tsx:1-182](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L1-L182)

**章节来源**
- [WorkbenchPage.tsx:1-182](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L1-L182)
- [LoginForm.tsx:1-66](file://apps/web/src/features/auth/LoginForm.tsx#L1-L66)

## 样式与错误边界

`styles.css` 定义了 CSS 自定义属性，包括主色、中性色、信号色、通过色、阻止色和字体族。应用外壳、登录外壳、按钮、事件工作区、事件列表与警告提示都有明确的视觉层次。

可访问性方面，多处使用 `aria-*` 属性与语义元素：

| 特性 | 实现位置 |
|---|---|
| 跳过链接 | 应用外壳的“跳过”锚点聚焦主内容。 |
| 当前选中项 | 事件按钮的 `aria-current`。 |
| 展开收起 | 菜单与侧边栏的 `aria-expanded`。 |
| 禁用或忙碌按钮<docs>
# 前端架构与应用（apps/web）

<cite>
**本文档引用的文件**
- [main.tsx](file://apps/web/src/main.tsx)
- [App.tsx](file://apps/web/src/App.tsx)
- [session.tsx](file://apps/web/src/shared/auth/session.tsx)
- [navigation.ts](file://apps/web/src/shared/navigation.ts)
- [i18n.ts](file://apps/web/src/shared/i18n.ts)
- [client.ts](file://apps/web/src/shared/api/client.ts)
- [qms.ts](file://apps/web/src/shared/api/qms.ts)
- [data.ts](file://apps/web/src/shared/api/data.ts)
- [qmsData.ts](file://apps/web/src/shared/api/qmsData.ts)
- [objects.ts](file://apps/web/src/shared/api/objects.ts)
- [schemas.ts](file://apps/web/src/shared/api/schemas.ts)
- [wire.ts](file://apps/web/src/shared/api/wire.ts)
- [WorkbenchPage.tsx](file://apps/web/src/features/workbench/WorkbenchPage.tsx)
- [LoginForm.tsx](file://apps/web/src/features/auth/LoginForm.tsx)
- [package.json](file://apps/web/package.json)
- [vite.config.ts](file://apps/web/vite.config.ts)
- [tsconfig.json](file://apps/web/tsconfig.json)
- [playwright.config.ts](file://apps/web/playwright.config.ts)
- [styles.css](file://apps/web/src/styles.css)
- [setup.ts](file://apps/web/src/shared/test/setup.ts)
- [i18n.test.ts](file://apps/web/src/shared/i18n.test.ts)
- [App.test.tsx](file://apps/web/src/App.test.tsx)
</cite>

## 目录

1. [简介](#简介)
2. [项目结构](#项目结构)
3. [应用入口与全局状态](#应用入口与全局状态)
4. [路由与导航](#路由与导航)
5. [国际化](#国际化)
6. [API 客户端封装](#api-客户端封装)
7. [组件架构约定](#组件架构约定)
8. [样式与错误边界](#样式与错误边界)
9. [构建、测试与端到端配置](#构建测试与端到端配置)
10. [性能优化与可访问性](#性能优化与可访问性)
11. [故障排查](#故障排查)
12. [结论](#结论)

## 简介

`apps/web` 是基于 React 19、TypeScript、Vite、React Query、react-router-dom、i18next 和 Zod 构建的质量管理系统质量工作台前端。它的核心职责是把后端 API、对象模型、事件工作流、CAPA、召回、同步、出站消息等能力，包装为可被业务功能模块复用的 React 数据层。

整个应用采用三层组织方式：

| 层次 | 职责 | 代表位置 |
|---|---|---|
| 应用容器 | 装配查询客户端、会话、路由器与全局错误处理 | `src/App.tsx`、`src/main.tsx` |
| 业务功能 | 按质量域分组 | `src/features/**` |
| 共享能力 | HTTP 契约、类型映射、导航、国际化、测试工具 | `src/shared/**` |

该前端的 API 契约由 `shared/api` 下的四个子层共同描述：裸 `ApiClient`、领域型 API 接口、HTTP wire 层 Zod Schema，以及领域 DTO。这样可以避免在组件中直接拼接路径或依赖后端字段名。

## 项目结构

```mermaid
graph TB
    Main["应用启动<br/>src/main.tsx"] --> App["应用外壳<br/>src/App.tsx"]
    App --> Session["会话上下文<br/>src/shared/auth/session.tsx"]
    App --> Router["哈希路由<br/>src/App.tsx"]
    App --> I18n["国际化<br/>src/shared/i18n.ts"]
    App --> Shell["工作台外壳<br/>src/App.tsx"]

    Shell --> Nav["导航定义<br/>src/shared/navigation.ts"]
    Shell --> Workbench["事件工作台页面<br/>src/features/workbench/WorkbenchPage.tsx"]

    Client["HTTP 客户端<br/>src/shared/api/client.ts"] --> Qms["认证与会话 API<br/>src/shared/api/qms.ts"]
    Client --> Data["质量数据 API 接口<br/>src/shared/api/data.ts"]
    Client --> Objects["对象模型 API<br/>src/shared/api/objects.ts"]

    Data --> Wire["HTTP wire Schema<br/>src/shared/api/wire.ts"]
    Qms --> Schemas["Actor 与登录 Schema<br/>src/shared/api/schemas.ts"]
    Objects --> Wire

    Tests["单元测试与 E2E<br/>src/**/*.test.*、e2e/*"] --> Main
```

**图示来源**
- [main.tsx:1-30](file://apps/web/src/main.tsx#L1-L30)
- [App.tsx:1-120](file://apps/web/src/App.tsx#L1-L120)
- [session.tsx:1-98](file://apps/web/src/shared/auth/session.tsx#L1-L98)
- [navigation.ts:1-55](file://apps/web/src/shared/navigation.ts#L1-L55)
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)

项目的主要目录职责如下：

| 路径 | 职责 |
|---|---|
| `src/main.tsx` | 创建根节点、创建 HTTP 客户端、装配三个 API、挂载 `App` |
| `src/App.tsx` | 提供 `QueryClientProvider`、`SessionProvider`、`HashRouter`、登录与工作区外壳 |
| `src/features` | 按业务域组织的 React 组件和业务逻辑 |
| `src/shared/api` | HTTP 客户端、认证 API、数据 API 接口、对象 API、Wire Schema、领域 Schema |
| `src/shared/auth` | Token 与主体会话上下文 |
| `src/shared/components` | 错误边界、证据引用行等跨功能组件 |
| `src/shared/locales` | `zh-CN` 与 `en` 的 i18n 资源 |
| `src/shared/test` | Vitest 初始化与浏览器模拟 |
| `e2e` | Playwright 端到端测试 |

**本节来源**
- [main.tsx:1-30](file://apps/web/src/main.tsx#L1-L30)
- [vite.config.ts:1-20](file://apps/web/vite.config.ts#L1-L20)
- [package.json:1-38](file://apps/web/package.json#L1-L38)

## 应用入口与全局状态

### 应用装配

`main.tsx` 是真实运行时入口。它读取环境变量中的 API 基地址，以 `window.sessionStorage` 作为持久存储，然后调用 `createApiClient`、`createQmsApi`、`createQmsDataApi`、`createObjectsApi`，把三个 API 传入 `App`。

关键装配点：

| 概念 | 实现位置 |
|---|---|
| 基础网络请求 | `shared/api/client.ts` 的 `createApiClient` |
| 认证 API | `shared/api/qms.ts` 的 `createQmsApi` |
| 业务数据接口 | `shared/api/data.ts` 的 `QmsDataApi` |
| 实际数据实现 | `shared/api/qmsData.ts` 的 `createQmsDataApi` |
| 对象模型接口 | `shared/api/objects.ts` 的 `ObjectsApi` |
| 会话存储键 | `shared/auth/session.tsx` 的 `TOKEN_STORAGE_KEY` |
| 根组件 | `src/App.tsx` |

```mermaid
flowchart TD
    Start(["Node 启动 Vite / 生产构建"]) --> Mount["获取 #root 元素"]
    Mount --> HasRoot{"挂载节点是否存在？"}
    HasRoot -->|否| RootError["抛出缺少 root 挂载节点的错误"]
    HasRoot -->|是| CreateClient["创建带 token 回调的网络客户端"]
    CreateClient --> CreateApis["生成认证、数据、对象三个 API"]
    CreateApis --> Render["使用 React 19 createRoot 渲染 App"]
    Render --> Strict["StrictMode 包裹应用"]
```

**图示来源**
- [main.tsx:1-30](file://apps/web/src/main.tsx#L1-L30)

### 全局状态树

`App` 内部组合了四种影响全局状态的机制：

| 状态 | 提供者 | 作用域 |
|---|---|---|
| 查询缓存与变更触发 | `@tanstack/react-query` 的 `QueryClient` | 仅由 `QueryClientProvider` 向下传递 |
| 登录态、Token、主体信息 | `SessionProvider` | 所有需要身份信息的组件 |
| 当前语言 | i18next 实例 | 通过 `useTranslation` 读取 |
| React Router 路由 | `HashRouter` | 工作区外壳和页面 |

默认查询策略关闭自动重试，并把窗口聚焦时的重取、mutations 重试都设为关闭。这适合质量系统界面：用户期望明确提交而不是重复失败重试。

`SessionProvider` 暴露的状态包括：

| 成员 | 含义 |
|---|---|
| `status` | `anonymous`、`restoring`、`authenticated` |
| `token` | 可能为空的会话令牌 |
| `actor` | 已解析的主体，或 `null` |
| `login(credentials)` | 凭据登录并写入存储 |
| `logout()` | 清除存储、重置为匿名状态 |

恢复流程的核心判断是：没有 Token 时直接显示匿名态；有 Token 时先显示 `restoring`，再调用 `/api/v1/auth/me`。如果该请求失败，会删除 Token 并把会话退回到匿名态。

```mermaid
stateDiagram-v2
    [*] --> 匿名 : "无本地 Token"
    [*] --> 恢复中 : "存在本地 Token"
    恢复中 --> 已认证 : "me 调用成功"
    恢复中 --> 匿名 : "me 调用失败并清理 Token"
    已认证 --> 匿名 : "logout"
    匿名 --> 已认证 : "login 成功"
```

**图示来源**
- [session.tsx:1-98](file://apps/web/src/shared/auth/session.tsx#L1-L98)

### 应用守卫

`AppGate` 根据会话状态选择三种视图：

1. **恢复中**：显示加载占位文字。
2. **匿名或未解析主体**：显示品牌、副标题、登录表单和可选的登录错误。
3. **已认证**：进入 `ApplicationShell`，即完整工作台布局。

匿名分支中使用 `translateError` 把后端错误转换为用户可见文案。

**本节来源**
- [App.tsx:1-200](file://apps/web/src/App.tsx#L1-L200)
- [session.tsx:1-98](file://apps/web/src/shared/auth/session.tsx#L1-L98)
- [main.tsx:1-30](file://apps/web/src/main.tsx#L1-L30)

## 路由与导航

### HashRouter

应用使用 `HashRouter`，因此业务路由以 URL 哈希形式表达。典型路由包括：

| 路径 | 用途 | 来源 |
|---|---|---|
| `/` | 质量事件工作台 | `features/workbench/WorkbenchPage.tsx` |
| `/events` | 事件导航条目 | `shared/navigation.ts` |
| `/objects/{类型}` | 领域对象列表 | `shared/navigation.ts` |
| `/recalls` | 召回管理 | `features/recalls/RecallSection.tsx` |
| `/system/audit`、`/system/validation`、`/system/sync`、`/system/outbox` | 系统运维入口 | `shared/navigation.ts` |

### 业务菜单

导航定义集中在 `shared/navigation.ts`。它维护三部分信息：

- `objectTypes`：受支持的领域对象类型白名单。
- `NAVIGATION_COLLAPSED_KEY`：侧栏展开/收起的本地存储键。
- `navigation`：以“组 → 项”表示的业务菜单。

每个菜单项包含 `path`、国际化 `label` 和 SVG 路径图标。应用外壳使用 `navigation.find` 查找当前 URL 所属组，并用它计算页面标题。若 URL 匹配 `/objects/` 前缀，则以对象类型名称查询 `objectTypes`。

```mermaid
flowchart TD
    Current["当前页面路径"] --> Search["在 navigation 数组查找匹配项"]
    Search --> Found{"找到匹配项？"}
    Found -->|是| GroupLabel["使用组的 label"]
    Found -->|否| ObjectPrefix{"路径以 objects 开头？"}
    ObjectPrefix -->|是| ObjectType["使用 objectTypes 映射键"]
    ObjectPrefix -->|否| NotFound["使用未找到文本"]
    GroupLabel --> Title["渲染页面标题"]
    ObjectType --> Title
    NotFound --> Title
```

**图示来源**
- [App.tsx:100-200](file://apps/web/src/App.tsx#L100-L200)
- [navigation.ts:1-55](file://apps/web/src/shared/navigation.ts#L1-L55)

侧栏支持收缩模式。当侧栏收缩且鼠标停留在链接上时，会根据链接与标签的尺寸计算出浮标提示的垂直位置，使其尽量保持在可视区域内。同时保留 `aria-expanded`、`aria-controls` 和按钮焦点处理，使键盘操作仍可预期。

**本节来源**
- [App.tsx:1-200](file://apps/web/src/App.tsx#L1-L200)
- [navigation.ts:1-55](file://apps/web/src/shared/navigation.ts#L1-L55)

## 国际化

### i18n 初始化

`src/shared/i18n.ts` 基于 i18next 和 react-i18next，初始化以下关键选项：

| 设置 | 值或行为 |
|---|---|
| 默认语言 | `zh-CN` |
| 备用语言 | `zh-CN` |
| 支持语言 | `zh-CN`、`en` |
| 键分隔符 | `false` |
| 异步初始化 | `false` |
| HTML 转义 | 禁用 |
| 资源加载策略 | `currentOnly` |

中文和英文消息分别由 `coreMessages`、`eventsMessages`、`operationsMessages`、`objectsMessages` 四个模块合并而来，统一放在 `messages` 对象里。这样可以通过遍历两种语言的键集合做一致性测试。

### 运行时行为

- `LOCALE_STORAGE_KEY` 的值是 `qms.locale`。
- `App` 首次渲染时从存储恢复语言。
- 主题切换器会把新语言写入存储，并调用 `i18n.changeLanguage`。
- 每次解析语言变化时，更新文档语言属性与 `document.title`。
- `formatDateTime` 按当前语言使用 `Intl.DateTimeFormat` 格式化时间。
- `formatNumber` 使用 `Intl.NumberFormat` 输出数字。
- `translateError` 优先匹配已知错误码，其次尝试把原始错误消息当作 i18n 键，最后回退到备用键。

```mermaid
flowchart TD
    Source["错误对象"] --> IsApi{"是否 ApiError？"}
    IsApi -->|是| CodeCheck{"是否存在 code？"}
    CodeCheck -->|是| KeyExists{"errors.code 是否存在？"}
    KeyExists -->|是| UseCode["翻译 errors.code"]
    KeyExists -->|否| UseRaw["原始消息追加 (code)"]
    CodeCheck -->|否| FetchCheck{"消息是否像网络错误？"}
    FetchCheck -->|是| NetworkKey["使用 errors.network"]
    FetchCheck -->|否| MessageAsKey{"原始消息是有效键？"}
    MessageAsKey -->|是| UseMessage["使用消息作为翻译键"]
    MessageAsKey -->|否| ReturnMessage["返回原始消息"]
    IsApi -->|否| Fallback["返回备用翻译键"]
```

**图示来源**
- [i18n.ts:1-59](file://apps/web/src/shared/i18n.ts#L1-L59)

单元测试验证了多项重要约束：中英文键集合必须一致；各导航项、对象类型都有对应翻译；两种语言插值变量保持一致；时间格式随语言变化；未知 API 错误保留诊断信息。

**本节来源**
- [i18n.ts:1-59](file://apps/web/src/shared/i18n.ts#L1-L59)
- [i18n.test.ts:1-47](file://apps/web/src/shared/i18n.test.ts#L1-L47)

## API 客户端封装

### 四层职责

| 文件 | 职责 | 主要导出 |
|---|---|---|
| `shared/api/client.ts` | 基础 HTTP 客户端、错误体解析、Zod 校验入口 | `createApiClient`、`ApiClient`、`ApiError` |
| `shared/api/schemas.ts` | 认证与 Actor 相关 Zod Schema | `actorSchema`、`loginResponseSchema`、`meResponseSchema` |
| `shared/api/wire.ts` | 后端 wire 格式 Zod Schema | `eventWireSchema`、`objectRecordWireSchema` 等 |
| `shared/api/qms.ts` | 认证 API 接口和实现 | `QmsApi`、`createQmsApi` |
| `shared/api/data.ts` | 质量数据抽象接口 | `QmsDataApi` |
| `shared/api/qmsData.ts` | 质量数据 API 的实际实现 | `createQmsDataApi` |
| `shared/api/objects.ts` | 对象模型接口与 wire 映射 | `ObjectsApi`、`createObjectsApi` |

### 网络客户端

`ApiClient.request` 承担四件事：

1. 根据 `getToken` 注入 `Authorization` 头。
2. 可选注入幂等键和 `If-Match` 头。
3. 解析非成功响应；如果响应体不符合 `INVALID_ERROR_ENVELOPE` 结构，会生成规范化错误。
4. 对成功响应执行 Zod 校验，找不到 schema 或校验失败都会抛出错误。

这种设计强制任何调用都必须声明成功体的契约，避免未经校验的数据流向组件。

### 认证 API

`QmsApi` 只提供两个方法：

| 方法 | 路径 | 成功体 |
|---|---|---|
| `login` | `/api/v1/auth/login` | `loginResponseSchema` |
| `me` | `/api/v1/auth/me` | `meResponseSchema.actor` |

`createQmsApi` 对 `me` 做了额外包装：它只向上传递 `actor`，而把整体验证后的响应交给 `SessionProvider` 之外的上层负责状态迁移。

### 质量数据 API

`QmsDataApi` 定义了事件、审核、CAPA、召回、出站消息和源数据新鲜度相关操作的抽象。它本身不包含 fetch 调用，具体实现位于 `createQmsDataApi`。

实现层负责：

| 职责 | 示例 |
|---|---|
| 调用 wire Schema | 如 `eventWireSchema` |
| 字段重命名 | `object_type` → `objectType` |
| 空字符串归一化 | `optionalString` 帮助函数 |
| 版本字段兼容 | `z.union([string, number])` |
| 命令载荷抽取 | 从 `cloudevent.data` 取出目标系统字段 |
| 版本冲突控制 | `ifMatch` |
| 幂等写入 | `Idempotency-Key` |

```mermaid
sequenceDiagram
    participant Component as "WorkbenchPage"
    participant DataApi as "QmsDataApi"
    participant Client as "ApiClient"
    participant Backend as "后端 API"

    Component->>DataApi: listEvents()
    DataApi->>Client: request 事件列表路径
    Client->>Backend: GET /api/v1/events?limit=100
    Backend-->>Client: 返回 wire 数据
    Client->>Client: eventListWireSchema 校验
    Client-->>DataApi: 已校验 body
    DataApi->>DataApi: mapEvent 转换为领域字段
    DataApi-->>Component: QualityEvent[]

    Component->>DataApi: reviseEvent(input)
    DataApi->>Client: PATCH 事件路径 + ifMatch + 幂等键
    Client->>Backend: PATCH /api/v1/events/{id}
    Backend-->>Client: 返回 revisionResponseWireSchema
    Client-->>DataApi: 已校验修订结果
    DataApi-->>Component: Promise<void>
```

**图示来源**
- [qmsData.ts:1-200](file://apps/web/src/shared/api/qmsData.ts#L1-L200)
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)
- [workbench/WorkbenchPage.tsx:1-182](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L1-L182)

### 对象模型 API

`ObjectsApi` 面向对象的契约、记录、流转和电子签名。其显著特点是大量进行 wire 到领域对象的映射：

| 映射方向 | 目的 |
|---|---|
| wire → wire | Zod 校验网络字节语义 |
| wire → `ObjectRecord` | 把 `object_type` 改为 `objectType`，扁平化 `linkedRefs` 和 `revisions` |
| API 输入 → wire | 补全 `dry_run`、`payload_patch`、`linked_refs` 等字段 |

`createObjectsApi` 中几乎所有写操作都会生成随机 `crypto.randomUUID()` 作为幂等键，从而防止重复点击导致的二次记录。

```mermaid
classDiagram
    class ApiClient {
        +request(path, options) Promise
    }

    class QmsApi {
        +login(credentials) Promise~LoginResponse~
        +me() Promise~Actor~
    }

    class QmsDataApi {
        +listEvents() Promise~QualityEvent[]~
        +getEvent(id) Promise~QualityEvent~
        +reviseEvent(input) Promise~void~
        +signEvent(input) Promise~void~
        +transitionEvent(input) Promise~void~
        +listContainmentActions(eventId) Promise
        +createContainmentAction(input) Promise
        +listAuditEntries(objectId) Promise
        +verifyAuditChain() Promise
        +runAutoOq() Promise
        +createCapa(input) Promise
        +submitCapaEffectiveness(input) Promise
        +createRecall(input) Promise
        +listRecalls() Promise
        +submitRecallQuantities(input) Promise
        +listOutboxMessages() Promise
        +replayOutboxMessage(input) Promise
        +listSourceFreshness() Promise
    }

    class ObjectsApi {
        +listContracts() Promise~ObjectContractSummary[]~
        +listRecords(objectType) Promise~ObjectRecord[]~
        +getRecord(objectType, recordId) Promise~ObjectRecord~
        +createRecord(input) Promise~ObjectRecord~
        +reviseRecord(input) Promise~ObjectRecord~
        +transitionRecord(input) Promise~ObjectRecord~
        +esignRecord(input) Promise~ObjectRecord~
    }

    class WireSchema {
        +eventWireSchema
        +objectRecordWireSchema
        +objectContractListWireSchema
    }

    class DomainSchema {
        +actorSchema
        +loginResponseSchema
        +meResponseSchema
    }

    ApiClient --> QmsApi : "提供 request"
    ApiClient --> ObjectsApi : "提供 request"
    QmsDataApi --> WireSchema : "导入 wire 校验"
    QmsApi --> DomainSchema : "导入 domain 校验"
    ObjectsApi --> WireSchema : "导入 wire 校验"
```

**图示来源**
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)
- [qms.ts:1-31](file://apps/web/src/shared/api/qms.ts#L1-L31)
- [data.ts:1-73](file://apps/web/src/shared/api/data.ts#L1-L73)
- [qmsData.ts:1-200](file://apps/web/src/shared/api/qmsData.ts#L1-L200)
- [objects.ts:1-200](file://apps/web/src/shared/api/objects.ts#L1-L200)
- [schemas.ts:1-24](file://apps/web/src/shared/api/schemas.ts#L1-L24)
- [wire.ts:1-200](file://apps/web/src/shared/api/wire.ts#L1-L200)

**本节来源**
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)
- [qms.ts:1-31](file://apps/web/src/shared/api/qms.ts#L1-L31)
- [data.ts:1-73](file://apps/web/src/shared/api/data.ts#L1-L73)
- [qmsData.ts:1-200](file://apps/web/src/shared/api/qmsData.ts#L1-L200)
- [objects.ts:1-200](file://apps/web/src/shared/api/objects.ts#L1-L200)
- [schemas.ts:1-24](file://apps/web/src/shared/api/schemas.ts#L1-L24)
- [wire.ts:1-200](file://apps/web/src/shared/api/wire.ts#L1-L200)

## 组件架构约定

### 功能目录 `features/**`

功能目录按领域划分，每个领域通常包含：

| 文件 | 职责 |
|---|---|
| `Panel.tsx` | 嵌入工作台的区域面板 |
| `Section.tsx` | 独立页面区块 |
| `Form.tsx` | 表单项集合 |
| `.test.tsx` | 组件级交互测试 |
| `.ts` | 纯函数或工具逻辑 |

示例结构包括：

| 功能 | 入口组件 | 协作组件 |
|---|---|---|
| 认证 | `features/auth/LoginForm.tsx` | `App.tsx` |
| 事件 | `features/events/EventWorkbench.tsx` | `SignaturePanel`、`TransitionPanel` |
| 紧急措施 | `features/containment/ContainmentPanel.tsx` | `ContainmentForm.tsx` |
| 纠正预防措施 | `features/capa/CapaPanel.tsx` | `CapaPlanForm.tsx`、`CapaSection.tsx` |
| 召回 | `features/recalls/RecallSection.tsx` | `RecallPanel.tsx` |
| 审计核对 | `features/audit/AuditVerifyPanel.tsx` | |
| 自动 OQ | `features/autooq/AutoOqPanel.tsx` | |
| 对象模型 | `features/objects/ObjectsSection.tsx` | |
| 出站消息 | `features/outbox/OutboxSection.tsx` | |
| 同步源 | `features/sync/SourceFreshnessSection.tsx` | |
| 工作台聚合 | `features/workbench/WorkbenchPage.tsx` | 上方全部领域组件 |

### 工作台数据流

`WorkbenchPage` 展示了最典型的“查询 + 变更”模式：

1. 用 `useQuery` 加载事件列表、当前事件详情、紧急措施和审计轨迹。
2. 选中事件变更后更新 `queryKey`，从而重新触发详情和关联查询。
3. 修改类操作通过 `useMutation` 发起。
4. 变更成功后通过 `queryClient.invalidateQueries` 失效相关 key，促使查询层重新拉取。
5. 错误通过 `translateError` 转为可读消息。

```mermaid
flowchart TD
    Select["选择事件"] --> SetActive["更新 selectedId"]
    SetActive --> DetailKey["生成 events 和 detail 查询 key"]
    DetailKey --> QueryList["useQuery 加载事件列表"]
    DetailKey --> QueryDetail["useQuery 加载事件详情"]
    QueryDetail --> Containment["useQuery 加载紧急措施"]
    QueryDetail --> Audit["useQuery 加载审计"]
    DetailKey --> Mutate["保存、签名、状态转换等 useMutation"]
    Mutate --> Invalidate["queryClient.invalidateQueries"]
    Invalidate --> Refetch["重新触发对应查询"]
    Refetch --> DetailKey
```

**图示来源**
- [WorkbenchPage.tsx:1-182](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L1-L182)

### 共享目录 `shared/**`

| 子目录 | 职责 |
|---|---|
| `shared/api` | 所有外部数据契约、HTTP 实现、Zod Schema |
| `shared/auth` | 会话上下文 |
| `shared/components` | 错误边界和跨功能 UI 片段 |
| `shared/lib` | 通用库代码 |
| `shared/locales` | i18n 资源 |
| `shared/test` | Vitest 环境初始化 |
| `shared/i18n.ts` | 国际化、格式化、错误翻译 |
| `shared/navigation.ts` | 业务菜单、对象类型白名单 |
| `shared/types.ts` | 领域类型，供 `qmsData.ts`、`data.ts`、`qms.ts` 引用 |

这种分工的关键价值是：**组件不直接依赖 `fetch`，也不直接接触 `object_type`、`target_ref` 这类后端命名**。API 层既是类型入口，也是校验入口。

**本节来源**
- [WorkbenchPage.tsx:1-182](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L1-L182)
- [data.ts:1-73](file://apps/web/src/shared/api/data.ts#L1-L73)
- [navigation.ts:1-55](file://apps/web/src/shared/navigation.ts#L1-L55)

## 样式与错误边界

### 全局样式约定

`src/styles.css` 使用 CSS 自定义属性定义色彩、字体和阴影。语义化变量例如墨色、纸张、信号色、确认色、阻断色和警告色，便于维持工业质量系统的可读对比。

表格样式：

| CSS 变量 | 用途 |
|---|---|
| `--ink` | 主要文本颜色 |
| `--paper` | 主表面背景 |
| `--slate` | 边框与中性控制件 |
| `--signal` | 信号和高亮 |
| `--verified` | 已确认状态 |
| `--blocked` | 阻断和错误 |
| `--muted` | 次要说明文字 |
| `--surface` | 卡片背景 |
| `--mono` | 代码和 ID 字体 |

此外，`.workbench-header` 会通过 JavaScript 把头部高度写入 `--header-height`，供其他布局计算偏移。这是响应式顶部高度的典型做法：不假设固定高度，而是测量后更新 CSS 变量。

### 错误边界

应用最外层使用 `shared/components/ErrorBoundary` 包裹所有内容。这样某个功能组件抛出的未被捕获异常不会让整页崩溃。

登录流程也有局部错误状态：

- 登录失败时清空既有错误；
- 调用 `translateError` 生成文案；
- 错误使用 `role="alert"` 提示屏幕阅读器。

工作台区的多个 `useMutation` 也用 `role="alert"` 显示翻译后的错误。

```mermaid
flowchart TD
    Component["任意业务组件"] --> TryCatch{"是否抛出错误？"}
    TryCatch -->|否| Normal["正常渲染"]
    TryCatch -->|是| ErrorBoundary["错误边界拦截"]
    ErrorBoundary --> Reset["卸载出错子树并恢复界面"]
    ApiCall["API 调用失败"] --> Translate["translateError 或 ApiError"]
    Translate --> Alert["展示可读错误或保留诊断信息"]
```

**图示来源**
- [App.tsx:1-120](file://apps/web/src/App.tsx#L1-L120)
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)
- [i18n.ts:1-59](file://apps/web/src/shared/i18n.ts#L1-L59)
- [styles.css:1-200](file://apps/web/src/styles.css#L1-L200)

**本节来源**
- [App.tsx:1-120](file://apps/web/src/App.tsx#L1-L120)
- [styles.css:1-200](file://apps/web/src/styles.css#L1-L200)

## 构建、测试与端到端配置

### TypeScript

`tsconfig.json` 启用严格模式，并要求：

| 选项 | 效果 |
|---|---|
| `target` | ES2022 |
| `moduleResolution` | Bundler |
| `jsx` | `react-jsx` |
| `strict` | 开启严格检查 |
| `noUncheckedIndexedAccess` | 索引访问必须显式安全 |
| `exactOptionalPropertyTypes` | 区分 `undefined` 与缺失 |
| `noImplicitOverride` | 继承重写需显式标记 |
| `isolatedModules` | 每文件独立编译 |

路径别名 `@/*` 指向 `src/*`，与 vite alias 保持一致。

### Vite

`vite.config.ts` 继承 vitest 的配置工厂，并注册 React 插件。它提供三项关键能力：

| 能力 | 配置内容 |
|---|---|
| 别名 | `@` → `src` |
| 开发代理 | `/api` 和 `/health` 代理到本地后端 |
| 测试配置 | jsdom 环境、全局 API、测试文件匹配、vitest setup 文件 |

开发代理允许 `localhost:5173` 下的前端直接访问 `http://127.0.0.1:8080`，无需部署即可联调。

### Vitest

| 配置项 | 值 |
|---|---|
| 运行模式 | `vitest run` |
| 监听模式 | `npm run test:watch` |
| DOM 环境 | jsdom |
| 测试包含规则 | `src/**/*.test.{ts,tsx}` |
| 初始化文件 | `src/shared/test/setup.ts` |
| 覆盖率提供程序 | v8 |
| 报告格式 | text 和 html |

`setup.ts` 把 Node 的 `localStorage` 替换为 jsdom 的 `localStorage`，并在每个用例前清理存储、重置历史并将语言设为中文。

### Playwright

Playwright 配置要求 `E2E_BASE_URL` 和 `E2E_API_BASE_URL` 必须是本地 HTTP 根地址，并校验主机、端口范围以及与开发端口不能冲突。它会拉起 `npm run dev` 作为 Web Server，并以 Chromium 桌面和 Pixel 7 移动端运行测试。

```mermaid
flowchart LR
    Dev["npm run dev"] --> Web["浏览器 localhost:5173"]
    Web --> Proxy["Vite 代理 /api、/health"]
    Proxy --> Backend["Java 后端 localhost:8080"]
    Test["npm run test:e2e"] --> PW["Playwright"]
    PW --> WebServer["Vite 开发服务器"]
    WebServer --> BackendEnv["E2E_API_BASE_URL"]
```

**图示来源**
- [vite.config.ts:1-20](file://apps/web/vite.config.ts#L1-L20)
- [playwright.config.ts:1-42](file://apps/web/playwright.config.ts#L1-L42)
- [package.json:1-38](file://apps/web/package.json#L1-L38)

**本节来源**
- [tsconfig.json:1-25](file://apps/web/tsconfig.json#L1-L25)
- [vite.config.ts:1-20](file://apps/web/vite.config.ts#L1-L20)
- [setup.ts:1-13](file://apps/web/src/shared/test/setup.ts#L1-L13)
- [playwright.config.ts:1-42](file://apps/web/playwright.config.ts#L1-L42)
- [package.json:1-38](file://apps/web/package.json#L1-L38)

## 性能优化与可访问性

### 性能考量

| 优化点 | 实现位置 | 收益 |
|---|---|---|
| 关闭查询重试 | `App` 中的 `QueryClient` | 避免质量操作反复重试造成混乱 |
| 关闭聚焦重取 | `App` 中的 `QueryClient` | 减少无意义请求 |
| 按需校验请求 | `ApiClient` 的 zod schema | 失败请求尽早报错 |
| 写操作幂等键 | `ApiClient` 与 `qmsData.ts`、`objects.ts` | 防止重复提交 |
| 对象记录分页上限 | `objects.ts` 的 `?limit=200` | 限制单次响应体积 |
| 头部尺寸动态测量 | `App` 中的 `ResizeObserver` | 避免硬编码导致布局错乱 |
| 条件渲染详情页 | `WorkbenchPage` 的 `activeId` | 避免无效查询触发 |
| 懒加载导航 | i18n 使用 `load: currentOnly` | 首屏只需当前语言键 |

需要注意的一个风险点是：`ApiClient.request` 对成功响应无条件要求提供 schema。如果新增 API 忘记传入 schema，会在运行时抛出错误而非静默返回 `never`。这是一个有意为之的安全约定。

### 可访问性要点

| 功能 | 可访问性实践 |
|---|---|
| 跳过链接 | 应用壳提供跳转到主内容的 skip link |
| 登录错误 | `role="alert"` 与错误 id 关联 |
| 表单标签 | `<label>` 通过 `htmlFor` 绑定控件 id |
| 非法输入 | 使用 `aria-invalid` 与 `aria-describedby` |
| 忙碌状态 | 提交按钮使用 `aria-busy` |
| 侧栏开关 | 使用 `aria-expanded`、`aria-controls` 和 `aria-label` |
| 活动列表 | 使用 `aria-current` 标识当前事件 |
| 语言选择 | `lang` 属性标明每个语言选项 |
| 日期展示 | 使用 `<time>` 的 `dateTime` 属性 |
| 标题聚焦 | 路由变化后把焦点移动到相应标题 |

`LoginForm` 使用 Zod 做本地校验；当邮箱为空或密码过短时，它从 `error.issues` 中提取字段名和消息，写入 `errors` 状态并渲染 `role="alert"`。这是零依赖表单校验的轻量实现。

**本节来源**
- [App.tsx:1-200](file://apps/web/src/App.tsx#L1-L200)
- [WorkbenchPage.tsx:1-182](file://apps/web/src/features/workbench/WorkbenchPage.tsx#L1-L182)
- [LoginForm.tsx:1-66](file://apps/web/src/features/auth/LoginForm.tsx#L1-L66)
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)
- [i18n.ts:1-59](file://apps/web/src/shared/i18n.ts#L1-L59)

## 故障排查

| 现象 | 可能原因 | 建议排查位置 |
|---|---|---|
| 页面报错 “缺少 root 挂载节点” | index.html 中没有 `#root` | `main.tsx` |
| 登录后无法进入工作台 | `/api/v1/auth/me` 失败后清空了 Token | `session.tsx` |
| 表单校验文案不出现 | Zod 消息不是已注册的 i18n 键 | `features/auth/LoginForm.tsx` 与 `shared/locales` |
| API 请求返回错误但没有结构化 JSON | 客户端生成 `INVALID_ERROR_ENVELOPE` | `shared/api/client.ts` |
| 后端成功但前端报错 | 请求没有提供 zod schema | `shared/api/client.ts` |
| 国际化键缺失测试失败 | 中英文键不一致或遗漏导航/对象类型 | `shared/i18n.test.ts` |
| 单元测试中 localStorage 行为异常 | Node 环境覆盖了 jsdom storage | `shared/test/setup.ts` |
| E2E 端口冲突 | 开发端口与服务端口相同 | `playwright.config.ts` |
| 导航高亮或标题异常 | URL 不在 `navigation` 中 | `shared/navigation.ts`、`App.tsx` |
| 查询数据不刷新 | mutation 的 success 未失效相关 query key | `features/workbench/WorkbenchPage.tsx` |

**本节来源**
- [main.tsx:1-30](file://apps/web/src/main.tsx#L1-L30)
- [session.tsx:1-98](file://apps/web/src/shared/auth/session.tsx#L1-L98)
- [client.ts:1-83](file://apps/web/src/shared/api/client.ts#L1-L83)
- [i18n.test.ts:1-47](file://apps/web/src/shared/i18n.test.ts#L1-L47)
- [setup.ts:1-13](file://apps/web/src/shared/test/setup.ts#L1-L13)
- [playwright.config.ts:1-42](file://apps/web/playwright.config.ts#L1-L42)

## 结论

`apps/web` 的前端架构可以概括为一条清晰的链路：**入口装配 → 会话与查询全局状态 → 路由与工作区外壳 → 按功能划分的 `features` → 稳定收敛的 `shared/api`**。

它的设计优势体现在四个方面：

1. **契约先行**：Zod Schema 同时覆盖认证、wire 和对象领域，所有 API 必须在请求处声明成功体类型。
2. **领域隔离**：`qms.ts`、`data.ts`、`objects.ts` 分别描述不同业务面，组件只依赖抽象接口。
3. **可测性强**：Vitest 使用 jsdom，Playwright 校验真实浏览器与移动设备，国际化键、导航键和错误翻译都由测试约束。
4. **可访问性内建**：从登录表单到侧栏、事件列表和日期字段，均使用了合适的 ARIA 属性和语义 HTML。

后续扩展建议继续遵守现有约定：新增 API 应同时定义 wire Schema、映射函数和类型，不要在组件中直接使用后端字段名；新增菜单应添加 `navigation` 项并确保中英文翻译一致；新增交互应在 `features` 下形成自包含目录，再通过 `WorkbenchPage` 或业务 shell 接入。

[无需来源，因为本节是对全文的总结]