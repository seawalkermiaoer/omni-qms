# 验收门禁与基线 API

<cite>
**本文引用的文件 **
- [acceptance.rs](file://crates/qms-kernel/src/acceptance.rs)
- [acceptance.rs](file://crates/qms-api/src/routes/acceptance.rs)
- [lib.rs](file://crates/qms-kernel/src/lib.rs)
- [gate.rs](file://crates/qms-kernel/src/gate.rs)
- [error.rs](file://crates/qms-api/src/error.rs)
- [20261205000011_acceptance_gates.sql](file://migrations/20261205000011_acceptance_gates.sql)
- [acceptance_gates.rs](file://crates/qms-api/tests/acceptance_gates.rs)
- [acceptance.rs](file://crates/qms-kernel/tests/acceptance.rs)
</cite>

## 目录

1. [引言](#引言)
2. [项目结构](#项目结构)
3. [核心概念与数据结构](#核心概念与数据结构)
4. [架构总览](#架构总览)
5. [详细端点说明](#详细端点说明)
6. [错误与状态码对照](#错误与状态码对照)
7. [依赖分析](#依赖分析)
8. [性能与一致性注意事项](#性能与一致性注意事项)
9. [故障排查指南](#故障排查指南)
10. [结论](#结论)

## 引言

验收门禁是 OMNI-QMS 中用于“用真实数据证明生产可用性”的最终发布控制层。系统在提交最终计划之前，必须依次通过五个固定门禁：

| 门禁代码 | 编号 | 主要责任 | 是否需要七项人工签批 |
|---|---:|---|---|
| `DATA_INGESTION` | 1 | 数据接入链路可验证 | 否 |
| `QUALITY_EXECUTION` | 2 | 质量执行结果可验证 | 否 |
| `BUSINESS_CLOSURE` | 3 | 业务闭环、缺陷与处置可关闭 | 否 |
| `SECURITY_CONTINUITY` | 4 | 安全与延续性策略可验证 | 否 |
| `GO_LIVE_SIGNOFF` | 5 | 技术证据不足以替代商业决策 | 是 |

每个门禁编号由内核中的 `GateId::number()` 固定，API 不应自行决定编号顺序。只有 `GO_LIVE_SIGNOFF` 需要七项签批：

| 签批项代码 | 含义 |
|---|---|
| `INTENDED_USE` | 预期用途 |
| `APPLICABLE_REGULATIONS` | 适用法规 |
| `VALIDATION_SCOPE` | 验证范围 |
| `OPERATING_SOP` | 运行标准作业程序 |
| `FAILURE_ESCALATION` | 故障升级 |
| `RETENTION_POLICY` | 保留策略 |
| `ACCEPTANCE_REPORT` | 验收报告 |

技术证据不能代替人工签批；高风险缺陷不能被商业豁免；失败的门禁只能在更晚轮次重新评审后关闭。

## 项目结构

验收门禁同时涉及应用层的 REST 路由、内核层的纯函数规则以及数据库迁移：

```mermaid
graph TB
    Client["客户端或自动化系统"] --> ApiRouter["/api/v1/acceptance/* 路由层"]
    ApiRouter --> Authorization["请求授权与会租户隔离"]
    Authorization --> AcceptanceRoutes["acceptance.rs 处理器"]
    AcceptanceRoutes --> Sqlx["SQLx PostgreSQL 查询"]
    Sqlx --> Tables["acceptance_* 表"]
    AcceptanceRoutes --> Kernel["qms_kernel::acceptance"]
    Kernel --> GateRules["evaluate_gate / waive_defect / claim_improvement"]
    AcceptanceRoutes --> Audit["append_audit 审计记录"]
    Audit --> Tables
```

**图表来源 **
- [acceptance.rs:1-40](file://crates/qms-api/src/routes/acceptance.rs#L1-L40)
- [acceptance.rs:600-750](file://crates/qms-api/src/routes/acceptance.rs#L600-L750)
- [20261205000011_acceptance_gates.sql:1-127](file://migrations/20261205000011_acceptance_gates.sql#L1-L127)

路由端点按对象类型进一步约束权限：

| 对象常量 | 访问动作 | 用途 |
|---|---|---|
| `ACCEPTANCE_GATE` | 读 / 关闭 | 全部门禁列表、门禁详情、关闭门禁 |
| `ACCEPTANCE_ROUND` | 写 | 记录验证回合 |
| `ACCEPTANCE_DEFECT` | 写 / 签名 | 缺陷解决、豁免及相应鉴权 |
| `ACCEPTANCE_SIGNOFF` | 签名 | 添加 go-live 签批 |
| `ACCEPTANCE_BASELINE` | 写 | 记录度量基线与改进声明 |

**章节来源**
- [acceptance.rs:41-56](file://crates/qms-api/src/routes/acceptance.rs#L41-L56)
- [acceptance.rs:760-900](file://crates/qms-api/src/routes/acceptance.rs#L760-L900)
- [20261205000011_acceptance_gates.sql:1-100](file://migrations/20261205000011_acceptance_gates.sql#L1-L100)

## 核心概念与数据结构

### 门禁枚举与编号

`GateId` 是唯一被 API 和数据库共同认可的验收门禁编码。其编号不是任意分配的文本，而是由实现固定：

| 枚举成员 | 字符串代码 | `number()` |
|---|---|---:|
| `DataIngestion` | `DATA_INGESTION` | 1 |
| `QualityExecution` | `QUALITY_EXECUTION` | 2 |
| `BusinessClosure` | `BUSINESS_CLOSURE` | 3 |
| `SecurityContinuity` | `SECURITY_CONTINUITY` | 4 |
| `GoLiveSignOff` | `GO_LIVE_SIGNOFF` | 5 |

API 通过 `GateId::parse` 解析传入字符串，并在失败时返回不可处理的实体错误。

**章节来源**
- [acceptance.rs:13-105](file://crates/qms-kernel/src/acceptance.rs#L13-L105)
- [acceptance.rs:57-70](file://crates/qms-api/src/routes/acceptance.rs#L57-L70)

### 证据、缺陷与门限判定

| 内核结构 | 职责 |
|---|---|
| `Evidence` | 一项实测证据，包含条目、期望值、实际值以及可选解释与责任人 |
| `Defect` | 一条发现的缺口缺陷，含缺陷标识、严重程度、描述、负责人及已解决、已豁免状态 |
| `GateRecord` | 单个门禁一次回合的运行时视图，由最新回合约、全部缺陷与当前签批组成 |
| `GateVerdict` | 由 `evaluate_gate` 从证据、缺陷和签批重新计算的评审结果 |
| `GateBlocker` | 评审不通过的原因，包括缺失信息、未解释差异、打开缺陷和高风险缺陷 |

评审结果不是客户端提交的信任值：`evaluate_gate` 每次都会基于存储的证据、缺陷和签批重新计算。失败的门禁永远不会被静默标记为通过。

**章节来源**
- [acceptance.rs:160-200](file://crates/qms-kernel/src/acceptance.rs#L160-L200)
- [acceptance.rs:200-320](file://crates/qms-kernel/tests/acceptance.rs#L200-L320)

### 评审结果与阻断字段

API 中的评审响应使用以下字段：

| JSON 字段 | 语义 |
|---|---|
| `gate` | 门禁代码 |
| `gate_number` | 人类可读的 1 至 5 编号 |
| `round` | 参与本次评审的最新回合号 |
| `passed` | 是否通过门禁评审 |
| `blockers` | 不通过的阻断项数组 |

阻断项始终包含 `code`；部分阻塞还会带上具体上下文：

| 阻断代码 | 可能包含的附加字段 |
|---|---|
| `ACCEPTANCE_VERSION_MISSING` | 无 |
| `ACCEPTANCE_ENVIRONMENT_MISSING` | 无 |
| `ACCEPTANCE_SAMPLE_MISSING` | 无 |
| `ACCEPTANCE_OWNER_MISSING` | 无 |
| `ACCEPTANCE_NO_EVIDENCE` | 无 |
| `ACCEPTANCE_EXPECTED_MISSING` | `item` |
| `ACCEPTANCE_ACTUAL_MISSING` | `item` |
| `ACCEPTANCE_DIFFERENCE_UNEXPLAINED` | `item` |
| `ACCEPTANCE_DEFECT_OPEN` | `defect_ref` |
| `ACCEPTANCE_HIGH_RISK_DEFECT_OPEN` | `defect_ref` |
| `ACCEPTANCE_SIGNOFF_MISSING` | `item` |
| `ACCEPTANCE_REVERIFICATION_REQUIRED` | `failed_round` |

`verdict.passed` 由内核函数从存储数据重新计算，因此历史回合不会因后续调用而被悄悄刷新为绿色。

**章节来源**
- [acceptance.rs:88-110](file://crates/qms-api/src/routes/acceptance.rs#L88-L110)
- [acceptance.rs:200-300](file://crates/qms-kernel/tests/acceptance.rs#L200-L300)

## 架构总览

下图展示了一次“记录验收回合”的典型端到端流程。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Router as "POST /acceptance/rounds"
    participant Tenant as "租户事务"
    participant Kernel as "evaluate_gate"
    participant DB as "acceptance_rounds"
    participant Audit as "审计日志"

    Client->>Router: "提交 gate、round、version、environment、sample、owner、evidence[] 与 defects[]"
    Router->>Router: "校验必填字段、重复缺陷与 round ≥ 1"
    Router->>Tenant: "开始 tenant_id 隔离事务"
    Router->>DB: "检查是否存在相同 gate + round_no"
    DB-->>Router: "存在则冲突"
    Router->>Kernel: "构造 GateRecord 并计算 verdict"
    Kernel-->>Router: "返回 passed 与 blockers"
    Router->>DB: "插入回合、证据、通过标志与评审摘要"
    Router->>Audit: "写入 ACCEPTANCE_ROUND_RECORDED"
    Audit-->>Client: "返回 201 与 round_json"
```

**图表来源 **
- [acceptance.rs:570-750](file://crates/qms-api/src/routes/acceptance.rs#L570-L750)
- [20261205000011_acceptance_gates.sql:10-27](file://migrations/20261205000011_acceptance_gates.sql#L10-L27)

另一个关键流程是门禁关闭与“更晚轮次再验证”。

```mermaid
flowchart TD
    Start(["调用 POST /acceptance/gates/{gate}/close"]) --> LoadState["加载最新回合、缺陷、签批与上次失败回合"]
    LoadState --> Evaluate["内核 evaluate_gate 重新计算评审"]
    Evaluate --> Passed{"评审通过？"}
    Passed -->|否| ReturnConflict["返回 409 与 blockers"]
    Passed -->|是| DryRun{"dry_run 请求？"}
    DryRun -->|是| ReturnDryRun["返回预测结果且不落库"]
    DryRun -->|否| InsertClosure["插入 acceptance_gate_closures"]
    InsertClosure --> Exists{"已关闭？"}
    Exists -->|是| ReturnAlreadyClosed["返回 409 网关已关闭"]
    Exists -->|否| WriteAudit["追加审计记录"]
    WriteAudit --> ReturnClosed["返回已关闭、closed_round、actor 与时间"]
```

**图表来源 **
- [acceptance.rs:1020-1140](file://crates/qms-api/src/routes/acceptance.rs#L1020-L1140)
- [20261205000011_acceptance_gates.sql:70-86](file://migrations/20261205000011_acceptance_gates.sql#L70-L86)

## 详细端点说明

所有端点前缀为 `/api/v1/acceptance`。本文列出的是语义路径；完整 URL 以测试与路由注册为准。

### POST `/api/v1/acceptance/rounds`

#### 功能

记录某个门禁的一次验收回合，同时上报证据、缺陷与负责人。该操作具有幂等预检：同一租户下同一门禁的同一个 `round` 不得重复插入。

#### 入参字段

| 字段 | 类型 | 必填 | 约束 |
|---|---|---:|---|
| `gate` | 字符串 | 是 | 必须是五大门禁之一 |
| `round` | 整数 | 是 | 至少为 1 |
| `version` | 字符串 | 是 | 不得为空 |
| `environment` | 字符串 | 是 | 不得为空 |
| `sample` | 字符串 | 是 | 不得为空 |
| `owner` | 字符串 | 是 | 不得为空 |
| `evidence` | 数组 | 否 | 每项须符合 `Evidence` 结构 |
| `defects` | 数组 | 否 | 每项须符合 `Defect` 结构，缺陷引用不得为空且本回合内不得重复 |
| `dry_run` | 布尔 | 否 | 预览结果，不改变持久化状态 |

#### `Evidence` 条目结构

| 字段 | 类型 | 说明 |
|---|---|---|
| `item` | 字符串 | 被测条目，例如批次名称或指标名 |
| `expected` | 字符串 | 期望值 |
| `actual` | 字符串 | 实测值 |
| `explanation` | 字符串 | 可选；实际值与期望值不一致时必须提供 |
| `owner` | 字符串 | 可选；缺少时无法解释差异的门禁也不会通过 |

#### `Defect` 条目结构

| 字段 | 类型 | 说明 |
|---|---|---|
| `id` | 字符串 | 缺陷引用，唯一且非空 |
| `severity` | 字符串 | `LOW`、`MEDIUM` 或 `HIGH` |
| `description` | 字符串 | 缺陷描述 |
| `owner` | 字符串 | 缺陷负责人 |

服务端会强制将本次上报的缺陷视为“未解决、未豁免”，再由评审规则决定是否阻断门禁。

#### 评审结果语义

- `verdict.passed` 由后端从证据重新计算，不是客户端信任值。
- 曾失败的门禁只有在严格更晚的回合通过评审后才能关闭。
- 高风险缺陷不能通过商业豁免消除。
- 同一流水线上再次上报同一缺陷引用，会覆盖旧描述并重新打开缺陷及其历史豁免。

#### 成功响应

响应主体即回合序列化结果，包含 `id`、`gate`、`gate_number`、`round`、`version`、`environment`、`sample`、`owner`、`evidence`、`passed`、`blockers`、`recorded_by_actor_id` 与 `created_at`。

curl 示例：

```bash
curl -X POST 'https://example.com/api/v1/acceptance/rounds' \
  -H 'Authorization: Bearer <token>' \
  -H 'Content-Type: application/json' \
  --header 'Idempotency-Key: <唯一键>' \
  --data '{
    "gate": "DATA_INGESTION",
    "round": 1,
    "version": "1.0.0",
    "environment": "tenant-a pilot",
    "sample": "batch 2026-11-01",
    "owner": "qa-owner-1",
    "evidence": [
      {"item": "真实批次全链路", "expected": "100%", "actual": "100%"}
    ],
    "defects": [
      {"id": "D-1", "severity": "MEDIUM", "description": "二号仓同步延迟", "owner": "source-owner-1"}
    ]
  }'
```

curl dry run 示例：

```bash
curl -X POST 'https://example.com/api/v1/acceptance/rounds' \
  -H 'Authorization: Bearer <token>' \
  -H 'Content-Type: application/json' \
  --header 'Idempotency-Key: <dry-run-key>' \
  --data '{
    "gate": "QUALITY_EXECUTION",
    "round": 1,
    "version": "1.0.0",
    "environment": "tenant-a pilot",
    "sample": "batch 2026-11-01",
    "owner": "qa-owner-1",
    "evidence": [],
    "dry_run": true
  }'
```

curl 错误示例：已知门禁不存在时返回 422，`ACCEPTANCE_GATE_UNKNOWN`。

curl 错误示例：`round` 小于 1 时返回 422，`ACCEPTANCE_ROUND_INVALID`。

curl 冲突示例：同一租户同门同一回合已存在时返回 409，`ACCEPTANCE_ROUND_EXISTS`。

**章节来源**
- [acceptance.rs:570-750](file://crates/qms-api/src/routes/acceptance.rs#L570-L750)
- [acceptance_gates.rs:20-70](file://crates/qms-api/tests/acceptance_gates.rs#L20-L70)

### POST `/api/v1/acceptance/baselines`

#### 功能

记录一个度量基线，并评估是否允许提出“改进声明”。

#### 入参字段

| 字段 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `metric_name` | 字符串 | 是 | 度量名称，需非空 |
| `numerator` | 数值 | 否 | 分子 |
| `denominator` | 数值 | 否 | 分母 |
| `observation_days` | 整数 | 否 | 观测天数 |
| `baseline_rate` | 数值 | 否 | 基准比率 |
| `dry_run` | 布尔 | 否 | 预览改进声明规则 |

#### 关联与语义

基线以租户为单位记录，同一 `metric_name` 在相同时会被更新，并把测量时间与记录人刷新到最新版本。因此“基线”在语义上更接近最近一次记录的基准快照，而历史对比仍可通过审计链和增量更新推断。

响应中与基线直接相关的重点字段如下：

| 字段 | 含义 |
|---|---|
| `id` | 本次落库的基线记录标识 |
| `metric_name` | 度量名称 |
| `numerator` | 分子 |
| `denominator` | 分母 |
| `observation_days` | 观测周期 |
| `baseline_rate` | 基准比率 |
| `measured_at` | 最后测量时间 |
| `recorded_by_actor_id` | 记录人 |
| `improvement_claim_permitted` | 当前值是否允许提出改进声明 |
| `claim_blocker` | 不允许声明时的阻断原因 |
| `claim` | 允许的改进声明，包含当前比率、基准比率和差额 |
| `base_line_id` | 基线逻辑标识 |
| `reference_round` | 与之关联的参考回合 |

当前 `record_baseline` 实现了指标、分子、分母、观测天数和基准比率的写入，以及改进声明的 `permit / blocker / claim` 三元输出；对外暴露的 base_line_id 与 reference_round 由基线领域模型与上层消费方共同定义。若调用方需要根据某个门禁轮次引用基线，应在请求中携带 reference_round，由服务端契约或消费侧约定进行关联解释。

curl 示例：

```bash
curl -X POST 'https://example.com/api/v1/acceptance/baselines' \
  -H 'Authorization: Bearer <token>' \
  -H 'Content-Type: application/json' \
  --header 'Idempotency-Key: <key>' \
  --data '{
    "metric_name": "ingestion_success_ratio",
    "numerator": 9998,
    "denominator": 10000,
    "observation_days": 7,
    "baseline_rate": 0.9997
  }'
```

curl 错误示例：`metric_name` 为空时返回 422，`ACCEPTANCE_METRIC_NAME_REQUIRED`。

curl 冲突语义：同一租户下同名度量更新时不会产生新增冲突；底层采用 `ON CONFLICT ... DO UPDATE`。

**章节来源**
- [acceptance.rs:1140-1183](file://crates/qms-api/src/routes/acceptance.rs#L1140-L1183)
- [20261205000011_acceptance_gates.sql:88-102](file://migrations/20261205000011_acceptance_gates.sql#L88-L102)

### GET `/api/v1/acceptance/gates`

#### 功能

列举全部五个门禁的当前宏观状态，并回答生产发行是否被允许。

#### 响应字段

| 字段 | 说明 |
|---|---|
| `items[]` | 每个门禁的状态项 |
| `production_release_permitted` | 仅当全部门禁均已关闭时为真 |

`items[]` 中每一项包含：

| 字段 | 说明 |
|---|---|
| `gate` | 门禁代码 |
| `gate_number` | 门禁编号 1 至 5 |
| `closed` | 是否已关闭 |
| `closed_round` | 关闭对应的回合号 |
| `latest_round` | 最新一轮的回合快照 |
| `passed` | 内核重新计算的评审结果 |
| `blockers` | 阻断项数组 |
| `open_defects` | 未解决的缺陷数量 |
| `sign_off` | 已完成的签批项代码列表 |
| `required_sign_off` | 该门禁要求的签批项列表 |

curl 示例：

```bash
curl -X GET 'https://example.com/api/v1/acceptance/gates' \
  -H 'Authorization: Bearer <token>'
```

curl 错误示例：未通过认证或没有读取 `ACCEPTANCE_GATE` 的权限时，返回 401 或 403。

**章节来源**
- [acceptance.rs:750-830](file://crates/qms-api/src/routes/acceptance.rs#L750-L830)

### GET `/api/v1/acceptance/gates/{gate}`

#### 功能

获取单个门禁的完整评审视图，包括回合历史、当前评审、缺陷集合、签批与上次失败回合。

#### 路径参数

| 参数 | 说明 |
|---|---|
| `gate` | `DATA_INGESTION`、`QUALITY_EXECUTION`、`BUSINESS_CLOSURE`、`SECURITY_CONTINUITY` 或 `GO_LIVE_SIGNOFF` |

#### 响应字段

| 字段 | 说明 |
|---|---|
| `gate` | 门禁代码 |
| `gate_number` | 门禁编号 |
| `closed` | 是否已关闭 |
| `closed_round` | 关闭回合号 |
| `closed_by_actor_id` | 关闭者 |
| `closed_at` | 关闭时间 |
| `latest_round` | 最新回合快照 |
| `verdict` | 内核评审结果 |
| `rounds[]` | 回合历史，按轮次升序排列 |
| `defects[]` | 该门禁下的全部缺陷 |
| `sign_off` | 已完成签批项 |
| `required_sign_off` | 必需签批项，仅 `GO_LIVE_SIGNOFF` 返回七个 |
| `last_failed_round` | 上次失败的回合号 |

如果门禁从未记录过回合，`latest_round` 为空，`verdict.passed` 为假，并由缺失版本、环境、样品、负责人或缺少证据等阻断项说明原因。

curl 示例：

```bash
curl -X GET 'https://example.com/api/v1/acceptance/gates/DATA_INGESTION' \
  -H 'Authorization: Bearer <token>'
```

curl 未知门禁示例：

```bash
curl -X GET 'https://example.com/api/v1/acceptance/gates/UNKNOWN_GATE' \
  -H 'Authorization: Bearer <token>'
```

#### 常见报错

| 情形 | 状态码 | 错误码 |
|---|---:|---|
| 门禁字符串不在五个允许值中 | 422 | `ACCEPTANCE_GATE_UNKNOWN` |
| 记录不存在 | 404 | `NOT_FOUND` |
| 其他数据库异常 | 500 | `DATABASE_ERROR` |

**章节来源**
- [acceptance.rs:830-880](file://crates/qms-api/src/routes/acceptance.rs#L830-L880)
- [error.rs:1-121](file://crates/qms-api/src/error.rs#L1-L121)

### POST `/api/v1/acceptance/gates/{gate}/close`

#### 功能

正式关闭门禁。关闭必须满足以下条件：

1. 当前内核评审已通过；
2. 关闭对应最新通过轮次；
3. 该门禁此前未被关闭；
4. 对 `GO_LIVE_SIGNOFF`，还需集齐七个签批项。

该操作具备幂等保护。一旦成功插入关闭记录，再次调用将返回“门禁已关闭”。同时，所有变更都追加到审计表中，不支持就地删除或回滚业务结果。

#### 入参

| 字段 | 类型 | 必填 | 说明 |
|---|---:|---|---|
| `dry_run` | 布尔 | 否 | 仅返回预测结果 |
| 其它字段 | — | — | 关闭端点本身不消费正文内容 |

#### 成功响应

| 字段 | 说明 |
|---|---|
| `gate` | 门禁代码 |
| `gate_number` | 门禁编号 |
| `closed` | `true` |
| `closed_round` | 关闭所属回合号 |
| `closed_by_actor_id` | 关闭者标识 |
| `closed_at` | 关闭时间 |

curl 示例：

```bash
curl -X POST 'https://example.com/api/v1/acceptance/gates/DATA_INGESTION/close' \
  -H 'Authorization: Bearer <token>' \
  -H 'Content-Type: application/json' \
  --header 'Idempotency-Key: <key>' \
  --data '{"dry_run": false}'
```

curl 评审未通过示例：

```bash
curl -X POST 'https://example.com/api/v1/acceptance/gates/QUALITY_EXECUTION/close' \
  -H 'Authorization: Bearer <token>' \
  -H 'Content-Type: application/json' \
  --data '{}'
```

curl 已关闭示例：

```bash
curl -X POST 'https://example.com/api/v1/acceptance/gates/BUSINESS_CLOSURE/close' \
  -H 'Authorization: Bearer <token>' \
  -H 'Content-Type: application/json' \
  --header 'Idempotency-Key: <key>' \
  --data '{}'
```

**章节来源**
- [acceptance.rs:1020-1140](file://crates/qms-api/src/routes/acceptance.rs#L1020-L1140)
- [acceptance_gates.rs:40-50](file://crates/qms-api/tests/acceptance_gates.rs#L40-L50)

### POST `/api/v1/acceptance/gates/{gate}/sign-off`

#### 功能

向指定门禁添加一条批准声明。当前实现仅在 `GO_LIVE_SIGNOFF` 允许签批项；其他门禁返回不可处理错误。

#### 入参

| 字段 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `item` | 字符串 | 是 | 七项签批代码之一 |
| `statement` | 字符串 | 是 | 批准的书面陈述，不得为空 |
| `dry_run` | 布尔 | 否 | 按需支持预览 |

#### 签批项合法性

`SignOffItem::parse` 只接受以下七个代码：

- `INTENDED_USE`
- `APPLICABLE_REGULATIONS`
- `VALIDATION_SCOPE`
- `OPERATING_SOP`
- `FAILURE_ESCALATION`
- `RETENTION_POLICY`
- `ACCEPTANCE_REPORT`

未识别的代码返回 `ACCEPTANCE_SIGNOFF_ITEM_UNKNOWN`；空白声明返回 `ACCEPTANCE_SIGNOFF_STATEMENT_REQUIRED`；非 go-live 门禁返回 `ACCEPTANCE_SIGNOFF_NOT_APPLICABLE`。

#### 幂等语义

系统使用 `(tenant_id, gate, item)` 唯一索引保护同一租户下同一门同一个签批项只能有一条生效记录。重复提交返回 409 与 `ACCEPTANCE_SIGNOFF_EXISTS`。

若要“移除”某项批准，调用方应通过新的治理流程提交撤销记录；当前路由只做新增插入，并未实现就地清空已有签批项。

curl 示例：

```bash
curl -X POST 'https://example.com/api/v1/acceptance/gates/GO_LIVE_SIGNOFF/sign-off' \
  -H 'Authorization: Bearer <token>' \
  -H 'Content-Type: application/json' \
  --header 'Idempotency-Key: <key>' \
  --data '{
    "item": "ACCEPTANCE_REPORT",
    "statement": "验收范围、缺陷闭环与保留策略已由验收负责人复核"
  }'
```

curl 非 go-live 门禁示例：

```bash
curl -X POST 'https://example.com/api/v1/acceptance/gates/DATA_INGESTION/sign-off' \
  -H 'Authorization: Bearer <token>' \
  -H 'Content-Type: application/json' \
  --data '{
    "item": "ACCEPTANCE_REPORT",
    "statement": "此项不适用于数据接入门禁"
  }'
```

curl 重复提交示例：

```bash
curl -X POST 'https://example.com/api/v1/acceptance/gates/GO_LIVE_SIGNOFF/sign-off' \
  -H 'Authorization: Bearer <token>' \
  -H 'Content-Type: application/json' \
  --header 'Idempotency-Key: <key>' \
  --data '{
    "item": "ACCEPTANCE_REPORT",
    "statement": "重复申请"
  }'
```

**章节来源**
- [acceptance.rs:910-1020](file://crates/qms-api/src/routes/acceptance.rs#L910-L1020)
- [acceptance.rs:80-140](file://crates/qms-kernel/src/acceptance.rs#L80-L140)

### POST `/api/v1/acceptance/gates/{gate}/defects/{defect_ref}/resolve`

#### 功能

把门禁下的指定缺陷标记为“已解决”。该操作不可逆：一旦设置 `resolved_at` 与 `resolved_by_actor_id`，后续的解决调用将返回冲突。

#### 路径参数

| 参数 | 说明 |
|---|---|
| `gate` | 门禁代码 |
| `defect_ref` | 缺陷引用 |

#### 行为

- 查找失败返回 404。
- 已解决的缺陷返回 409。
- 成功后写入 `resolved_at = now()` 与 `resolved_by_actor_id`。
- 记录审计事件 `ACCEPTANCE_DEFECT_RESOLVED`。

需要强调的是：**缺陷已解决不等于门禁已通过**。如果上一次失败回合仍存在，门禁仍需一个更晚的回合完成重新验证。

curl 示例：

```bash
curl -X POST 'https://example.com/api/v1/acceptance/gates/DATA_INGESTION/defects/D-1/resolve' \
  -H 'Authorization: Bearer <token>' \
  -H 'Content-Type: application/json' \
  --header 'Idempotency-Key: <key>' \
  --data '{}'
```

curl 已解决示例：

```bash
curl -X POST 'https://example.com/api/v1/acceptance/gates/DATA_INGESTION/defects/D-1/resolve' \
  -H 'Authorization: Bearer <token>' \
  -H 'Content-Type: application/json' \
  --header 'Idempotency-Key: <key>' \
  --data '{}'
```

**章节来源**
- [acceptance.rs:660-750](file://crates/qms-api/src/routes/acceptance.rs#L660-L750)

### POST `/api/v1/acceptance/gates/{gate}/defects/{defect_ref}/waive`

#### 功能

对未解决缺陷发起商业豁免。豁免需要理由和审批人，且高风险缺陷被明确拒绝。

#### 入参

| 字段 | 类型 | 必填 | 说明 |
|---|---|---:|---|
| `reason` | 字符串 | 是 | 豁免理由，不得为空 |
| `approver` | 字符串 | 是 | 审批人 |
| `dry_run` | 布尔 | 否 | 按需预览 |

#### 规则

- `HIGH` 级别缺陷永久不可豁免。
- 未填写理由返回 `ACCEPTANCE_WAIVER_REASON_REQUIRED`。
- 未填写审批人返回 `ACCEPTANCE_WAIVER_APPROVER_REQUIRED`。
- 已解决缺陷不接受豁免，返回 `ACCEPTANCE_DEFECT_ALREADY_RESOLVED`。
- 成功后写入 `waived_at`、`waiver_reason` 与 `waiver_approver`。
- 审计事件为 `ACCEPTANCE_DEFECT_WAIVED`。

curl 低风险缺陷豁免示例：

```bash
curl -X POST 'https://example.com/api/v1/acceptance/gases/SECURITY_CONTINUITY/defects/D-2/waive' \
  -H 'Authorization: Bearer <token>' \
  -H 'Content-Type: application/json' \
  --header 'Idempotency-Key: <key>' \
  --data '{
    "reason": "客户接受较低影响",
    "approver": "commercial-1"
  }'
```

curl 高风险豁免拒绝示例：

```bash
curl -X POST 'https://example.com/api/v1/acceptance/gates/SECURITY_CONTINUITY/defects/D-9/waive' \
  -H 'Authorization: Bearer <token>' \
  -H 'Content-Type: application/json' \
  --header 'Idempotency-Key: <key>' \
  --data '{
    "reason": "商业接受",
    "approver": "commercial-1"
  }'
```

**章节来源**
- [acceptance.rs:750-910](file://crates/qms-api/src/routes/acceptance.rs#L750-L910)
- [acceptance.rs:260-320](file://crates/qms-kernel/tests/acceptance.rs#L260-L320)

## 错误与状态码对照

| 场景 | 状态码 | 错误码 | 常见位置 |
|---|---:|---|---|
| 门禁字符串不属于五个真实门禁 | 422 | `ACCEPTANCE_GATE_UNKNOWN` | 所有使用 `parse_gate` 的路径 |
| 轮次编号小于 1 | 422 | `ACCEPTANCE_ROUND_INVALID` | 记录回合端点 |
| 同一租户同一门同一回合重复 | 409 | `ACCEPTANCE_ROUND_EXISTS` | 记录回合端点 |
| 同一租户门同项签批重复 | 409 | `ACCEPTANCE_SIGNOFF_EXISTS` | 签批端点 |
| 门禁尚未通过，不能关闭 | 409 | `ACCEPTANCE_GATE_NOT_PASSED` | 关闭门 Endpoint |
| 门禁已经关闭 | 409 | `ACCEPTANCE_GATE_ALREADY_CLOSED` | 关闭门 Endpoint |
| 缺陷不存在 | 404 | `ACCEPTANCE_DEFECT_NOT_FOUND` | 解决缺陷、豁免缺陷 |
| 缺陷已经解决 | 409 | `ACCEPTANCE_DEFECT_ALREADY_RESOLVED` | 解决缺陷、豁免缺陷 |
| 非 go-live 门禁使用签批 | 422 | `ACCEPTANCE_SIGNOFF_NOT_APPLICABLE` | sign-off 端点 |
| 未知签批项 | 422 | `ACCEPTANCE_SIGNOFF_ITEM_UNKNOWN` | sign-off 端点 |
| 缺少签批陈述 | 422 | `ACCEPTANCE_SIGNOFF_STATEMENT_REQUIRED` | sign-off 端点 |
| 高频缺陷被商业豁免 | 422 | `ACCEPTANCE_HIGH_RISK_NOT_WAIVABLE` | 豁免缺陷端点 |
| 豁免缺少理由 | 422 | `ACCEPTANCE_WAIVER_REASON_REQUIRED` | 豁免缺陷端点 |
| 豁免缺少审批人 | 422 | `ACCEPTANCE_WAIVER_APPROVER_REQUIRED` | 豁免缺陷端点 |
| 未认证或权限不足 | 401 或 403 | 由授权中间件决定 | 所有端点 |
| 数据库约束异常 | 500 | `DATABASE_ERROR` | sqlx 错误转换 |
| 内部序列或内部规则失败 | 500 | `INTERNAL_ERROR` | 内核与序列化分支 |

整体错误响应采用统一信封：

| 字段 | 说明 |
|---|---|
| `code` | 领域错误码 |
| `message` | 面向调用方的简要消息 |
| `details` | 详细信息；未显式设置时为空 |
| `request_id` | 外层注入的请求追踪标识 |

对于 SQLx 错误，系统会区分“记录不存在”、数据库特定错误以及其他数据库问题，把 SQLSTATE 和约束名放入 details，从而便于快速定位约束失效。

curl 通用错误示例：

```bash
curl -i -X GET 'https://example.com/api/v1/acceptance/gates/UNKNOWN_GATE' \
  -H 'Authorization: Bearer <token>'
```

curl 数据库异常示例：

```bash
curl -i -X POST 'https://example.com/api/v1/acceptance/rounds' \
  -H 'Authorization: Bearer <token>' \
  -H 'Content-Type: application/json' \
  --data '{}'
```

**章节来源**
- [error.rs:1-121](file://crates/qms-api/src/error.rs#L1-L121)
- [acceptance.rs:57-70](file://crates/qms-api/src/routes/acceptance.rs#L57-L70)
- [acceptance.rs:750-910](file://crates/qms-api/src/routes/acceptance.rs#L750-L910)

## 依赖分析

验收门禁的数据流分为三条并行但相互衔接的路径：数据库行、内核领域对象和 JSON 序列化。

```mermaid
graph LR
    PgRow["PgRow"] --> RoundRow["RoundRow"]
    PgRow --> DefectRow["DefectRow"]
    PgRow --> SignoffRow["sign-off 字符串行"]

    RoundRow --> RoundJson["round_json"]
    DefectRow --> DefectJson["defect_json"]
    SignoffRow --> SignOffItems["SignOffItem"]

    Evidence["Evidence[]"] --> GateRecord["GateRecord"]
    DefectRow --> KernelDefect["Defect"]
    SignOffItems --> GateRecord
    GateRecord --> Verdict["GateVerdict"]

    Verdict --> VerdictJson["verdict_json"]
```

**图表来源 **
- [acceptance.rs:110-170](file://crates/qms-api/src/routes/acceptance.rs#L110-L170)
- [acceptance.rs:200-340](file://crates/qms-api/src/routes/acceptance.rs#L200-L340)
- [acceptance.rs:570-750](file://crates/qms-api/src/routes/acceptance.rs#L570-L750)

`round_from_row` 把数据库列映射为领域结构体；随后 `round_json` 再转换为面向客户端的 JSON。评审相关的数据经过 `evaluate_gate` 后，通过 `verdict_json` 输出评审结果。缺陷行同样经历 `kernel_defect` 和 `defect_json` 两次映射，从而保证存储的原始行与对外视图分离。

### 内核调用关系

```mermaid
classDiagram
    class GateId {
        +all()
        +as_str()
        +parse()
        +number()
        +required_sign_off()
    }

    class SignOffItem {
        +all()
        +as_str()
        +parse()
    }

    class Evidence {
        +string item
        +string expected
        +string actual
        +string explanation
        +string owner
    }

    class Defect {
        +string id
        +DefectSeverity severity
        +string description
        +string owner
        +bool resolved
        +bool waived
    }

    class GateRecord {
        +GateId gate
        +string version
        +string environment
        +string sample
        +string owner
        +int64 round
        +Evidence[] evidence
        +Defect[] defects
        +SignOffItem[] sign_off
    }

    class GateVerdict {
        +GateId gate
        +int64 round
        +bool passed
        +GateBlocker[] blockers
    }

    GateId --> SignOffItem : "required_sign_off"
    GateRecord --> Evidence : "包含"
    GateRecord --> Defect : "包含"
    GateRecord --> SignOffItem : "包含"
    GateVerdict --> GateId : "属于"
```

**图表来源 **
- [acceptance.rs:13-160](file://crates/qms-kernel/src/acceptance.rs#L13-L160)
- [acceptance.rs:160-200](file://crates/qms-kernel/src/acceptance.rs#L160-L200)

API 层通过 `GateId::all()` 驱动全部门禁枚举，并通过 `GateId::number()` 生成稳定的编号。鉴权则复用通用门禁框架，但验收对象的权限常量集中在 `acceptance.rs` 中，避免控制器直接耦合低层身份矩阵。

**章节来源**
- [acceptance.rs:13-105](file://crates/qms-kernel/src/acceptance.rs#L13-L105)
- [acceptance.rs:1-45](file://crates/qms-kernel/src/lib.rs#L1-L45)
- [acceptance.rs:57-110](file://crates/qms-api/src/routes/acceptance.rs#L57-L110)

## 性能与一致性注意事项

| 关注点 | 行为 |
|---|---|
| 租户隔离 | 所有验收表均启用行级安全策略，查询条件限定 `tenant_id = qms_current_tenant()` |
| 记录人 | 回合和基线使用 `recorded_by_actor_id`，缺陷使用 `created_by_actor_id` |
| 审计时间戳 | 主表默认使用 `created_at`，签批和关闭记录分别维护各自的批准时间和关闭时间 |
| 幂等 | 回合禁止同一租户+门+轮次重复插入；关闭与签批通过唯一索引防止二次生效 |
| 重试友好 | 冲突错误带有稳定 domain code，客户端可根据业务规则退避重试 |
| 只追加语义 | 关闭与审计都是追加插入，业务上不可就地删除 |
| 批量读取 | 门禁列表端点在一个事务内扫描全部五个门禁，避免跨请求时序不一致 |

验收表设计采用轻量 JSON 存储证据与评审摘要，以减少复杂外键带来的写入成本。代价是证据与评审摘要的正确性必须由内核函数和服务端校验负责，而不是完全交给数据库约束。

**章节来源**
- [20261205000011_acceptance_gates.sql:10-127](file://migrations/20261205000011_acceptance_gates.sql#L10-L127)
- [acceptance.rs:200-340](file://crates/qms-api/src/routes/acceptance.rs#L200-L340)

## 故障排查指南

### 未知门禁

当 `gates/{gate}` 或 `/rounds` 出现 `ACCEPTANCE_GATE_UNKNOWN` 时，先核对 `gate` 是否为五值之一，再检查大小写与空格。端口解析函数会先去除首尾空白，但非字典项仍会被拒绝。

### 门禁无法关闭

关闭返回 `ACCEPTANCE_GATE_NOT_PASSED` 时，应从 `details.blockers` 中找出具体阻断原因。常见组合是：

1. 仍有打开缺陷；
2. 上次失败回合仍存在；
3. `GO_LIVE_SIGNOFF` 缺少某项签批。

修复路径为：先解决或正确豁免缺陷，再提交一个更晚回合重新评审，最后再次尝试关闭。

### 高风险缺陷豁免被拒

`ACCEPTANCE_HIGH_RISK_NOT_WAIVABLE` 表示该缺陷等级达到 `HIGH`，系统不允许将其从门禁阻断中移除。这不是请求格式问题，而是安全边界。

### 已解决缺陷不可再解决

`ACCEPTANCE_DEFECT_ALREADY_RESOLVED` 表明该缺陷引用已经有 `resolved_at`。这类操作是一次写入，不再接受后续解决调用。

### 非 go-live 门禁的签批请求

`ACCEPTANCE_SIGNOFF_NOT_APPLICABLE` 说明调用方误将 `INTENDED_USE`、`ACCEPTANCE_REPORT` 等七项代码提交给了数据接入、质量执行、业务闭环或连续性门禁。签批只应用于 `GO_LIVE_SIGNOFF`。

### 审计与数据一致性

任何写入都应在事务中完成，并附带 `append_audit` 审计参数。如果客户端收到 `CONFLICT` 但不确定落库结果，应先查询：

- `acceptance_rounds` 的回合记录；
- `acceptance_defects` 的缺陷状态；
- `acceptance_sign_offs` 的签批项；
- `acceptance_gate_closures` 的关闭记录；
- 审计通道中的对应事件。

**章节来源**
- [error.rs:60-121](file://crates/qms-api/src/error.rs#L60-L121)
- [acceptance.rs:750-1020](file://crates/qms-api/src/routes/acceptance.rs#L750-L1020)
- [acceptance_gates.rs:90-200](file://crates/qms-api/tests/acceptance_gates.rs#L90-L200)

## 结论

验收门禁 API 把“真实数据验收”拆成可审计、可幂等、可重试的六个接口：记录回合、记录基线、查看全部门禁、查看单个门禁、关闭门禁、管理缺陷和 go-live 签批。系统设计的关键取舍有三项：

1. 评审结果必须由证据、缺陷与签批在内核中重新计算，客户端不得提交可信 `passed`。
2. 高风险缺陷和商业豁免之间存在硬性边界，`HIGH` 缺陷永不被商业豁免。
3. 失败门禁的关闭必须等待更晚的轮次完成重新验证，并且 `GO_LIVE_SIGNOFF` 的人工签批不能被技术证据替代。

在实际集成中，建议优先通过 `GET /acceptance/gates` 观察全局准入状态，再用 `GET /acceptance/gates/{gate}` 分析阻断原因，最后按“记录回合 → 解决缺陷或豁免 → 更晚轮次再验证 → 关闭门禁”的顺序推进。对于 go-live，应先确保七个必需签批全部到位，再尝试关闭第 5 号门禁。