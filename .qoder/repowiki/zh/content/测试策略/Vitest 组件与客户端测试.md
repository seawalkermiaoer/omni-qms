# Vitest 组件与客户端测试

<cite>
**本文引用的文件**
- [vite.config.ts](file://apps/web/vite.config.ts)
- [package.json](file://apps/web/package.json)
- [setup.ts](file://apps/web/src/shared/test/setup.ts)
- [client.test.ts](file://apps/web/src/shared/api/client.test.ts)
- [LoginForm.test.tsx](file://apps/web/src/features/auth/LoginForm.test.tsx)
- [TransitionPanel.test.tsx](file://apps/web/src/features/events/TransitionPanel.test.tsx)
- [CapaPanel.test.tsx](file://apps/web/src/features/capa/CapaPanel.test.tsx)
- [ContainmentForm.test.tsx](file://apps/web/src/features/containment/ContainmentForm.test.tsx)
- [ErrorBoundary.test.tsx](file://apps/web/src/shared/components/ErrorBoundary.test.tsx)
</cite>

## 目录

1. [文档目标与适用范围](#文档目标与适用范围)
2. [Vite 与 Vitest 配置要点](#vite-与-vitest-配置要点)
3. [全局测试装配流程](#全局测试装配流程)
4. [客户端请求与错误契约测试](#客户端请求与错误契约测试)
5. [表单类组件测试模式](#表单类组件测试模式)
6. [业务评审、围堵与关闭流程测试](#业务评审围堵与关闭流程测试)
7. [异常边界测试](#异常边界测试)
8. [测试运行方式与持续集成关系](#测试运行方式与持续集成关系)
9. [新增组件测试模板与覆盖清单](#新增组件测试模板与覆盖清单)
10. [常见问题排查](#常见问题排查)
11. [总结](#总结)

## 文档目标与适用范围

本文面向 `omni-qms` Web 前端的单元测试与组件测试。重点说明：

- 如何使用 Vite/Vitest 运行 React 组件测试。
- 如何 mock 网络层、断言请求头、处理后端错误信封和 Zod 契约违反。
- 如何使用 `render`、`screen`、`userEvent` 模拟登录、状态流转、CAPA 评审、围堵等用户流程。
- 如何通过 `ErrorBoundary` 验证渲染异常恢复。
- 如何在本地开发和 CI 中稳定执行测试，并指导新组件补充测试。

本项目采用“业务功能分组”的组织方式：组件与测试文件位于同一特征目录，例如事件流转放在 `features/events`，CAPA 放在 `features/capa`，围堵放在 `features/containment`，共享组件如认证、错误边界、API 客户端则放在 `shared` 下。因此，新增组件时应保持“组件代码与 `.test.tsx` 相邻存放”的约定。

## Vite 与 Vitest 配置要点

Vite 配置文件同时用于开发服务器和 Vitest 测试环境。其关键作用有三点：加载 React 插件、设置路径别名，以及声明测试运行参数。

| 配置项 | 作用 | 说明 |
|---|---|---|
| `plugins: [react()]` | 编译 JSX 与 React 语法 | 没有它，`.tsx` 组件无法在 Vitest 中解析 |
| `resolve.alias['@']` | 将 `@` 映射到 `src` 目录 | 测试可通过 `@/shared/i18n`、`@/features/...` 导入真实模块 |
| `test.environment: 'jsdom'` | 提供 `window`、`document`、`localStorage` | 必须使用，否则 React Testing Library 无法挂载组件树 |
| `test.globals: true` | 使 `vi`、`describe`、`expect` 成为全局变量 | 测试文件可直接引用这些函数，也可显式从 `vitest` 导入 |
| `test.include` | 只运行 `*.test.ts`、`*.test.tsx` | 防止其他脚本被误识别为测试 |
| `test.setupFiles` | 在每个测试环境启动后执行初始化脚本 | 引入扩展断言、清理存储、切换语言 |
| `coverage.provider` 与 `coverage.reporter` | 基于 v8 生成覆盖率报告 | 报告输出到控制台和 HTML |

开发服务器的代理默认指向本地 `http://127.0.0.1:8080`；若设置了环境变量 `E2E_API_BASE_URL`，也会用于 `/api` 与 `/health`。这个端口仅影响开发与 E2E 场景，Vitest 组件测试通常不需要真实后端，而是通过 `vi.mock` 或注入的请求实现隔离外部调用。

```mermaid
flowchart LR
    TestFile["组件或客户端测试文件"] --> Config["Vitest 配置"]
    Config --> Jsdom["jsdom 浏览器环境"]
    Config --> Aliases["@ 路径别名"]
    Config --> Setup["全局 setup.ts"]
    Setup --> Globals["全局 vi、beforeEach 与语言初始化"]
    Setup --> Storage["清空 localStorage 与 history"]
    TestFile --> RenderTree["React 组件树"]
    RenderTree --> Assertions["断言 DOM、事件回调与错误信息"]
```

**图示来源**
- [vite.config.ts:1-20](file://apps/web/vite.config.ts#L1-L20)
- [setup.ts:1-13](file://apps/web/src/shared/test/setup.ts#L1-L13)

**本节来源**
- [vite.config.ts:1-20](file://apps/web/vite.config.ts#L1-L20)
- [package.json:1-38](file://apps/web/package.json#L1-L38)

## 全局测试装配流程

每个测试用例在执行前都会经过固定顺序的初始化过程：

1. Vitest 载入 `@testing-library/jest-dom/vitest`，注册 `toBeInTheDocument`、`toHaveTextContent` 等扩展匹配器。
2. `setup.ts` 使用 `vi.stubGlobal` 把 Node 的 `localStorage` 替换为 jsdom 中的 `localStorage`。这一步对 Node 24 尤为重要，因为默认全局存储会干扰 per-test 的浏览器存储行为。
3. `import type {} from 'vitest/jsdom'` 仅为 TypeScript 提供类型信息，不产生运行时副作用。
4. `beforeEach` 清理 `localStorage`、将浏览器历史重置为根路径，并把国际化语言统一设置为中文。

这种“先初始化环境，再运行用例”的顺序非常重要。如果测试依赖 `localStorage`、路由或国际化文案，但没有依赖此 setup 文件，可能出现随机失败。当前项目已在 `vite.config.ts` 中通过 `setupFiles` 启用该文件，因此无需在每个测试文件中重复编写通用清理逻辑。

```mermaid
sequenceDiagram
    participant Test as "单个测试文件"
    participant Vitest as "Vitest 测试环境"
    participant JSDOM as "jsdom 窗口对象"
    participant Setup as "全局 setup.ts"
    participant Component as "被测组件"

    Test->>Vitest: 导入描述、断言和用户事件
    Vitest->>JSDOM: 创建 window、document、storage
    Vitest->>Setup: 在测试环境开始时加载
    Setup->>Setup: 注册 jest-dom 扩展断言
    Setup->>JSDOM: 注入 jsdom localStorage
    Setup->>Setup: beforeEach 清理 localStorage
    Setup->>JSDOM: 重置 history
    Setup->>Setup: 切换到中文国际化
    Vitest->>Component: render 组件
    Vitest->>Vitest: 执行断言
```

**图示来源**
- [vite.config.ts:11-18](file://apps/web/vite.config.ts#L11-L18)
- [setup.ts:1-13](file://apps/web/src/shared/test/setup.ts#L1-L13)

**本节来源**
- [setup.ts:1-13](file://apps/web/src/shared/test/setup.ts#L1-L13)
- [vite.config.ts:11-18](file://apps/web/vite.config.ts#L11-L18)

## 客户端请求与错误契约测试

客户端测试的核心是隔离 HTTP 副作用，并验证三类契约：请求头、错误信封和数据契约校验。

### Mock fetchImpl 的基本思路

测试不发起真实网络请求，而是通过 `vi.fn()` 构造一个类型安全的 mock 函数，并使其返回 Promise 化的 `Response` 对象。示例断言覆盖了：

- POST 请求携带 `Authorization` 与 `Idempotency-Key`。
- 成功响应被反序列化为结构化数据。
- 服务端错误响应体被转换为具名 `ApiError`。
- 符合 HTTP 状态码但形状错误的响应仍会被 Zod 契约检查拦截。

其中，`Authorization` 应呈现为 `Bearer <token>`；令牌来自 API 客户端配置的 `getToken`。`Idempotency-Key` 则来自调用方传入的幂等键，适合重试、干运行与审计场景。请求体需要保持 `application/json` 内容类型。

### 错误信封转换

当后端返回非成功状态时，客户端测试期望抛出带有明确字段的 `ApiError`。测试断言了错误名称、错误码、HTTP 状态码以及 `request_id`。这样可以在 UI 层对错误进行分类展示，例如禁止签名、权限不足、会话失效等。

### Zod 契约违反

即使响应状态成功，如果数据结构与 Zod schema 不一致，客户端也应拒绝并抛出包含 `errors.contract` 的错误。这属于数据一致性层面的防御：上游接口变更、迁移未完全部署、前端字段遗漏，都应尽早暴露给开发者而不是静默失败。

```mermaid
flowchart TD
    Start(["发起 request"]) --> BuildHeaders["构建 Authorization<br/>与 Idempotency-Key"]
    BuildHeaders --> CallFetch["调用注入的 fetchImpl"]
    CallFetch --> StatusCheck{"状态是否成功?"}
    StatusCheck -->|"否"| ParseEnvelope["解析后端错误信封"]
    ParseEnvelope --> ThrowApi["抛出 ApiError"]
    StatusCheck -->|"是"| ValidateSchema["用 Zod schema 校验响应"]
    ValidateSchema --> Valid{"契约是否符合?"}
    Valid -->|"否"| ContractError["抛出 errors.contract"]
    Valid -->|"是"| ReturnData["返回结构化的业务数据"]
    ThrowApi --> End(["测试结束"])
    ContractError --> End
    ReturnData --> End
```

**图示来源**
- [client.test.ts:1-67](file://apps/web/src/shared/api/client.test.ts#L1-L67)

**本节来源**
- [client.test.ts:1-67](file://apps/web/src/shared/api/client.test.ts#L1-L67)

## 表单类组件测试模式

表单组件测试的关键是把“用户输入 → 表单验证 → 提交回调”这条链路写清楚，而不是直接依赖网络。以下以登录、状态流转、CAPA 评审和围堵为例。

### LoginForm 测试要点

`LoginForm.test.tsx` 演示了最简单的“输入验证优先于 API 调用”的模式：

1. 使用 `userEvent.setup()` 获取实例，避免多个交互共享内部状态。
2. 通过 `getByLabelText` 选择邮箱和密码输入框。
3. 使用 `findByText` 等待错误提示出现。
4. 最后断言 `onSubmit` 未被调用。
5. 第二个用例填写合法邮箱与密码，断言 `onSubmit` 被调用，并传入结构化凭据对象。

这个例子适用于任何使用 `react-hook-form` 或其他表单库的登录、注册和配置入口。

### TransitionPanel 与评审分支

状态流转组件的重点是：

- 空原因不得提交。
- 国际化切换后提示文案正确，但业务载荷不变。
- 不应允许将当前状态作为目标状态。
- 最终提交的是 `{ toState, reason }` 这样的领域载荷。
- 选项集合应排除当前状态，并保留其他有效状态。

注意该用例中使用 `act` 包装异步国际化切换。国际化切换是异步操作，React 更新完成后才进行断言可避免间歇性失败。

### CapaPanel 有效性评审

CAPA 评审覆盖更完整的业务流程：

| 场景 | 输入 | 预期结果 |
|---|---|---|
| 缺少证据、审核人和指标结果 | 只点击提交 | 分别显示三条验证错误，不调用提交回调 |
| 观察窗口结束前评审 | 评审时间早于窗口结束 | 显示“评审时间不得早于观察窗口结束”，不调用提交回调 |
| 判定有效 | 附证据、指定审核人、给出指标结果 | 提交有效性结论 |
| 判定无效 | 选择无效结论并填写评审数据 | 提交无效结论，并断言 UI 提示重新打开和升级处理 |
| 国际化 | 切换为英文 | 提示信息翻译，但 evidence 与枚举载荷保持不变 |

`CapaPanel` 的数据结构由共享类型定义，测试通过内联 mock 对象复现完整评审上下文。这种“最小必要数据”的方式让用例更容易阅读和调试。

### ContainmentForm 围堵提交流程

围堵表单覆盖了业务必需字段、数值校验和错误路径：

- 必填项缺失时应拒绝提交。
- 数量为零或负数时应拒绝提交。
- 完整填写后应提交包含动作类型、原因、目标系统、目标对象、目标版本、授权依据、数量和截止时间载荷。
- 国际化和英文路径下的枚举与数字字段保持一致，只是提示文案变化。

```mermaid
stateDiagram-v2
    [*] --> 空白状态
    空白状态 --> 输入中 : "填写字段"
    输入中 --> 校验失败 : "点击提交且缺少必填字段"
    输入中 --> 校验失败 : "数量为非正数"
    输入中 --> 已提交 : "所有必填字段有效"
    校验失败 --> 输入中 : "继续编辑"
    已提交 --> 收到回调 : "onSubmit 被调用"
    收到回调 --> [*]
```

**图示来源**
- [ContainmentForm.test.tsx:1-133](file://apps/web/src/features/containment/ContainmentForm.test.tsx#L1-L133)
- [LoginForm.test.tsx:1-32](file://apps/web/src/features/auth/LoginForm.test.tsx#L1-L32)
- [TransitionPanel.test.tsx:1-54](file://apps/web/src/features/events/TransitionPanel.test.tsx#L1-L54)
- [CapaPanel.test.tsx:1-130](file://apps/web/src/features/capa/CapaPanel.test.tsx#L1-L130)

**本节来源**
- [LoginForm.test.tsx:1-32](file://apps/web/src/features/auth/LoginForm.test.tsx#L1-L32)
- [TransitionPanel.test.tsx:1-54](file://apps/web/src/features/events/TransitionPanel.test.tsx#L1-L54)
- [CapaPanel.test.tsx:1-130](file://apps/web/src/features/capa/CapaPanel.test.tsx#L1-L130)
- [ContainmentForm.test.tsx:1-133](file://apps/web/src/features/containment/ContainmentForm.test.tsx#L1-L133)

## 异常边界测试

`ErrorBoundary` 测试关注三个用户关心的质量点：

1. **正常态**：子组件能够正常渲染。
2. **错误态**：子组件抛出异常时，页面不白屏，并且显示可读的错误信息。
3. **恢复态**：父组件清除异常状态后，点击重试按钮能重新渲染子组件。

该测试使用了两种常见技巧：

- 通过 `vi.spyOn(console, 'error')` 抑制 React 和第三方库抛出的 console 错误，避免干扰测试结果。
- 将渲染异常的条件封装成局部组件，便于控制是否抛出错误，从而在同一测试集中验证成功与失败两条分支。

对于复杂组件，推荐把真实渲染失败的组件抽取为轻量 stub，只在测试中暴露触发异常的开关。这样可以避免污染实际源码，也让用例意图更清晰。

```mermaid
flowchart TD
    RenderStart["渲染 ErrorBoundary 包裹的子组件"] --> CheckException{"子组件是否抛出异常?"}
    CheckException -->|"否"| Success["正常展示子组件内容"]
    CheckException -->|"是"| Fallback["展示错误边界降级界面"]
    Fallback --> UserClick["用户点击重试"]
    UserClick --> Rerender["父组件重新渲染子组件"]
    Rerender --> Success
    Fallback --> NoRecover["无法恢复则保持错误界面"]
```

**图示来源**
- [ErrorBoundary.test.tsx:1-54](file://apps/web/src/shared/components/ErrorBoundary.test.tsx#L1-L54)

**本节来源**
- [ErrorBoundary.test.tsx:1-54](file://apps/web/src/shared/components/ErrorBoundary.test.tsx#L1-L54)

## 测试运行方式与持续集成关系

### 本地常用命令

| 命令 | 含义 |
|---|---|
| `npm run test` | 一次性运行全部匹配的单元测试 |
| `npm run test:watch` | 进入 watch 模式，修改文件后自动重跑相关用例 |
| `npm run test:e2e` | 运行基于 Playwright 的端到端测试，不在本文件范围内 |
| `npm run dev` | 启动 Vite 开发服务器，不运行测试 |
| `npm run build` | 执行 TypeScript 类型检查与生产构建 |
| `npm run typecheck` | 只做类型检查，不包含任何测试 |

测试文件由 `vite.config.ts` 中的 `include: ['src/**/*.test.{ts,tsx}']` 收集。因此，只要文件名以 `.test.` 结尾并放置在 `src` 及其子目录中，就会被自动发现。

### CI 关系

该仓库本身未发现专门针对 `npm run test` 的 GitHub Actions YAML；CI 行为取决于上层仓库或组织级工作流配置。当前可确认的关联如下：

- Vite 开发服务器和 `/api`、`/health` 代理可能读取 `E2E_API_BASE_URL`，而 `npm run test` 不启动真实后端。
- E2E 测试通过 Playwright 单独执行，不应与 Vitest 单元测试混为一谈。
- 如果在 CI 中加入 Vitest 步骤，建议优先使用 `npm run test` 的无头模式，并确保安装完整 devDependencies。
- 覆盖率由 `v8` provider 支持，适合在 Linux 类 CI 环境中运行并生成文本与 HTML 报告。

**本节来源**
- [package.json:6-13](file://apps/web/package.json#L6-L13)
- [package.json:27-38](file://apps/web/package.json#L27-L38)
- [vite.config.ts:11-18](file://apps/web/vite.config.ts#L11-L18)

## 新增组件测试模板与覆盖清单

### 推荐复制的测试模板

不同组件的复杂度不同，可按功能选择起始模板：

| 组件类型 | 推荐参考模板 | 理由 |
|---|---|---|
| 简单登录表单 | [LoginForm.test.tsx](file://apps/web/src/features/auth/LoginForm.test.tsx) | 输入验证 + 提交回调 |
| 下拉选择与原因输入 | [TransitionPanel.test.tsx](file://apps/web/src/features/events/TransitionPanel.test.tsx) | 选项过滤、国际化、载荷校验 |
| 多字段业务表单 | [ContainmentForm.test.tsx](file://apps/web/src/features/containment/ContainmentForm.test.tsx) | 必填校验、数值校验、错误路径 |
| 带评审状态的复杂表单 | [CapaPanel.test.tsx](file://apps/web/src/features/capa/CapaPanel.test.tsx) | 多阶段结论、约束条件、UI 反馈 |
| 容错组件 | [ErrorBoundary.test.tsx](file://apps/web/src/shared/components/ErrorBoundary.test.tsx) | 成功、失败、重试三条分支 |
| HTTP 客户端 | [client.test.ts](file://apps/web/src/shared/api/client.test.ts) | 请求头、错误信封、Zod 契约 |

### 应覆盖的用户场景

新增组件至少应考虑以下状态：

| 状态 | 应验证的内容 |
|---|---|
| 默认态 | 未交互时的初始文案、可用选项和禁用逻辑 |
| 输入态 | 用户填写后的中间状态，包括必填提示和错误提示 |
| 提交态 | `onSubmit` 或对外副作用被调用的载荷是否正确 |
| 国际化合规 | 中英文切换时文案变化，业务数据和枚举值不变 |
| 约束态 | 业务规则拒绝提交的用例 |
| 错误态 | 网络错误、后端错误信封、Zod 契约违反的处理 |
| 可恢复态 | 重试按钮或状态重置后是否能回到正常工作分支 |

### 资深开发者注意事项

- 如需 mock 网络，优先复用 `vi.fn()` 返回 Promise `Response` 的风格，并与 `createApiClient`、`fetchImpl` 等实现保持一致。
- `vi.stubGlobal('localStorage', ...)` 只在 setup 文件中执行一次，组件测试不应自行重复改写全局存储，除非测试确实需要隔离。
- 使用 `userEvent.setup()` 保存实例，并在多次 `click`、`type`、`selectOptions` 之间复用，避免隐式状态差异。
- 异步国际化、数据加载和延迟渲染请使用 `waitFor`、`findBy*` 或 `act`，不要使用静态 `setTimeout`。
- 断言库选择：本项目使用 Vitest 内置的 `expect`，并通过 `@testing-library/jest-dom/vitest` 增加 DOM 专用匹配器。业务对象比较建议使用 `toEqual`，结构化部分比较可使用 `toMatchObject`，类型安全对象则可用 `satisfies` 缩小契约范围。

**本节来源**
- [LoginForm.test.tsx:1-32](file://apps/web/src/features/auth/LoginForm.test.tsx#L1-L32)
- [TransitionPanel.test.tsx:1-54](file://apps/web/src/features/events/TransitionPanel.test.tsx#L1-L54)
- [ContainmentForm.test.tsx:1-133](file://apps/web/src/features/containment/ContainmentForm.test.tsx#L1-L133)
- [CapaPanel.test.tsx:1-130](file://apps/web/src/features/capa/CapaPanel.test.tsx#L1-L130)
- [ErrorBoundary.test.tsx:1-54](file://apps/web/src/shared/components/ErrorBoundary.test.tsx#L1-L54)
- [client.test.ts:1-67](file://apps/web/src/shared/api/client.test.ts#L1-L67)

## 常见问题排查

| 现象 | 可能原因 | 解决方向 |
|---|---|---|
| `document is not defined` | 未使用 jsdom 环境 | 确认 `vite.config.ts` 中 `test.environment` 为 `jsdom` |
| `toBeInTheDocument is not a function` | 未加载 jest-dom 扩展 | 确认 `setup.ts` 导入 `@testing-library/jest-dom/vitest` |
| 国际化文案为英文 | `beforeEach` 未生效 | 检查测试是否仍由 `setupFiles` 管理，而非手动覆盖 |
| 某些测试偶发失败 | 异步切换国际化或加载未完成 | 用 `findBy*`、`waitFor` 或 `act` 替换同步断言 |
| 真实网络请求意外发出 | 未 mock `fetchImpl` 或未走注入接口 | 使用 `vi.fn()` 并传给 API 客户端 |
| 覆盖率统计为 0 | 未运行 `npm run test` 或配置未扫描源码 | 确认 Vitest 配置覆盖对应源码路径 |
| CI 环境缺少 v8 报告 | Node 与 Vitest 组合不支持 | 按包管理器要求安装完整依赖，或使用 CI 推荐组合 |

**本节来源**
- [vite.config.ts:11-18](file://apps/web/vite.config.ts#L11-L18)
- [setup.ts:1-13](file://apps/web/src/shared/test/setup.ts#L1-L13)

## 总结

`apps/web` 的测试体系围绕四个层次构建：

1. **Vitest 配置层**：用 jsdom、路径别名和 `setupFiles` 提供浏览器语义、模块导入与统一初始化。
2. **网络契约层**：通过 `fetchImpl` mock、`Authorization` 与 `Idempotency-Key` header、`ApiError` 信封和 Zod `errors.contract` 保障请求稳定性。
3. **组件交互层**：使用 `render`、`screen`、`userEvent` 表达“默认态、输入态、提交态、错误态、恢复态”。
4. **边界与恢复层**：用 `ErrorBoundary` 测试确保失败不会传播到整个应用。

对于初学者，先从 `LoginForm.test.tsx` 学会“点击、输入、断言回调”，再学习 `client.test.ts` 的网络契约断言；对于资深开发者，应重点关注 setup 执行顺序、异步国际化与重试、以及错误分类和数据结构校验的一致性。新增组件时遵循现有测试命名、就近放置和场景覆盖清单，可显著降低回归成本。