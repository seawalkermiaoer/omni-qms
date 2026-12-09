# 源系统拦截控制 API

<cite>
**本文引用的文件**   
- [interception.rs](file://crates/qms-api/src/routes/interception.rs)
- [kernel interception.rs](file://crates/qms-kernel/src/interception.rs)
- [source_interception.sql](file://migrations/20261206000023_source_interception.sql)
- [接口注册与 OpenAPI](file://crates/qms-api/src/lib.rs)
- [OpenAPI 元数据](file://crates/qms-api/src/openapi.rs)
- [后端测试 source_interception.rs](file://crates/qms-api/tests/source_interception.rs)
- [内核单元测试 interception.rs](file://crates/qms-kernel/tests/interception.rs)
- [端到端测试 interception-promise.spec.ts](file://apps/web/e2e/interception-promise.spec.ts)
</cite>

## 目录

1. [文档范围与定位](#文档范围与定位)
2. [项目结构与实现入口](#项目结构与实现入口)
3. [核心概念：拦截、拦截能力与发货承诺](#核心概念拦截拦截能力与发货承诺)
4. [数据摄入流水线中的拦截点](#数据摄入流水线中的拦截点)
5. [Interception 与 Source Responsibility 的区别](#interception-与-source-responsibility-的区别)
6. [GET /api/v1/source-interception/{source_system}](#get-apiv1source-intersectionsourcesystem)
7. [PUT /api/v1/source-interception/{source_system}](#put-apiv1source-intersectionsourcesystem)
8. [状态码与错误码总览](#状态码与错误码总览)
9. [幂等性与并发安全](#幂等性与并发安全)
10. [架构与调用流程](#架构与调用流程)
11. [常见问题与排障建议](#常见问题与排障建议)
12. [结论](#结论)

### 文档范围与定位

源系统拦截控制 API 暴露的是“对某个源系统在出货冻结场景下的行为约定”，而不是一个通用开关。请求者不能通过接口简单地说“此源的后续事件全部暂停”；接口描述的是该源系统在面对“冻结”与“发运”同时发生时的拦截能力，平台据此决定是否可以在冻结回执上对外承诺“发货已被阻止”。

API 只包含两个端点：

| 用途 | HTTP 方法 | URL 模式 | 作用 |
|---|---:|---|---|
| 查询拦截能力与评估 | `GET` | `/api/v1/source-interception/{source_system}` | 返回已登记记录及其能否支持发货承诺的完整评估 |
| 建立或更新拦截登记 | `PUT` | `/api/v1/source-interception/{source_system}` | 以事务加唯一主键形式写入能力说明、竞争测试、整改说明和现场兜底 |

这两个端点由 `crates/qms-api/src/routes/interception.rs` 实现，并由 `crates/qms-api/src/lib.rs` 注册到 `/api/v1/source-interception/{source_system}` 路径下。查询和变更分别对应 `get_source_interception` 与 `set_source_interception`。

**本节引用来源**
- [接口注册与 OpenAPI:94-98](file://crates/qms-api/src/lib.rs#L94-L98)
- [OpenAPI 元数据:740-755](file://crates/qms-api/src/openapi.rs#L740-L755)
- [interception.rs:120-146](file://crates/qms-api/src/routes/interception.rs#L120-L146)

### 项目结构与实现入口

接口代码按“路由层 + 领域模型 + 持久化”分层组织：

| 层次 | 文件 | 主要职责 |
|---|---|---|
| Web 路由 | `crates/qms-api/src/routes/interception.rs` | 解析 URL、校验权限、解析请求体、构造结果 JSON、调用审计 |
| 领域模型 | `crates/qms-kernel/src/interception.rs` | 定义拦截能力、拦截记录、阻断器、注册校验与承诺判断 |
| 数据库迁移 | `migrations/20261206000023_source_interception.sql` | 创建 `source_interception` 表并启用行级隔离 |
| 集成测试 | `crates/qms-api/tests/source_interception.rs` | 真实数据库上的端点与约束用例 |
| 单元与边界测试 | `crates/qms-kernel/tests/interception.rs` | 能力解析、空值、阻断列表与校验逻辑 |
| 浏览器 E2E 用例 | `apps/web/e2e/interception-promise.spec.ts` | 从登录、注册拦截到发货承诺拒绝或批准的完整流程 |

```mermaid
graph TB
    Client["客户端或管理平台"] --> Route["HTTP 路由<br/>GET 或 PUT /api/v1/source-interception/{source_system}"]
    Route --> Kernel["领域模型<br/>validate_interception<br/>assess_interception"]
    Kernel --> DB["持久化<br/>source_interception"]
    Route --> Audit["审计日志<br/>SOURCE_INTERCEPTION_SET"]
    Route --> Response["响应 JSON<br/>may_promise_blocked 与 blockers"]
    DB --> Response
    Kernel --> Response
```

**图示来源**
- [接口注册与 OpenAPI:94-98](file://crates/qms-api/src/lib.rs#L94-L98)
- [interception.rs:128-146](file://crates/qms-api/src/routes/interception.rs#L128-L146)
- [interception.rs:149-200](file://crates/qms-api/src/routes/interception.rs#L149-L200)
- [interception.rs:201-284](file://crates/qms-api/src/routes/interception.rs#L201-L284)
- [kernel interception.rs:201-282](file://crates/qms-kernel/src/interception.rs#L201-L282)
- [source_interception.sql:9-22](file://migrations/20261206000023_source_interception.sql#L9-L22)

**本节引用来源**
- [接口注册与 OpenAPI:94-98](file://crates/qms-api/src/lib.rs#L94-L98)
- [OpenAPI 元数据:740-755](file://crates/qms-api/src/openapi.rs#L740-L755)
- [source_interception.sql:9-22](file://migrations/20261206000023_source_interception.sql#L9-L22)

### 核心概念：拦截、拦截能力与发货承诺

API 中的 `capability` 不是“接收事件开关”，而是三种互斥的能力声明之一：

| 能力值 | 含义 | 是否可承诺阻止发货 |
|---|---|---:|
| `ATOMIC` | 冻结与并发发运不会发生“两个都成功”的结果 | 仅在提供非空白竞争测试参考时可为真 |
| `NOT_ATOMIC` | 发运仍可能在冻结处理期间发出 | 永远不可承诺阻止发货 |
| `UNKNOWN` | 尚未建立该源系统的拦截行为 | 不可承诺阻止发货 |

当无法承诺阻止发货时，响应会返回若干 `blockers`。阻断原因包括：

| 阻断代码 | 触发条件 |
|---|---|
| `INTERCEPTION_CAPABILITY_UNDECLARED` | 未登记任何拦截记录 |
| `INTERCEPTION_CAPABILITY_UNKNOWN` | 能力为 `UNKNOWN` |
| `INTERCEPTION_NOT_ATOMIC` | 能力为 `NOT_ATOMIC` |
| `INTERCONCURRENCY_TEST_MISSING` | 能力为 `ATOMIC`，但缺少或空白竞争测试参考 |
| `INTERCEPTION_FALLBACK_MISSING` | `NOT_ATOMIC` 且无有效整改说明或现场兜底 |

这些判定在 `assess_interception` 中完成；注册时的参数校验则由 `validate_interception` 负责。

**本节引用来源**
- [kernel interception.rs:15-35](file://crates/qms-kernel/src/interception.rs#L15-L35)
- [kernel interception.rs:37-90](file://crates/qms-kernel/src/interception.rs#L37-L90)
- [kernel interception.rs:92-116](file://crates/qms-kernel/src/interception.rs#L92-L116)
- [kernel interception.rs:118-200](file://crates/qms-kernel/src/interception.rs#L118-L200)
- [kernel interception.rs:201-282](file://crates/qms-kernel/src/interception.rs#L201-L282)

### 数据摄入流水线中的拦截点

需要明确一个关键边界：**`GET`/`PUT` 源系统拦截接口并不直接暂停事件摄入**。真正影响事件处理的关键是“冻结命令是否可在出库方向上承诺阻止发运”。

当前仓库中与“拦截 + 事件”交互的相关阶段如下：

1. 外部源系统先提交源记录与事件。
2. 平台根据业务规则生成质量事件。
3. 质量控制角色下发冻结等处置动作。
4. 平台评估目标源系统是否可承诺“阻止发运”。
5. 只有 `ATOMIC` 能力且具备竞争测试证据时，才会设置发货承诺。
6. 其他情况下仍可发放冻结，但承诺字段保持 `false`。
7. 源系统回传回执后，回执仅用于确认实际执行状态，不会因此“事后制造”发货承诺。

这意味着，如果把拦截理解为“暂停新事件进入平台”，则该理解不准确；准确理解是：它声明的是该源系统在冲突业务动作上的原子性保证，平台据此限制自己能否作出更强的发货承诺。

```mermaid
flowchart TD
    Ingest["源系统摄入源记录或事件"] --> Event["生成质量事件"]
    Event --> Hold["下发冻结等处置动作"]
    Hold --> Assess["读取该源系统的拦截登记"]
    Assess --> Atomic{"能力为 ATOMIC<br/>且具备竞争测试？"}
    Atomic -->|"是"| Promise["承诺阻止发货"]
    Atomic -->|"否"| DenyPromise["不得承诺阻止发货"]
    DenyPromise --> Fallback{"存在整改或现场兜底？"}
    Fallback -->|"是"| KeepHold["保留冻结但不承诺"]
    Fallback -->|"否"| KeepHold
    Hold --> Ack["源系统回执确认"]
    Ack --> NoManufacture["回执不制造发货承诺"]
```

**图示来源**
- [interception.rs:128-146](file://crates/qms-api/src/routes/interception.rs#L128-L146)
- [interception.rs:149-200](file://crates/qms-api/src/routes/interception.rs#L149-L200)
- [kernel interception.rs:201-282](file://crates/qms-kernel/src/interception.rs#L201-L282)
- [后端测试 source_interception.rs:201-393](file://crates/qms-api/tests/source_interception.rs#L201-L393)
- [端到端测试 interception-promise.spec.ts:161-267](file://apps/web/e2e/interception-promise.spec.ts#L161-L267)

**本节引用来源**
- [后端测试 source_interception.rs:100-140](file://crates/qms-api/tests/source_interception.rs#L100-L140)
- [端到端测试 interception-promise.spec.ts:25-160](file://apps/web/e2e/interception-promise.spec.ts#L25-L160)

### Interception 与 Source Responsibility 的区别

两者常被混用，但在本仓库中具有不同语义：

| 维度 | Source Responsibility | Interception |
|---|---|---|
| 关注问题 | “谁对该数据负责” | “该源系统与发运冲突时是否原子拦截” |
| 是否改变责任归属 | 是 | 不是 |
| 是否使平台承诺阻止发运 | 通常不是其目的 | 是唯一能允许平台承诺阻止发货的依据 |
| 失败分支 | 可能导向重新分配或换责 | 导向阻断、整改或现场兜底 |
| 典型风险 | 责任漂移或重复接收 | 发运与冻结竞态导致实际已发货但仍标记冻结 |
| 数据来源 | 可由业务流程或同步配置管理 | 必须由人类身份手工登记并留下整改或兜底依据 |
| API 是否自动切换 | 取决于对应接口实现 | `PUT` 被显式限制为仅限人类身份 |

简言之，Source Responsibility 处理的是“这条消息最终归谁解释和处理”，而 Interception 处理的是“平台能不能自信地告诉客户：这条源系统对应的货物没有出去”。后者更接近一种“暂存+兜底”的安全承诺约束，而不是把数据转交给另一个负责人。

**本节引用来源**
- [kernel interception.rs:15-35](file://crates/qms-kernel/src/interception.rs#L15-L35)
- [kernel interception.rs:92-116](file://crates/qms-kernel/src/interception.rs#L92-L116)
- [interception.rs:149-190](file://crates/qms-api/src/routes/interception.rs#L149-L190)
- [后端测试 source_interception.rs:329-360](file://crates/qms-api/tests/source_interception.rs#L329-L360)

### GET /api/v1/source-interception/{source_system}

#### 基本信息

| 项目 | 内容 |
|---|---|
| HTTP 方法 | `GET` |
| URL | `/api/v1/source-interception/{source_system}` |
| 路径参数 | `source_system`：字符串形式的目标源系统标识 |
| 认证要求 | 登录令牌及租户上下文 |
| 授权动作 | 读操作 |
| 权限资源标识 | `SOURCE_INTERCEPTION` |
| 默认状态码 | `200` |

#### 路径参数

| 参数名 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `source_system` | 字符串 | 是 | 待查询的源系统名称 |

#### 响应结构

| 字段 | 类型 | 说明 |
|---|---|---|
| `source_system` | 字符串 | 本次评估的源系统 |
| `may_promise_blocked` | 布尔值 | 是否可以为该源系统承诺阻止出货 |
| `blockers` | 数组 | 阻止发货承诺的原因列表；为空表示可通过 |
| `entry` | 对象或空值 | 数据库中存在的登记信息；未登记时为 `null` |
| `entry.source_system` | 字符串 | 已登记的源系统 |
| `entry.capability` | 字符串 | 能力值，取值为 `ATOMIC`、`NOT_ATOMIC`、`UNKNOWN` |
| `entry.concurrency_test_ref` | 字符串或空值 | 证明原子性的竞争测试参考 |
| `entry.remediation` | 字符串或空值 | 若尚未具备原子拦截，需完成的整改说明 |
| `entry.onsite_fallback` | 对象或空值 | 指定负责人与其现场操作步骤 |
| `entry.established_at` | 时间戳或空值 | 登记建立时间 |

`blockers` 每项至少包含 `code` 和 `message`。多个阻断条件可以同时出现，例如未声明能力、能力未知、非原子以及缺失兜底。

**本节引用来源**
- [interception.rs:45-73](file://crates/qms-api/src/routes/interception.rs#L45-L73)
- [interception.rs:77-116](file://crates/qms-api/src/routes/interception.rs#L77-L116)
- [interception.rs:128-146](file://crates/qms-api/src/routes/interception.rs#L128-L146)

#### 示例

查询一个尚未登记的源系统：

```text
GET /api/v1/source-interception/WMS
Authorization: Bearer <租户管理员或 QA 令牌>
```

预期返回的核心语义为：

- `may_promise_blocked` 为 `false`。
- `blockers` 至少包含 `INTERCEPTION_CAPABILITY_UNDECLARED`。
- `entry` 为空值。

查询一个已登记的非原子源系统：

```text
GET /api/v1/source-interception/LIMS
Authorization: Bearer <租户管理员或 QA 令牌>
```

此时应返回：

- `may_promise_blocked` 为 `false`。
- `blockers` 包含 `INTERCEPTION_NOT_ATOMIC`。
- `entry` 中可能包含 `NOT_ATOMIC`、整改说明或 `onsite_fallback`。

查询一个已通过竞争测试的原子源系统：

```text
GET /api/v1/source-interception/WMS
Authorization: Bearer <租户管理员或 QA 令牌>
```

预期返回：

- `may_promise_blocked` 为 `true`。
- `blockers` 为空数组。
- `entry` 中包含 `ATOMIC` 和竞争测试参考。

**本节引用来源**
- [后端测试 source_interception.rs:108-116](file://crates/qms-api/tests/source_interception.rs#L108-L116)
- [内核单元测试 interception.rs:19-46](file://crates/qms-kernel/tests/interception.rs#L19-L46)
- [端到端测试 interception-promise.spec.ts:99-112](file://apps/web/e2e/interception-promise.spec.ts#L99-L112)

### PUT /api/v1/source-interception/{source_system}

#### 基本信息

| 项目 | 内容 |
|---|---|
| HTTP 方法 | `PUT` |
| URL | `/api/v1/source-interception/{source_system}` |
| 路径参数 | `source_system`：需要登记能力的源系统 |
| 请求体 | JSON 对象 |
| 认证要求 | 登录令牌、租户上下文 |
| 身份限制 | 必须为人类身份 |
| 授权动作 | 写记录 |
| 权限资源标识 | `SOURCE_INTERCEPTION` |
| 默认状态码 | `200` |

#### 请求体

| 字段 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `capability` | 字符串 | 是 | 必须为 `ATOMIC`、`NOT_ATOMIC`、`UNKNOWN` 之一 |
| `concurrency_test_ref` | 字符串或省略 | 条件 | 声明 `ATOMIC` 时必须填写非空白值才能承诺阻止发货 |
| `remediation` | 字符串或省略 | 条件 | 声明 `NOT_ATOMIC` 时可用于作为冻结背后的整改说明 |
| `onsite_fallback` | 对象或省略 | 条件 | `NOT_ATOMIC` 若无整改，则通常需提供现场兜底 |
| `onsite_fallback.owner_name` | 字符串 | 条件 | 现场兜底的执行人；不允许为空白 |
| `onsite_fallback.instruction` | 字符串 | 条件 | 现场操作步骤；不允许为空白 |
| `dry_run` | 布尔值或省略 | 否 | 若传入且为真，仅返回评估结果且不写库 |

`PUT` 的语义是“建立一条 `(tenant_id, source_system)` 唯一记录”；同一租户同源的重复写入会被 `ON CONFLICT` 覆盖为新值，并更新时间戳。

#### 示例

登记非原子能力并补充现场兜底：

```text
PUT /api/v1/source-interception/LIMS
Authorization: Bearer <QA 或租户管理员令牌>
Content-Type: application/json

{
  "capability": "NOT_ATOMIC",
  "onsite_fallback": {
    "owner_name": "仓储班长",
    "instruction": "冻结实物并逐托盘核对后回传照片"
  },
  "dry_run": false
}
```

登记原子能力并提交竞争测试参考：

```text
PUT /api/v1/source-interception/WMS
Authorization: Bearer <QA 或租户管理员令牌>
Content-Type: application/json

{
  "capability": "ATOMIC",
  "concurrency_test_ref": "RACE-WMS-2026-12-06",
  "dry_run": false
}
```

仅查看修改后果，不写库：

```text
PUT /api/v1/source-interception/LIMS
Authorization: Bearer <QA 或租户管理员令牌>
Content-Type: application/json

{
  "capability": "NOT_ATOMIC",
  "onsite_fallback": {
    "owner_name": "仓储班长",
    "instruction": "冻结实物并逐托盘核对后回传照片"
  },
  "dry_run": true
}
```

#### 成功响应

成功返回与 `GET` 相同的评估结构。差别在于：

- 普通写入成功后会写库、追加审计记录，并重新读取存储后的记录计算评估。
- `dry_run` 为 `true` 时，事务会被回滚，结果中包含 `"dry_run": true`。
- 审计条目为 `SOURCE_INTERCEPTION_SET`，其中包含源系统、能力、竞争测试参考、整改说明和现场兜底负责人。

#### 代理身份拒绝

如果请求主体不是人类身份，服务器会：

1. 返回 `403 Forbidden`。
2. 错误码为 `INTERCEPTION_HUMAN_ONLY`。
3. 记录一条安全审计条目。
4. 不更改拦截登记。

这是刻意设计：货源如何参与冻结与发运竞争属于需要人工负责的业务断言，不允许自动化代理自行声明。

**本节引用来源**
- [interception.rs:149-190](file://crates/qms-api/src/routes/interception.rs#L149-L190)
- [interception.rs:191-200](file://crates/qms-api/src/routes/interception.rs#L191-L200)
- [interception.rs:201-284](file://crates/qms-api/src/routes/interception.rs#L201-L284)
- [后端测试 source_interception.rs:329-360](file://crates/qms-api/tests/source_interception.rs#L329-L360)
- [端到端测试 interception-promise.spec.ts:114-160](file://apps/web/e2e/interception-promise.spec.ts#L114-L160)

### 状态码与错误码总览

| 场景 | 状态码 | 错误码 | 说明 |
|---|---:|---|---|
| 常规查询成功 | `200` | 无 | 返回当前拦截评估 |
| 常规写入成功 | `200` | 无 | 写入或覆盖记录后返回评估 |
| `dry_run` 成功 | `200` | 无 | 不包含 `dry_run: true` 以外的异常 |
| 能力不是合法值 | `422` | `INTERCEPTION_CAPABILITY_INVALID` | `capability` 不为三个合法枚举之一 |
| 登记时缺少源系统 | `422` | `INTERCEPTION_SOURCE_SYSTEM_REQUIRED` | 领域校验拒绝 |
| 现场兜底缺少负责人 | `422` | `INTERCEPTION_FALLBACK_OWNER_REQUIRED` | 名称不能为空 |
| 现场兜底缺少步骤 | `422` | `INTERCEPTION_FALLBACK_INSTRUCTION_REQUIRED` | 指令不能为空 |
| 非人类身份尝试登记 | `403` | `INTERCEPTION_HUMAN_ONLY` | 接口强制人类身份 |
| 下游或通用处理错误 | `422` 或其他 | 由全局错误策略决定 | 如事务失败或下游校验失败 |

需要注意的是，这个接口自身返回的错误主要是“输入无效”和“身份禁止”两类。更深层的拦截承诺决策，会通过 `blockers` 或下游 `INTERCEPTION_PROMISE_REFUSED` 表达；但 `blockers` 本身并不是 HTTP 错误码。

**本节引用来源**
- [interception.rs:149-200](file://crates/qms-api/src/routes/interception.rs#L149-L200)
- [interception.rs:201-284](file://crates/qms-api/src/routes/interception.rs#L201-L284)
- [kernel interception.rs:92-116](file://crates/qms-kernel/src/interception.rs#L92-L116)
- [后端测试 source_interception.rs:335-360](file://crates/qms-api/tests/source_interception.rs#L335-L360)

### 幂等性与并发安全

#### 幂等性

`PUT /api/v1/source-interception/{source_system}` 的主键为 `(tenant_id, source_system)`。重复写入不会产生多条记录，而会使用最新请求覆盖既有字段，并把 `set_at` 更新为当前时间。因此，同一租户对同一源系统连续调用该接口，在语义上是幂等的：

- 最终状态由最后一次成功请求决定。
- 不存在多租户或多实例写入导致的并发冲突记录。
- 每次写入都会记录一次 `SOURCE_INTERCEPTION_SET` 审计条目。
- `dry_run` 为 `true` 的事务始终被回滚，不产生副作用。

#### 并发安全

并发写入由数据库唯一约束保护。即使多个请求同时到达，最终只有一条 `(tenant_id, source_system)` 记录。API 层没有使用应用层锁，而是依赖 PostgreSQL 主键冲突和单条 SQL 更新。

但需要注意一个重要的并发边界：接口没有跨请求的事务快照来防止“A/B 两方同时改写不同字段的脏读现象”。也就是说，虽然最终只会有一条记录，但两次并发 PUT 之间谁覆盖谁取决于底层插入顺序。对于这类配置类接口，推荐以下实践：

1. 部署前准备脚本集中管理所有源的初始能力。
2. 正常发布后不再频繁改写，需要变更时统一走变更申请和审批流程。
3. 避免多个运维窗口同时对同一 `source_system` 做独立调整。
4. 变更前先用 `dry_run: true` 确认最终评估是否符合预期。
5. 变更后立即用 `GET` 验证 `may_promise_blocked`、`blockers` 和 `entry` 三项。
6. 如果发现不一致，以 `GET` 的实际存储为准，并以审计记录定位最后写入者。

**本节引用来源**
- [source_interception.sql:9-22](file://migrations/20261206000023_source_interception.sql#L9-L22)
- [interception.rs:225-246](file://crates/qms-api/src/routes/interception.rs#L225-L246)
- [interception.rs:247-284](file://crates/qms-api/src/routes/interception.rs#L247-L284)

### 架构与调用流程

#### 查询流程

```mermaid
sequenceDiagram
    participant Client as "调用方"
    participant Route as "interception.rs 查询端点"
    participant Tx as "租户事务"
    participant DB as "source_interception 表"
    participant Kernel as "assess_interception"

    Client->>Route: GET /api/v1/source-interception/{source_system}
    Route->>Route: 校验请求与权限
    Route->>Tx: 开启租户事务
    Tx->>DB: 按 tenant_id 和 source_system 查询
    DB-->>Tx: 原始行
    Tx-->>Route: 拦截记录或空值
    Route->>Kernel: assess_interception(source_system, entry)
    Kernel-->>Route: may_promise_blocked 与 blockers
    Route-->>Client: 200 OK 与评估结果
```

**图示来源**
- [interception.rs:100-116](file://crates/qms-api/src/routes/interception.rs#L100-L116)
- [interception.rs:128-146](file://crates/qms-api/src/routes/interception.rs#L128-L146)
- [kernel interception.rs:201-282](file://crates/qms-kernel/src/interception.rs#L201-L282)

#### 写入流程

```mermaid
sequenceDiagram
    participant Client as "调用方"
    participant Route as "interception.rs 写入端点"
    participant Kernel as "validate_interception"
    participant Tx as "租户事务"
    participant DB as "source_interception 表"

    Client->>Route: PUT 携带 capability 与可选字段
    Route->>Route: 校验主体是否为人
    Route->>Route: 校验写入权限
    Route->>Kernel: validate_interception(entry)
    Kernel-->>Route: 校验通过或输入错误
    Route->>Tx: begin_tenant
    alt dry_run
        Route->>Kernel: assess_interception
        Kernel-->>Route: 临时评估
        Route-->>Client: 200 OK，包含 dry_run
    else 正常写入
        Route->>Tx: INSERT ON CONFLICT UPDATE
        Tx->>DB: 写入或覆盖记录
        Route->>Tx: 追加审计条目
        Route->>Tx: 重新读取并评估
        Tx->>DB: 读取存储后的记录
        Tx-->>Route: 存储后的 SourceInterception
        Route-->>Client: 200 OK 与最终评估
    end
```

**图示来源**
- [interception.rs:149-200](file://crates/qms-api/src/routes/interception.rs#L149-L200)
- [interception.rs:201-284](file://crates/qms-api/src/routes/interception.rs#L201-L284)
- [kernel interception.rs:201-282](file://crates/qms-kernel/src/interception.rs#L201-L282)

### 常见问题与排障建议

#### 问题一：开启拦截后积压消息如何处理？

首先要纠正概念：当前 API 没有“暂停事件摄入”的直接开关。`NOT_ATOMIC` 不等于停止接收，而是表示平台不得为该源系统承诺阻止发货。

如果确实观察到队列积压，应按以下顺序排查：

1. 检查上游源系统是否仍在发送事件。
2. 检查下游消费者是否正常消费投递消息。
3. 检查该源系统是否登记为 `NOT_ATOMIC` 且没有任何整改或现场兜底。
4. 检查是否有阻塞该源系统发货承诺的 `blockers`。
5. 若需恢复发货承诺，改为 `ATOMIC` 并提供非空白竞争测试参考。
6. 若不能立刻原子拦截，应先登记 `onsite_fallback`，确保冻结背后有人负责。
7. 积压的消息应在恢复吞吐后按事件幂等性重放或逐步消化，而不应当依赖拦截接口“停住”它们。

#### 问题二：误停用或不正确登记拦截是否会导致重复发货？

接口本身不提供“关闭拦截”这一抽象语义，删除行为也不由本文档描述；现有实现通过 `ON CONFLICT UPDATE` 覆盖记录。因此：

- 将能力误改为 `UNKNOWN` 会使 `may_promise_blocked` 变为 `false`，但这不是安全停机。
- 最危险的情况是既不清除 `ATOMIC`，又删除竞争测试参考，使得能力变为不可承诺。
- 非原子源即便有现场兜底，也不能让平台承诺阻止发货。
- 不要将“降级为 UNKNOWN 或 NOT_ATOMIC”当作应急止血方案，除非已有明确的现场处理流程。

排障建议：

1. 立即对受影响源调用 `GET`，保存 `may_promise_blocked`、`blockers` 与 `entry`。
2. 检查是否存在 `INTERCONCURRENCY_TEST_MISSING`、`INTERCEPTION_NOT_ATOMIC` 或 `INTERCEPTION_CAPABILITY_UNKNOWN`。
3. 检查审计记录中 `SOURCE_INTERCEPTION_SET` 的最后写入者。
4. 如需修复，再次使用 `dry_run: true` 预演变更效果。
5. 确认 `blockers` 符合业务预期后再提交真实写入。
6. 针对已生效的冻结，检查是否需要现场核实库存或批号，而非仅仅相信平台承诺。

#### 问题三：为什么我能创建冻结，但不能承诺阻止发货？

因为 `may_promise_blocked` 只在以下条件满足时为真：

- 能力为 `ATOMIC`。
- 竞争测试参考非空。
- 不存在其他阻断原因。

其它情况仍允许下发冻结，只是不能承诺已经阻止发货。这一点由大量后端和 E2E 用例显式验证。

#### 问题四：为什么代理或连接器不能登记拦截能力？

因为该业务断言具有安全责任：源系统到底能否原子拦截与发运同时到达，必须由人承担责任。接口对非人类身份返回 `403 INTERCEPTION_HUMAN_ONLY`，并记录安全审计。

#### 问题五：如何快速判断拦截配置是否正确？

推荐检查清单：

| 检查项 | 期望值 |
|---|---|
| `source_system` | 与下游冻结命令的 `target_source_system` 一致 |
| `capability` | 与实际业务能力一致 |
| `blockers` | 与业务风险接受策略一致 |
| `may_promise_blocked` | 与是否真的希望承诺阻止发货一致 |
| `concurrency_test_ref` | `ATOMIC` 时应为非空白 |
| `remediation` | `NOT_ATOMIC` 且需要可追溯整改时使用 |
| `onsite_fallback.owner_name` | 非空白 |
| `onsite_fallback.instruction` | 非空白且可执行 |
| `established_at` | 反映最近一次人为登记时间 |

#### 问题六：回执是否可以替代拦截登记？

不可以。回执的作用是验证命令已在源侧执行，例如确认批次已进入 `HELD` 状态。但它不能创造 `shipment_block_promised` 承诺。仓库中的相关用例明确验证：即使回执状态为 `VERIFIED`，发货承诺仍为 `false`。

**本节引用来源**
- [后端测试 source_interception.rs:140-190](file://crates/qms-api/tests/source_interception.rs#L140-L190)
- [后端测试 source_interception.rs:201-393](file://crates/qms-api/tests/source_interception.rs#L201-L393)
- [端到端测试 interception-promise.spec.ts:114-267](file://apps/web/e2e/interception-promise.spec.ts#L114-L267)

### 结论

源系统拦截控制 API 的目标不是提供一个通用的事件暂停开关，而是让平台能够基于可靠的业务断言，决定是否能在出口方向上承诺“发货已被阻止”。它由两条端点组成：查询评估和人类专用的登记更新。

正确使用方式是：

1. 先用 `GET` 确认当前拦截能力和阻断原因。
2. 再决定是否能登记 `ATOMIC`；若可以，必须补充竞争测试参考。
3. 若只能登记 `NOT_ATOMIC`，应同时登记整改说明或具名现场兜底。
4. 始终通过 `dry_run` 预演最终评估。
5. 将 `may_promise_blocked`、`blockers` 和 `entry` 一起作为配置验收标准。
6. 不要把回执当作补齐承诺的依据。

这样既能避免把普通数据处理误认为是发货安全承诺，也能在真正的竞态风险面前留下可追溯的人为责任和处置依据。