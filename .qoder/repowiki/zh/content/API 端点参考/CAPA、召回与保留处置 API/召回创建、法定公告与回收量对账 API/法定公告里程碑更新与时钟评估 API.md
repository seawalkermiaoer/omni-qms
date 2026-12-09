# 法定公告里程碑更新与时钟评估 API

<cite>
**本文引用的文件**
- [quality.rs](file://crates/qms-api/src/routes/quality.rs)
- [recall_clocks.rs](file://crates/qms-kernel/src/recall_clocks.rs)
- [recall_statutory.rs（API 测试）](file://crates/qms-api/tests/recall_statutory.rs)
- [recall_clocks.rs（内核测试）](file://crates/qms-kernel/tests/recall_clocks.rs)
- [20261205000006_recall_statutory.sql](file://migrations/20261205000006_recall_statutory.sql)
- [recall-statutory.spec.ts](file://apps/web/e2e/recall-statutory.spec.ts)
</cite>

## 目录
1. [简介](#简介)
2. [项目结构](#项目结构)
3. [核心组件](#核心组件)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细组件分析)
6. [依赖关系分析](#依赖关系分析)
7. [性能考量](#性能考量)
8. [故障排查指南](#故障排查指南)
9. [结论](#结论)
10. [附录](#附录)

## 简介

本 API 用于在产品召回（Recall）生命周期中，持续记录「法定里程碑」（statutory milestones）并即时返回时钟评估结果。它包含两部分：

- **HTTP 端点** `POST /api/v1/recalls/:id/statutory`：接收一个或多个可空里程碑字段，将非空值增量写入召回记录；随后重新计算时钟评估并随响应一并返回。支持 `dry_run` 预览模式——不写库、仅返回本次提交会产生的时钟评估。
- **纯函数族** `assess(level, StatutoryMilestones, now)` 及 `may_claim_no_public_notice`：位于 `qms-kernel`，完全无副作用，输入仅为「召回等级 + 已记录的里程碑 + 当前时刻」，输出为 `ClockAssessment`（含 findings 列表与 `public_notice_required` 标志）。

系统的设计理念是：**只提醒、只收集证据，永不自行决定跳过任何法定步骤**。每条规则都是记录里程碑与评估时刻的纯函数。公共公告（public notice）豁免也从不默认成立，必须显式声明「未售予消费者」且「通知充分」。

**本节不直接分析具体源文件，故不提供章节来源。**

## 项目结构

法定公告里程碑能力横跨三个层次：

| 层次 | 文件 | 职责 |
| --- | --- | --- |
| HTTP 路由层 | [quality.rs](file://crates/qms-api/src/routes/quality.rs) | 解析请求体、鉴权、增量更新、调用时钟评估、生成 JSON |
| 内核逻辑层 | [recall_clocks.rs](file://crates/qms-kernel/src/recall_clocks.rs) | `RecallLevel`、`StatutoryMilestones`、`ClockAssessment`、`assess()`、`may_claim_no_public_notice()` |
| 存储层 | [20261205000006_recall_statutory.sql](file://migrations/20261205000006_recall_statutory.sql) | 在 `recalls` 表上添加 11 个里程碑列 |
| 测试层 | [recall_statutory.rs](file://crates/qms-api/tests/recall_statutory.rs)、[recall_clocks.rs](file://crates/qms-kernel/tests/recall_clocks.rs) | 端到端集成测试与纯函数单元测试 |
| Web E2E | [recall-statutory.spec.ts](file://apps/web/e2e/recall-statutory.spec.ts) | 前端集成验收 |

```mermaid
graph TB
    subgraph "HTTP 路由层"
        QRS["quality.rs<br/>record_statutory()"]
        LM["load_recall()"]
        MJ["recall_json()"]
    end
    subgraph "内核逻辑层"
        SM["statutory_milestones(row)<br/>→ StatutoryMilestones"]
        CA["clock_assessment_json()"]
        AS["recall_clocks::assess()"]
        MP["may_claim_no_public_notice()"]
    end
    subgraph "存储层"
        DB["recalls 表<br/>20261205000006_recall_statutory.sql"]
    end
    QRS --> LM
    QRS --> MJ
    MJ --> SM
    CA --> AS
    SM --> AS
    AS --> MP
    LM --> DB
```

**图表来源**
- [quality.rs:129-190](file://crates/qms-api/src/routes/quality.rs#L129-L190)
- [quality.rs:1280-1440](file://crates/qms-api/src/routes/quality.rs#L1280-L1440)
- [recall_clocks.rs:1-297](file://crates/qms-kernel/src/recall_clocks.rs#L1-L297)
- [20261205000006_recall_statutory.sql:1-12](file://migrations/20261205000006_recall_statutory.sql#L1-L12)

**章节来源**
- [quality.rs:129-190](file://crates/qms-api/src/routes/quality.rs#L129-L190)
- [quality.rs:1280-1440](file://crates/qms-api/src/routes/quality.rs#L1280-L1440)
- [recall_clocks.rs:1-297](file://crates/qms-kernel/src/recall_clocks.rs#L1-L297)
- [20261205000006_recall_statutory.sql:1-12](file://migrations/20261205000006_recall_statutory.sql#L1-L12)

## 核心组件

### 端点签名：`POST /api/v1/recalls/{id}/statutory`

| 项目 | 说明 |
| --- | --- |
| 方法 | `POST` |
| 路径 | `/api/v1/recalls/{id}/statutory` |
| 路径参数 | `id`：召回记录 UUID（通过 `parse_uuid(&id, "id")` 解析） |
| 鉴权 | `Action::StartRecall`，资源级授权 `Some("RECALL"), Some(recall_id)` |
| 前置校验 | `load_recall(&mut tx, ctx.tenant_id(), recall_id).await?` 校验记录存在，不存在则返回 `RECALL_NOT_FOUND` |
| 幂等 | 由外层 `idempotency` 中间件保证 |
| 成功状态码 | `200 OK`（即使干跑也返回 200） |

### 请求体字段（全部可空，opt_* 解析）

所有字段均为可选，未传入时数据库用 `COALESCE($N, 原值)` 保持原值不变，形成真正的「增量合并」。

| 字段名 | 类型 | 含义 |
| --- | --- | --- |
| `risk_known_at` | `Option<DateTime<Utc>>` | 风险已知时间 |
| `plan_reported_at` | `Option<DateTime<Utc>>` | 召回计划上报时间 |
| `completed_at` | `Option<DateTime<Utc>>` | 召回完成时间 |
| `summary_reported_at` | `Option<DateTime<Utc>>` | 总结报告提交时间 |
| `last_progress_report_at` | `Option<DateTime<Utc>>` | 上次进度报告时间 |
| `progress_report_exempt` | `Option<bool>` | 是否豁免进度报告 |
| `extension_regulator_ref` | `Option<String>` | 监管批准的扩展参考号 |
| `extension_until` | `Option<DateTime<Utc>>` | 扩展截止日期 |
| `sold_to_consumers` | `Option<bool>` | 是否已售予消费者 |
| `notification_sufficient` | `Option<bool>` | 通知是否充分 |
| `notification_failed_at` | `Option<DateTime<Utc>>` | 通知失败时间 |
| `dry_run` | `bool` | 是否为预览模式 |

### SQL 增量合并策略

每次提交执行单条 `UPDATE recalls SET ... WHERE tenant_id = $1 AND id = $2`，每个目标列使用 `COALESCE($N, col)` 形式：若请求值为 NULL 则保留旧值。因此「未传项不覆盖已有值」是设计保证，而非额外逻辑。

### dry_run 分支行为

若 payload 中存在 `dry_run: true`，则在事务提交前执行 `tx.rollback().await.ok()`，并向响应对象插入 `dry_run: true`。此时审计日志仍然被追加，但数据未持久化，可用于前端预览本次提交会产生的 clock assessment。

**章节来源**
- [quality.rs:1280-1440](file://crates/qms-api/src/routes/quality.rs#L1280-L1440)

## 架构总览

下图展示一次真实提交的完整时序：从客户端请求到数据库增量合并、审计日志、时钟评估、再到响应（或干跑回滚）。

```mermaid
sequenceDiagram
    participant Client as "客户端"
    participant Route as "record_statutory()"
    participant Auth as "authorize(Action::StartRecall)"
    participant DB as "recalls 表"
    participant Audit as "append_audit"
    participant Clock as "assess()"
    participant Resp as "JSON 响应"

    Client->>Route: POST /api/v1/recalls/:id/statutory
    Route->>Auth: 校验 Action::StartRecall 资源授权
    Auth-->>Route: 通过 / 拒绝
    Route->>DB: load_recall(tenant_id, recall_id)
    DB-->>Route: row 或 RECALL_NOT_FOUND
    Route->>DB: UPDATE SET COALESCE(...) (增量合并)
    Route->>Audit: append_audit(RECALL_STATUTORY_RECORDED)
    Route->>DB: load_recall 再次读取新行
    Route->>Resp: recall_json(row)
    Note over Resp: 内含 clock_assessment
    alt dry_run == true
        Route->>DB: tx.rollback()
        Resp-->>Client: { ..., dry_run: true }
    else 正常提交
        Route->>DB: tx.commit()
        Resp-->>Client: 200 OK
    end
```

**图表来源**
- [quality.rs:1280-1440](file://crates/qms-api/src/routes/quality.rs#L1280-L1440)
- [recall_clocks.rs:160-297](file://crates/qms-kernel/src/recall_clocks.rs#L160-L297)

**章节来源**
- [quality.rs:1280-1440](file://crates/qms-api/src/routes/quality.rs#L1280-L1440)

## 详细组件分析

### 组件一：StatutoryMilestones 结构到 SQL 字段的映射

映射函数 `statutory_milestones(row: &sqlx::postgres::PgRow) -> StatutoryMilestones` 负责把数据库行的各列转换为内存模型。日期字段使用辅助闭包 `at(name)`（即 `row.try_get::<Option<DateTime<Utc>>>(name)`），布尔标记使用 `flag(name)`，其中 `progress_report_exempt` 缺失时默认为 `false`。

| StatutoryMilestones 字段 | SQL 列 | 类型 | 默认值 |
| --- | --- | --- | --- |
| `risk_known_at` | `risk_known_at` | `timestamptz` | NULL |
| `started_at` | `started_at` | `timestamptz` | NULL |
| `plan_reported_at` | `plan_reported_at` | `timestamptz` | NULL |
| `completed_at` | `completed_at` | `timestamptz` | NULL |
| `summary_reported_at` | `summary_reported_at` | `timestamptz` | NULL |
| `last_progress_report_at` | `last_progress_report_at` | `timestamptz` | NULL |
| `progress_report_exempt` | `progress_report_exempt` | `boolean NOT NULL DEFAULT false` | `false` |
| `extension_regulator_ref` | `extension_regulator_ref` | `text` | NULL |
| `extension_until` | `extension_until` | `timestamptz` | NULL |
| `sold_to_consumers` | `sold_to_consumers` | `boolean` | NULL |
| `notification_sufficient` | `notification_sufficient` | `boolean` | NULL |
| `notification_failed_at` | `notification_failed_at` | `timestamptz` | NULL |

注意三个特殊字段：`extension_regulator_ref: Option<String>`、`extension_until: Option<DateTime<Utc>>`、`notification_failed_at: Option<DateTime<Utc>>` 在判定链中分别参与「扩展是否获批」「有效期延长」「通知失败」的逻辑。

```mermaid
classDiagram
    class StatutoryMilestones {
        +risk_known_at : Option<DateTime>
        +started_at : Option<DateTime>
        +plan_reported_at : Option<DateTime>
        +completed_at : Option<DateTime>
        +summary_reported_at : Option<DateTime>
        +last_progress_report_at : Option<DateTime>
        +progress_report_exempt : bool
        +extension_regulator_ref : Option~String~
        +extension_until : Option~DateTime~
        +sold_to_consumers : Option~bool~
        +notification_sufficient : Option~bool~
        +notification_failed_at : Option~DateTime~
    }
    class RecallLevel {
        <<enumeration>>
        Level1
        Level2
        Level3
        +start_hours() i64
        +completion_days() i64
        +progress_report_days() i64
        +may_exempt_progress_reports() bool
        +as_str() str
        +parse(value) RecallLevel
    }
    class ClockFinding {
        +code : String
        +message : String
        +deadline : Option~DateTime~
        +overdue : bool
    }
    class ClockAssessment {
        +findings : Vec~ClockFinding~
        +public_notice_required : bool
        +codes() Vec~str~
        +has(code) bool
        +is_overdue() bool
    }
    StatutoryMilestones --> ClockAssessment : "assess() 生成"
    RecallLevel --> ClockAssessment : "assess() 使用"
    ClockAssessment --> ClockFinding : "包含"
```

**图表来源**
- [recall_clocks.rs:1-297](file://crates/qms-kernel/src/recall_clocks.rs#L1-L297)
- [quality.rs:129-167](file://crates/qms-api/src/routes/quality.rs#L129-L167)

**章节来源**
- [quality.rs:129-167](file://crates/qms-api/src/routes/quality.rs#L129-L167)
- [recall_clocks.rs:1-297](file://crates/qms-kernel/src/recall_clocks.rs#L1-L297)
- [20261205000006_recall_statutory.sql:1-12](file://migrations/20261205000006_recall_statutory.sql#L1-L12)

### 组件二：RecallLevel 常量与时间窗口

| 常量 | LEVEL_1 | LEVEL_2 | LEVEL_3 |
| --- | --- | --- | --- |
| `start_hours` | 24 小时 | 36 小时 | 48 小时 |
| `completion_days` | 10 天 | 20 天 | 30 天 |
| `progress_report_days` | 1 天 | 5 天 | 10 天 |
| `may_exempt_progress_reports` | `false` | `true` | `true` |

另有模块级常量 `SUMMARY_REPORT_DAYS = 5`，表示完成召回后提交总结报告的允许天数。

**章节来源**
- [recall_clocks.rs:1-80](file://crates/qms-kernel/src/recall_clocks.rs#L1-L80)

### 组件三：assess 判定链路完整流程图

`assess(level, StatutoryMilestones, now)` 的判定按以下顺序执行，每个分支产生对应的 finding 条目。

```mermaid
flowchart TD
    Start(["进入 assess(level, milestones, now)"]) --> HasKnown{"有 risk_known_at?"}
    HasKnown -->|否| CheckCompleted["检查 completed_at"]
    HasKnown -->|是| ComputeStartDeadline["start_deadline = known + start_hours(level)"]
    ComputeStartDeadline --> StartedAtHas{"started_at 非空?"}
    StartedAtHas -->|是，晚于截止| S_OVER["加入 START_OVERDUE"]
    StartedAtHas -->|是，不晚| SkipStart["跳过"]
    StartedAtHas -->|为空 且 now > deadline| SOV["加入 START_OVERDUE"]
    StartedAtHas -->|为空 且仍在窗口内| SPEND["加入 START_PENDING"]

    SOV --> CheckCompleted
    SkipStart --> CheckCompleted
    SOV2["加入 START_OVERDUE"] --> CheckCompleted
    SPEND --> CheckCompleted

    CheckCompleted{"有 plan_reported_at?"} -->|否| CheckSummary
    CheckCompleted -->|是| ComputeCompletionDeadline["completion_deadline = reported + completion_days(level)"]
    ComputeCompletionDeadline --> ExtCheck{"extension_until 存在且 extension_regulator_ref 非空白?"}
    ExtCheck -->|否| EXNOT["加入 EXTENSION_NOT_APPROVED"]
    ExtCheck -->|是| EffectiveCalc["effective = min(extension_until, deadline)"]
    EffectiveCalc --> CompletedAtHas{"completed_at 非空?"}
    CompletedAtHas -->|是，晚于 effective| C_OVER["加入 COMPLETION_OVERDUE"]
    CompletedAtHas -->|是，不晚| SkipComplete["跳过"]
    CompletedAtHas -->|为空 且 now > effective| COV["加入 COMPLETION_OVERDUE"]
    CompletedAtHas -->|为空 且仍在窗口内| CPEND["加入 COMPLETION_PENDING"]

    EXNOT --> CheckSummary
    C_OVER --> CheckSummary
    SkipComplete --> CheckSummary
    COV --> CheckSummary
    CPEND --> CheckSummary

    CheckSummary{"有 completed_at?"} -->|否| ExemptCheck{"progress_report_exempt?"}
    ExemptCheck -->|是| MayExempt{"level.may_exempt_progress_reports()?"}
    MayExempt -->|否| PE_NO["加入 PROGRESS_EXEMPTION_NOT_ALLOWED"]
    MayExempt -->|是| ProgressSection
    ExemptCheck -->|否| ProgressSection

    ProgressSection{"last_progress_report_at 非空?"} -->|否| PRMIS["加入 PROGRESS_REPORT_MISSING"]
    PRMIS --> NotificationCheck
    ProgressSection -->|是| ComputeProgressDeadline["deadline = last + progress_report_days(level)"]
    ComputeProgressDeadline --> ProgOver{"now > deadline?"}
    ProgOver -->|是| PROV["加入 PROGRESS_REPORT_OVERDUE"]
    ProgOver -->|否| ProgressDone["跳过"]
    ProgressDone --> NotificationCheck

    NotificationCheck{"notification_failed_at 非空?"} -->|是| NTF["加入 NOTIFICATION_FAILED"]
    NTF --> PubNotice
    NotificationCheck -->|否| PubNotice

    PubNotice["public_notice_required = !may_claim_no_public_notice()"] --> MaybePNR["若 public_notice_required → 加入 PUBLIC_NOTICE_REQUIRED"]
    MaybePNR --> End(["返回 ClockAssessment"])

    CheckSummary -->|是| SummaryCompute["summary_deadline = completed + SUMMARY_REPORT_DAYS"]
    SummaryCompute --> SumReported{"summary_reported_at 非空?"}
    SumReported -->|是，晚于截止| SRV["加入 SUMMARY_REPORT_OVERDUE"]
    SumReported -->|是，不晚| SkipSum["跳过"]
    SumReported -->|为空 且 now > deadline| SRV2["加入 SUMMARY_REPORT_OVERDUE"]
    SumReported -->|为空 且仍在窗口内| SRPEND["加入 SUMMARY_REPORT_PENDING"]
    SRV --> PublicFinal
    SkipSum --> PublicFinal
    SRV2 --> PublicFinal
    SRPEND --> PublicFinal

    PublicFinal["确定 public_notice_required"] --> End
```

**图表来源**
- [recall_clocks.rs:80-297](file://crates/qms-kernel/src/recall_clocks.rs#L80-L297)
- [quality.rs:129-190](file://crates/qms-api/src/routes/quality.rs#L129-L190)

#### 判定分支与 findings 一览

| 触发条件 | Finding code | overdue | 说明 |
| --- | --- | --- | --- |
| `started_at` 晚于 `risk_known_at + start_hours(level)` | `START_OVERDUE` | 是 | 超窗完成启动步骤 |
| 未启动且 `now > risk_known_at + start_hours(level)` | `START_OVERDUE` | 是 | 未在法定窗口内完成启动 |
| 未启动且仍在窗口内 | `START_PENDING` | 否 | 仍是待办提醒 |
| `completed_at` 晚于有效期限 | `COMPLETION_OVERDUE` | 是 | 超窗完成召回 |
| 未完成且 `now > effective` | `COMPLETION_OVERDUE` | 是 | 未在法定期限内完成 |
| 未完成且仍在窗口内 | `COMPLETION_PENDING` | 否 | 仍在规定窗口内 |
| `extension_until` 存在但无 `extension_regulator_ref` | `EXTENSION_NOT_APPROVED` | 是 | 须同时提供 regulator_ref 与 until |
| 总结报告提交晚于截止 | `SUMMARY_REPORT_OVERDUE` | 是 | 超过 `SUMMARY_REPORT_DAYS=5` |
| 未提交且 `now > deadline` | `SUMMARY_REPORT_OVERDUE` | 是 | 未在法定期限内提交 |
| 未提交且仍在窗口内 | `SUMMARY_REPORT_PENDING` | 否 | 仍待提交 |
| 一级召回设置 `progress_report_exempt=true` | `PROGRESS_EXEMPTION_NOT_ALLOWED` | 是 | LEVEL_1 永不过期豁免 |
| 从未提交进度报告 | `PROGRESS_REPORT_MISSING` | 否 | 首次提醒 |
| 下次进度报告已逾期 | `PROGRESS_REPORT_OVERDUE` | 是 | 超过 `progress_report_days(level)` |
| 存在 `notification_failed_at` | `NOTIFICATION_FAILED` | 否 | 通知失败，不得视为充分 |
| `public_notice_required == true` | `PUBLIC_NOTICE_REQUIRED` | 否 | 必须发布公告（除非满足豁免） |

**章节来源**
- [recall_clocks.rs:80-297](file://crates/qms-kernel/src/recall_clocks.rs#L80-L297)
- [recall_clocks.rs:1-297](file://crates/qms-kernel/src/recall_clocks.rs#L1-L297)

### 组件四：may_claim_no_public_notice 豁免判定

```mermaid
flowchart TD
    In(["may_claim_no_public_notice(milestones)"]) --> S1{"sold_to_consumers == Some(false)?"}
    S1 -->|否| False(["返回 false"])
    S1 -->|是| S2{"notification_sufficient == Some(true)?"}
    S2 -->|否| False
    S2 -->|是| S3{"notification_failed_at.is_none()?"}
    S3 -->|否| False
    S3 -->|是| True(["返回 true"])
```

**图表来源**
- [recall_clocks.rs:150-160](file://crates/qms-kernel/src/recall_clocks.rs#L150-L160)

只有当三者**同时**满足时才豁免公共公告：`sold_to_consumers == false` 且 `notification_sufficient == true` 且 `notification_failed_at` 为空。否则 `public_notice_required` 恒为 `true`（默认不可豁免）。

**章节来源**
- [recall_clocks.rs:150-160](file://crates/qms-kernel/src/recall_clocks.rs#L150-L160)

### 组件五：响应结构

`record_statutory` 最终通过 `recall_json(row)` 渲染，其内部调用 `clock_assessment_json(row)`，后者以 `RecallLevel::parse` 解析等级，再用 `Utc::now()` 调用 `assess`。

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `id` | `Uuid` | 召回 ID |
| `tenant_id` | `Uuid` | 租户 ID |
| `recall_no` | `String` | 召回编号 |
| `recall_level` | `String` | 召回等级（`LEVEL_1/2/3`） |
| `scope` | `String` | 范围 |
| `status` | `String` | 状态（如 `OPEN`） |
| `started_at` | `DateTime<Utc>` | 开始时间 |
| `created_by_actor_id` | `Uuid` | 创建者 |
| `created_at` | `DateTime<Utc>` | 创建时间 |
| `clock_assessment.known_level` | `bool` | 等级是否可解析 |
| `clock_assessment.level` | `String` | 级别字符串 |
| `clock_assessment.public_notice_required` | `bool` | 是否需公告 |
| `clock_assessment.findings[].code` | `String` | 判定代码 |
| `clock_assessment.findings[].message` | `String` | 消息文本 |
| `clock_assessment.findings[].deadline` | `DateTime<Utc>?` | 截止时间（可能为空） |
| `clock_assessment.findings[].overdue` | `bool` | 是否逾期 |
| `dry_run` | `bool` | 仅在预览模式下出现 |

**章节来源**
- [quality.rs:167-190](file://crates/qms-api/src/routes/quality.rs#L167-L190)
- [quality.rs:129-167](file://crates/qms-api/src/routes/quality.rs#L129-L167)

### curl 示例

以下为常用三种用法（请求体字段同前文表格，均支持缺省）：

**示例 A：单次提交多个里程碑（含扩展申请）**

```bash
curl -X POST 'https://host/api/v1/recalls/<recall_id>/statutory' \
  -H 'Authorization: Bearer <token>' \
  -H 'Idempotency-Key: <idem_key>' \
  -H 'Content-Type: application/json' \
  -d '{
    "plan_reported_at": "2026-12-01T12:00:00Z",
    "completed_at": "2026-12-03T00:00:00Z",
    "extension_until": "2026-12-31T00:00:00Z",
    "extension_regulator_ref": "REG-2026-0001",
    "summary_reported_at": "2026-12-04T00:00:00Z"
  }'
```

**示例 B：仅提交 flag 字段（增量合并，未传项不覆盖）**

```bash
curl -X POST 'https://host/api/v1/recalls/<recall_id>/statutory' \
  -H 'Authorization: Bearer <token>' \
  -H 'Idempotency-Key: <idem_key>' \
  -H 'Content-Type: application/json' \
  -d '{
    "sold_to_consumers": false,
    "notification_sufficient": true
  }'
```

**示例 C：dry_run 预览（不写库，返回 dry_run:true）**

```bash
curl -X POST 'https://host/api/v1/recalls/<recall_id>/statutory' \
  -H 'Authorization: Bearer <token>' \
  -H 'Idempotency-Key: <idem_key>' \
  -H 'Content-Type: application/json' \
  -d '{
    "risk_known_at": "2026-12-05T00:00:00Z",
    "dry_run": true
  }'
```

**章节来源**
- [recall_statutory.rs:1-271](file://crates/qms-api/tests/recall_statutory.rs#L1-L271)
- [recall-clockspec](file://apps/web/e2e/recall-statutory.spec.ts)

## 依赖关系分析

```mermaid
graph LR
    Routes["routes/quality.rs<br/>record_statutory / load_recall / recall_json"] --> Kernel["kernel/recall_clocks.rs<br/>assess / may_claim_no_public_notice / RecallLevel"]
    Routes --> Db["recalls 表<br/>20261205000006_recall_statutory.sql"]
    Kernel --> TestK["tests/reca ll_clocks.rs"]
    Routes --> TestA["tests/recall_statutory.rs"]
    TestA --> Routes
    TestK --> Kernel
```

**图表来源**
- [quality.rs:1280-1440](file://crates/qms-api/src/routes/quality.rs#L1280-L1440)
- [recall_clocks.rs:1-297](file://crates/qms-kernel/src/recall_clocks.rs#L1-L297)
- [recall_statutory.rs:1-271](file://crates/qms-api/tests/recall_statutory.rs#L1-L271)
- [recall_clocks.rs（内核测试）:1-168](file://crates/qms-kernel/tests/recall_clocks.rs#L1-L168)

| 依赖方向 | 说明 |
| --- | --- |
| 路由 → 内核 | 调用 `assess`、`may_claim_no_public_notice`、`RecallLevel::parse` |
| 路由 → 存储 | 通过 sqlx 读写 `recalls` 表；`COALESCE` 保证增量语义 |
| 路由 → 鉴权 | `ctx.authorize(Action::StartRecall, Some("RECALL"), Some(recall_id))` |
| 内核 → 测试 | 单元测试断言各等级窗口、判定分支 |
| API 测试 → 路由 | 端到端调用实际端点，验证 status 码与 findings |

耦合特征：路由层与内核层之间仅有极薄的转换层（`statutory_milestones`），内核逻辑完全无 I/O、可独立测试，具备高内聚低耦合特性。

**章节来源**
- [quality.rs:129-190](file://crates/qms-api/src/routes/quality.rs#L129-L190)
- [quality.rs:1280-1440](file://crates/qms-api/src/routes/quality.rs#L1280-L1440)
- [recall_clocks.rs:1-297](file://crates/qms-kernel/src/recall_clocks.rs#L1-L297)

## 性能考量

- **单条 UPDATE**：整批里程碑合并为一条 SQL，避免多次往返与多事务开销。
- **COALESCE 语义**：数据库层面短路，不会为未传字段执行多余写入。
- **时钟评估无缓存**：每次请求都实时 `assess`，保证结果与 `now()` 一致，代价是一次线性遍历 findings。
- **auditing 无阻塞**：审计追加发生在写入之后，不影响主路径。
- **dry_run 走回滚**：预览模式立即回滚，无持久化成本。

总体而言，该接口的热路径开销极低，适合高频刷新 UI 时钟展示。

[本节为通用性能指导，不涉及具体文件分析，故不提供章节来源]

## 故障排查指南

| 现象 | 原因 | 排查建议 |
| --- | --- | --- |
| 过期 milestone 仍返回 200，但 `findings.overdue=true` | 过期判定只产出生效告警 finding，不阻断写入 | 这是预期行为：系统只做提醒不阻拦；调用方应依据 `overdue` 提示用户修正 |
| `EXTENSION_NOT_APPROVED` 始终出现 | 仅提供了 `extension_until`，缺少 `extension_regulator_ref` | 须**同时**提供 `extension_regulator_ref` 与 `extension_until` 才视为扩展获批 |
| `PROGRESS_EXEMPTION_NOT_ALLOWED` | 对 LEVEL_1 设置了 `progress_report_exempt=true` | LEVEL_1 永久不得豁免进度报告，仅 LEVEL_2/3 允许 |
| `PROGRESS_REPORT_MISSING` 一直存在 | 从未提交 `last_progress_report_at` | 首次提交一次进度报告即可消除 |
| `NOTIFICATION_FAILED` 导致 `public_notice_required=true` | `notification_failed_at` 非空 | 修复通知失败问题后再尝试豁免 |
| `RECALL_NOT_FOUND` | 路径参数 `id` 不存在或跨租户 | 确认 `load_recall` 能查到此记录且 `tenant_id` 一致 |
| `AGENT_G3_REJECTED` | 使用了 agent token | 代理账号不被允许记录法定里程碑，需人工账号 |
| 未看到变更 | 误传 `dry_run=true` 而未重发 | dry_run 会在提交前 `rollback`，数据未落盘 |

**章节来源**
- [recall_statutory.rs:1-271](file://crates/qms-api/tests/recall_statutory.rs#L1-L271)
- [recall_clocks.rs:1-297](file://crates/qms-kernel/src/recall_clocks.rs#L1-L297)

## 结论

`POST /api/v1/recalls/{id}/statutory` 通过「可空字段 + COALESCE 增量合并」实现了安全的渐进式证据收集，配合纯函数 `assess` 实时产出确定性时钟评估。其核心设计要点包括：

- 所有里程碑字段可空，未传项绝不覆盖旧值。
- 过期只会产生告警 finding（`overdue=true`），不阻止业务写入。
- `dry_run` 在 commit 前 rollback 并注入 `dry_run: true`，供前端预览。
- 公共公告豁免必须同时满足三个条件，默认不可豁免。
- 扩展申请必须同时提供 `extension_regulator_ref` 与 `extension_until`。
- LEVEL_1 永久不得豁免进度报告，其他等级可在满足条件时豁免。

**本节为总结性内容，不涉及具体文件分析，故不提供章节来源**

## 附录

### 常见错误码

| 错误码 | HTTP 状态码 | 触发位置 |
| --- | --- | --- |
| `RECALL_NOT_FOUND` | 404 | `load_recall` 未找到记录 |
| `AGENT_G3_REJECTED` | 403 | agent token 访问禁止操作 |
| `QUALITY_EVENT_NOT_FOUND` | 404 | 其他事件相关接口 |
| `CAPA_NOT_FOUND` | 404 | CAPA 相关接口 |

### 完整字段与数据类型速查

| 类别 | 字段 | 类型 | 必填 | 默认值 |
| --- | --- | --- | --- | --- |
| 时间戳 | `risk_known_at` | `timestamptz` | 否 | NULL |
| 时间戳 | `plan_reported_at` | `timestamptz` | 否 | NULL |
| 时间戳 | `completed_at` | `timestamptz` | 否 | NULL |
| 时间戳 | `summary_reported_at` | `timestamptz` | 否 | NULL |
| 时间戳 | `last_progress_report_at` | `timestamptz` | 否 | NULL |
| 时间戳 | `notification_failed_at` | `timestamptz` | 否 | NULL |
| 布尔 | `progress_report_exempt` | `boolean` | 否 | `false` |
| 字符串 | `extension_regulator_ref` | `text` | 否 | NULL |
| 时间戳 | `extension_until` | `timestamptz` | 否 | NULL |
| 布尔 | `sold_to_consumers` | `boolean` | 否 | NULL |
| 布尔 | `notification_sufficient` | `boolean` | 否 | NULL |
| 布尔 | `dry_run` | `bool` | 否 | `false` |

**章节来源**
- [recall_clocks.rs:1-297](file://crates/qms-kernel/src/recall_clocks.rs#L1-L297)
- [20261205000006_recall_statutory.sql:1-12](file://migrations/20261205000006_recall_statutory.sql#L1-L12)
- [recall_statutory.rs:1-271](file://crates/qms-api/tests/recall_statutory.rs#L1-L271)