## 1. 采用的体系
OMNI-QMS 的前端 `apps/web` 使用 **纯原生 CSS + CSS Custom Properties（CSS 变量）**，不依赖任何 UI 组件库（React Material、Ant Design）、CSS-in-JS（emotion/styled-components）或原子化工具（Tailwind）。Vite 直接加载 `src/styles.css`。依赖清单（`package.json`）中不含 tailwind/sass/postcss 插件，仅通过 `@vitejs/plugin-react` 构建 React + TypeScript 应用。

## 2. 关键文件
- `apps/web/src/styles.css`：全局样式唯一入口（约 970+ 行），承担所有视觉定义。
- `apps/web/package.json`：依赖声明确认无样式框架依赖。
- `apps/web/src/features/auth/LoginForm.tsx`：典型示例，组件内使用语义化 `className="login-form"` 等类名。

## 3. 架构与约定
- **设计令牌集中放在 `:root`**：`styles.css` 顶部以 `--ink` / `--graphite` / `--slate` / `--paper` / `--rule` / `--signal` / `--verified` / `--blocked` / `--muted` / `--surface` / `--tint` / `--hover` / `--warning` / `--danger-tint` 以及字体族变量 `--mono` / `--sans` 作为全仓统一色板与字族，组件只引用变量名，不写硬编码颜色。
- **BEM 风格类名**：采用类似 `workbench` / `workbench-header` / `workbench-main` / `event-workbench` / `containment-panel` / `event-list` / `login-form` / `session-restoring` 的扁平/嵌套命名，用于模块边界隔离。
- **全局 reset 与基础样式**：`
* { box-sizing: border-box; }
body {
  margin: 0;
  background: var(--graphite);
  color: var(--ink);
  font-family: var(--sans);
  font-size: 16px;
  line-height: 1.6;
}
` 提供基线排版。
- **主题切换机制**：`color-scheme: light` 位于 `:root`；目前未实现暗色态，扩展需在同一定义处增加 dark 覆盖。
- **布局策略**：主要布局基于 Flexbox 与 CSS Grid（如 `.workbench-page { display: grid; grid-template-columns: minmax(13rem, 17rem) minmax(0, 1fr); }`、`.workbench-header` 用 `flex` + `gap`），响应式通过 `minmax()` 与视口单位驱动，未见媒体查询断点。
- **状态语义色彩**：`--signal`（主动作，青绿色 #00857d）、`--blocked`（阻断/错误，#b13c38）、`--warning`（警告，#8b651c）、`--verified`（已通过，#237456）等构成 QMS 业务的四色信号系统，被 login error、alert、border-left 指示条复用。
- **无预处理器**：`package.json` 与源码均未出现 `.scss/.sass`，也没有 `tailwind.config.*`；样式是手写 CSS 而非生成产物。

## 4. 约定与约束
- 新增视觉常量应添加到 `:root` 下的 `--xxx` 变量，而非在组件或规则内硬编码十六进制值（现有 `styles.css` 中的变量即体现该约定）。
- 新组件类名遵循当前已有的 BEM 风格语义命名（如 `<section className="xxx-panel">`），并通过 `styles.css` 中同名字选择器承接样式。
- 业务语义状态使用 `--signal` / `--blocked` / `--warning` / `--verified` 四类信号色，保持登录表单、工作面板、告警区域的视觉一致性。
- 布局统一使用 `display: flex` 与 `display: grid` 组合，避免引入第三方栅格或工具类框架。
- 由于当前不存在暗色模式媒体查询与 `prefers-color-scheme` 分支，新增样式默认按 `light` 方案编写。