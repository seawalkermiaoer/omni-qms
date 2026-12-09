# 验收门禁、交付包与 Genealogy API

<cite>
**本文引用的文件**   
- [acceptance.rs](file://crates/qms-api/src/routes/acceptance.rs)
- [delivery.rs](file://crates/qms-api/src/routes/delivery.rs)
- [genealogy.rs](file://crates/qms-api/src/routes/genealogy.rs)
- [acceptance.rs](file://crates/qms-kernel/src/acceptance.rs)
- [gate.rs](file://crates/qms-kernel/src/gate.rs)
- [genealogy.rs](file://crates/qms-kernel/src/genealogy.rs)
- [20261205000011_acceptance_gates.sql](file://migrations/20261205000011_acceptance_gates.sql)
- [20261205000010_genealogy.sql](file://migrations/20261205000010_genealogy.sql)
- [20261205000003_object_records.sql](file://migrations/20261205000003_object_records.sql)
</cite>

## 目录

1. [引言](#引言)
2. [接口范围与调用约束](#接口范围与调用约束)
3. [验收门禁 API](#验收门禁-api)
4. [交付包 API](#交付包-api)
5. [批次谱系 Genealogy API](#批次谱系-genealogy-api)
6. [开关判定与追溯语义](#开关判定与追溯语义)
7. [错误码汇总](#错误码汇总)
8. [数据模型与一致性](#数据模型与一致性)
9. [使用建议与排错](#使用建议与排错)
10. [结论](#结论)

## 引言

本规范定义三类 REST 接口：

| 领域 | 用途 |
|---|---|
| 验收门禁 | 记录一轮验收、记录基线、查看所有门禁、查看某门禁、关闭门禁、签批、解决缺陷、豁免缺陷。 |
| 交付包 | 按当前租户事实聚合源映射、测试证据、开放缺陷、对账报告、运行 SOP、告警负责人与出口策略，并给出是否允许交付的整体评估。 |
| Genealogy | 注册批次、记录边、按站点与批次主键进行正向或反向追溯。 |

三条路径都使用统一的鉴权对象和审计入口；读取门禁与交付包使用 `Read`，写入验收轮次、基线、缺陷变更、批次与边属于 `WriteRecord` 或 `RecordSourceFact`，签批使用 `Sign`，关闭门禁使用 `CloseRecord`。网关层会在执行前进行授权检查，失败时返回相应的未认证、闸门不足或缺失权限错误。

## 接口范围与调用约束

所有路径以 `/api/v1` 为上下文；以下示例仅列出业务路径，真实请求需附加基础地址与租户凭证。

| 功能 | 方法与路径 | 主要资源对象 | 鉴权动作 |
|---|---|---|---|
| 记录验收轮次 | `POST /acceptance/rounds` | `ACCEPTANCE_ROUND` | `WriteRecord` |
| 记录基线 | `POST /acceptance/baselines` | `ACCEPTANCE_BASELINE` | `WriteRecord` |
| 查看所有门禁 | `GET /acceptance/gates` | `ACCEPTANCE_GATE` | `Read` |
| 门禁详情 | `GET /acceptance/gates/{gate}` | `ACCEPTANCE_GATE` | `Read` |
| 关闭门禁 | `POST /acceptance/gates/{gate}/close` | `ACCEPTANCE_GATE` | `CloseRecord` |
| 签批 | `POST /acceptance/gates/{gate}/sign-off` | `ACCEPTANCE_SIGNOFF` | `Sign` |
| 解决缺陷 | `POST /acceptance/gates/{gate}/defects/{defect_ref}/resolve` | `ACCEPTANCE_DEFECT` | `WriteRecord` |
| 豁免缺陷 | `POST /acceptance/gates/{gate}/defects/{defect_ref}/waive` | `ACCEPTANCE_DEFECT` | `Sign` |
| 交付包 | `GET /delivery/package` | `DELIVERY_PACKAGE` | `Read` |
| 注册批次 | `POST /genealogy/lots` | `GENEALOGY_LOT` | `RecordSourceFact` |
| 记录边 | `POST /genealogy/edges` | `GENEALOGY_EDGE` | `RecordSourceFact` |
| 反向追溯 | `GET /genealogy/trace-back` | `GENEALOGY_LOT` | `Read` |
| 正向追溯 | `GET /genealogy/trace-forward` | `GENEALOGY_LOT` | `Read` |

批量写端点支持在请求体中携带 `dry_run: true`；服务器会校验载荷并在不提交事务的情况下返回预览结果。这适用于重复提交、幂等集成和“先检查再写入”的客户端流程。

```mermaid
flowchart LR
    Client["外部系统"] --> Router["API 路由处理器"]
    Router --> Auth["鉴权与闸门检查"]
    Auth --> Route{"请求路径"}
    Route -->|"acceptance"| Acceptance["验收门禁处理"]
    Route -->|"delivery"| Delivery["交付包聚合"]
    Route -->|"genealogy"| Genealogy["批次谱系处理"]
    Acceptance --> DB[("PostgreSQL<br/>行级隔离 + 租户索引")]
    Delivery --> DB
    Genealogy --> DB
```

**图表来源**
- [acceptance.rs:1-20](file://crates/qms-api/src/routes/acceptance.rs#L1-L20)
- [delivery.rs:1-20](file://crates/qms-api/src/routes/delivery.rs#L1-L20)
- [genealogy.rs:1-20](file://crates/qms-api/src/routes/genealogy.rs#L1-L20)

**节来源**
- [acceptance.rs:1-20](file://crates/qms-api/src/routes/acceptance.rs#L1-L20)
- [gate.rs:1-40](file://crates/qms-kernel/src/gate.rs#L1-L40)
- [delivery.rs:1-20](file://crates/qms-api/src/routes/delivery.rs#L1-L20)
- [genealogy.rs:1-20](file://crates/qms-api/src/routes/genealogy.rs#L1-L20)

## 验收门禁 API

### POST /acceptance/rounds

该接口记录一次验收轮次，并重新计算该门禁的结论。每次写入都会重建缺陷状态和评审结果，因此“绿色”只能通过存储的数据产生，不能由调用方直接指定通过状态。

| 字段 | 类型 | 必填 | 含义 |
|---|---|---:|---|
| `gate` | `DATA_INGESTION`、`QUALITY_EXECUTION`、`BUSINESS_CLOSURE`、`SECURITY_CONTINUITY`、`GO_LIVE_SIGNOFF` | 是 | 验收门禁 |
| `round` | 整数，必须大于零 | 是 | 轮次编号 |
| `version` | 字符串 | 是 | 被测版本文本 |
| `environment` | 字符串 | 是 | 运行环境 |
| `sample` | 字符串 | 是 | 样本引用 |
| `owner` | 字符串 | 是 | 负责人名称 |
| `evidence` | 数组 | 是 | 测量条目列表 |
| `defects` | 数组 | 否 | 本轮发现的缺陷 |
| `dry_run` | 布尔值 | 否 | 预览而不持久化 |

每个 `evidence` 包含：

| 字段 | 类型 | 说明 |
|---|---|---|
| `item` | 字符串 | 测量项 |
| `expected` | 字符串 | 期望结果 |
| `actual` | 字符串 | 实际结果 |
| `explanation` | 字符串或空 | 预期与实际不一致时必须解释 |
| `owner` | 字符串或空 | 负责解释差异的责任人 |

`defects` 中的每个缺陷包含 `id`、`severity`、`description`、`owner`。接口强制 `resolved` 和 `waived` 由服务端维护；传入的请求体会被重写。同一轮内同一个缺陷引用只能出现一次。若同一轮次已存在，返回冲突错误；若某个缺陷在同一轮中重复，返回唯一性冲突错误。

**示例请求**

```text
POST /api/v1/acceptance/rounds
Content-Type: application/json

{
  "gate": "DATA_INGESTION",
  "round": 2,
  "version": "RELEASE-1.0.3",
  "environment": "UAT-ENV-07",
  "sample": "SAMPLE-IVBAG-FINAL",
  "owner": "Acceptance Owner",
  "evidence": [
    {
      "item": "Data ingestion throughput",
      "expected": "No dropped events in 30 minutes",
      "actual": "No dropped events in 30 minutes"
    }
  ],
  "defects": [
    {
      "id": "DEF-001",
      "severity": "MEDIUM",
      "description": "Reconciliation delay above target",
      "owner": "Sync Team"
    }
  ]
}
```

**成功响应**

HTTP `201 Created`，主体包含轮次标识、门禁、轮次、版本、环境、样本、负责人、证据、结论、阻塞原因及审计时间。若请求体携带 `dry_run: true`，返回相同结构但标注 `dry_run: true`，且不提交事务。

**失败行为**

| 错误码 | HTTP 语义 | 触发条件 |
|---|---|---|
| `ACCEPTANCE_ROUND_INVALID` | 不可处理 | `round` 小于一 |
| `ACCEPTANCE_DEFECT_REF_INVALID` | 不可处理 | 缺陷 ID 为空 |
| `ACCEPTANCE_DEFECT_DUPLICATE` | 不可处理 | 同一轮中同一缺陷引用出现多次 |
| `ACCEPTANCE_ROUND_EXISTS` | 冲突 | 同租户、同一门禁、同一轮次已存在 |

**节来源**
- [acceptance.rs:400-620](file://crates/qms-api/src/routes/acceptance.rs#L400-L620)
- [acceptance.rs:201-345](file://crates/qms-api/src/routes/acceptance.rs#L201-L345)

### POST /acceptance/baselines

该接口更新一个度量基线。如果同一租户的度量名已存在，则更新分子、分母、观测天数、基准率和更新时间戳；否则新建记录。它主要用于后续验证改进比率是否可以主张。

| 字段 | 类型 | 必填 | 含义 |
|---|---|---:|---|
| `metric_name` | 字符串 | 是 | 度量名称 |
| `numerator` | 浮点数或空 | 否 | 分子 |
| `denominator` | 浮点数或空 | 否 | 分母 |
| `observation_days` | 整数或空 | 否 | 观测天数 |
| `baseline_rate` | 浮点数或空 | 否 | 历史基准率 |
| `dry_run` | 布尔值 | 否 | 预览而不持久化 |

当提供 `denominator`、正数 `observation_days` 和有限 `baseline_rate` 时，返回值中的 `improvement_claim_permitted` 为真，并可返回当前比率、基准率及其差值。否则 `claim_blocker` 说明缺失哪一部分。

**成功响应**

HTTP `201 Created`（首次插入）或 `200 OK`（更新），主体包含记录的 ID、度量名、分子、分母、观测天数、基准率、测量时间、记录责任人、是否允许提出改进声明以及可选的计算结果。

**失败行为**

| 错误码 | 触发条件 |
|---|---|
| `ACCEPTANCE_METRIC_NAME_REQUIRED` | 度量名称为空 |

**节来源**
- [acceptance.rs:1085-1143](file://crates/qms-api/src/routes/acceptance.rs#L1085-L1143)
- [acceptance.rs:1144-1183](file://crates/qms-api/src/routes/acceptance.rs#L1144-L1183)
- [acceptance.rs:370-425](file://crates/qms-kernel/src/acceptance.rs#L370-L425)

### GET /acceptance/gates

该接口返回全部五个门禁。服务端会为每个门禁加载最新轮次、开放缺陷、已审批的签批项、上次失败轮次并重新计算结论。同时回答该租户的生产发布在当前是否仍处于被门禁拒绝的状态。

响应中的关键字段包括：

| 字段 | 含义 |
|---|---|
| `items` | 门禁项目列表 |
| `gate` | 门禁枚举值 |
| `gate_number` | 面向客户的 1 至 5 编号 |
| `closed` | 是否已关闭 |
| `closed_round` | 关闭所对应的轮次，不存在时为 `null` |
| `latest_round` | 最近一次轮次的结构化快照 |
| `passed` | 基于当前数据的结论 |
| `blockers` | 阻塞明细 |
| `open_defects` | 仍未解决的缺陷数量 |
| `sign_off` | 已签批项目 |
| `required_sign_off` | 该门禁需要的项目，仅 `GO_LIVE_SIGNOFF` 有值 |
| `production_release_permitted` | 所有门禁均已关闭时为真 |

**示例请求**

```text
GET /api/v1/acceptance/gates
```

**节来源**
- [acceptance.rs:621-700](file://crates/qms-api/src/routes/acceptance.rs#L621-L700)
- [acceptance.rs:150-200](file://crates/qms-api/src/routes/acceptance.rs#L150-L200)

### GET /acceptance/gates/{gate}

该接口返回指定门禁的详细视图，包括全量历史轮次、完整缺陷清单、签批项、上次失败轮次和最终结论。

| 路径参数 | 取值 |
|---|---|
| `gate` | `DATA_INGESTION`、`QUALITY_EXECUTION`、`BUSINESS_CLOSURE`、`SECURITY_CONTINUITY`、`GO_LIVE_SIGNOFF` |

响应补充了全局 `verdict` 与每一轮的 `blockers`。缺陷中包含 `resolved`、`resolved_at`、`waived`、`waived_at`、`waiver_reason`、`waiver_approver` 等审计字段。

**失败行为**：若 `gate` 不是五个受承认门禁之一，返回不可处理错误，并列举可用的门禁集合。

**节来源**
- [acceptance.rs:20-35](file://crates/qms-api/src/routes/acceptance.rs#L20-L35)
- [acceptance.rs:701-750](file://crates/qms-api/src/routes/acceptance.rs#L701-L750)

### POST /acceptance/gates/{gate}/close

只有门禁结论没有阻塞时才能关闭。关闭操作将创建一条门禁关闭记录，锁定关闭轮次、闭合同事和时间；已有关闭记录时再次关闭将返回冲突。

| 字段 | 类型 | 必填 | 含义 |
|---|---|---:|---|
| `gate` | 门禁枚举 | 是 | 要关闭的门禁 |
| `dry_run` | 布尔值 | 否 | 预览关闭结果 |

**失败行为**

| 错误码 | 含义 |
|---|---|
| `ACCEPTANCE_GATE_NOT_PASSED` | 门禁仍有阻塞项，不能关闭 |
| `ACCEPTANCE_GATE_ALREADY_CLOSED` | 该门禁已在另一轮关闭 |

**节来源**
- [acceptance.rs:970-1070](file://crates/qms-api/src/routes/acceptance.rs#L970-L1070)

### POST /acceptance/gates/{gate}/sign-off

只有 `GO_LIVE_SIGNOFF` 门禁可记录签批。每条记录由 `item`、`statement`、批准同事和审批时间组成，并按租户加门禁加项目做去重。

| 请求字段 | 类型 | 必填 | 含义 |
|---|---:|---|---|
| `item` | `INTENDED_USE`、`APPLICABLE_REGULATIONS`、`VALIDATION_SCOPE`、`OPERATING_SOP`、`FAILURE_ESCALATION`、`RETENTION_POLICY`、`ACCEPTANCE_REPORT` | 是 | 待签批项目 |
| `statement` | 字符串 | 是 | 具体批准内容 |

`GO_LIVE_SIGNOFF` 共有七个必需项目；其他门禁调用此接口会返回不可处理错误。同一项目已被批准时会返回冲突。

**节来源**
- [acceptance.rs:830-970](file://crates/qms-api/src/routes/acceptance.rs#L830-L970)
- [acceptance.rs:60-120](file://crates/qms-kernel/src/acceptance.rs#L60-L120)

### POST /acceptance/gates/{gate}/defects/{defect_ref}/resolve

将缺陷标记为已解决。已解决的缺陷不允许再次解决。该操作会记录解决时间和负责同事。

**失败行为**

| 错误码 | 含义 |
|---|---|
| `ACCEPTANCE_DEFECT_NOT_FOUND` | 缺陷不属于该租户和该门禁 |
| `ACCEPTANCE_DEFECT_ALREADY_RESOLVED` | 已解决 |

**节来源**
- [acceptance.rs:667-750](file://crates/qms-api/src/routes/acceptance.rs#L667-L750)

### POST /acceptance/gates/{gate}/defects/{defect_ref}/waive

豁免用于接受低风险的缺口。高危缺陷不能被豁免；豁免必须说明理由，并指明批准人。

| 请求字段 | 类型 | 必填 | 含义 |
|---|---:|---|---|
| `reason` | 字符串 | 是 | 为何接受该缺口 |
| `approver` | 字符串 | 是 | 批准豁免的同事 |

**失败行为**

| 错误码 | 含义 |
|---|---|
| `ACCEPTANCE_DEFECT_NOT_FOUND` | 找不到该缺陷 |
| `ACCEPTANCE_DEFECT_ALREADY_RESOLVED` | 缺陷已解决，不再接受豁免 |
| `ACCEPTANCE_HIGH_RISK_NOT_WAIVABLE` | 高危缺陷不能被商业豁免 |
| `ACCEPTANCE_WAIVER_REASON_REQUIRED` | 未说明豁免理由 |
| `ACCEPTANCE_WAIVER_APPROVER_REQUIRED` | 未指明批准人 |

**节来源**
- [acceptance.rs:751-829](file://crates/qms-api/src/routes/acceptance.rs#L751-L829)
- [acceptance.rs:240-265](file://crates/qms-kernel/src/acceptance.rs#L240-L265)

## 交付包 API

### GET /delivery/package

交付包是一个只读聚合接口。服务端从数据本身发现已知源系统，然后拉取映射、验收证据、开放缺陷、对账结果、健康状态与告警负责人，再从运行签批表中提取经批准的运行 SOP，并结合出口策略生成整体结论。

响应主要字段如下：

| 字段 | 含义 |
|---|---|
| `issued_at` | 交付包评估时间点 |
| `complete` | 是否存在阻塞，为假表示尚不能无条件移交 |
| `deliverables` | 各交付物经过 kernel 评估后的结果 |
| `blockers` | 阻止交付的原因 |
| `source_mapping` | 各源系统的职责、合同字段映射与完整性要求 |
| `test_evidence` | 各门禁轮次的版本、环境与结论 |
| `open_defects` | 未解决的门禁缺陷 |
| `reconciliation_report` | 声明与接入数量的逐维度差异及解释 |
| `run_sop` | 经 go-live 运行的操作 SOP 是否已批准 |
| `alert_owners` | 需要收到健康告警的负责人 |
| `data_exit` | 数据离开平台的方式描述 |

请求体为空，调用即生成一份新的交付包并写入审计日志。`complete` 为真只是表示各项交付物均无阻塞，不代表所有生产数据一定已经安全送达下游。

**失败行为**：未通过 `DELIVERY_PACKAGE` 读取授权时，返回鉴权失败错误。

**节来源**
- [delivery.rs:230-343](file://crates/qms-api/src/routes/delivery.rs#L230-L343)
- [delivery.rs:1-60](file://crates/qms-api/src/routes/delivery.rs#L1-L60)

## 批次谱系 Genealogy API

### POST /genealogy/lots

注册一个批次节点。节点身份由工厂、源系统和该平台内的批次主键共同决定；同名批次在不同工厂或不同源系统中不会合并。

| 字段 | 类型 | 必填 | 含义 |
|---|---:|---|---|
| `site_id` | 字符串 | 是 | 工厂或站点 |
| `source_system` | 字符串 | 是 | 拥有该批次的源系统 |
| `lot_key` | 字符串 | 是 | 平台内部的主键 |
| `lot_ref` | 字符串 | 是 | 工厂标签化的批次号 |
| `lot_kind` | `RAW`、`INTERMEDIATE`、`FINISHED` | 是 | 批次类型 |
| `material_ref` | 字符串 | 是 | 物料引用 |
| `material_version` | 字符串 | 是 | 物料版本 |
| `supplier_lot_ref` | 字符串或空 | 否 | 采购材料的供应方批次 |
| `expiry_at` | RFC 3339 带时区时间戳 | 否 | 过期时间 |
| `source_system` | 字符串 | 是 | 数据来源系统 |
| `dry_run` | 布尔值 | 否 | 预览而不写入 |

写入前先校验站点和批次主键尚未注册；若已存在则返回冲突。`dry_run` 模式只回显规范化结果。

**失败行为**

| 错误码 | 含义 |
|---|---|
| `GENEALOGY_LOT_EXISTS` | 同一租户、工厂、源系统和主键下已注册 |
| `GENEALOGY_LOT_KIND_UNKNOWN` | `lot_kind` 不在允许集合 |

**节来源**
- [genealogy.rs:285-430](file://crates/qms-api/src/routes/genealogy.rs#L285-L430)
- [20261205000010_genealogy.sql:1-35](file://migrations/20261205000010_genealogy.sql#L1-L35)

### POST /genealogy/edges

记录输入输出之间的边，包括消费、拆分和混合三种关系。边的两端都是 `NodeKey`，即工厂、源系统和 `lot_key` 的组合。

| 字段 | 类型 | 必填 | 含义 |
|---|---:|---:|---|
| `from_site_id` | 字符串 | 是 | 边的起点工厂 |
| `from_source_system` | 字符串 | 是 | 起点源系统 |
| `from_lot_key` | 字符串 | 是 | 起点批次主键 |
| `to_site_id` | 字符串 | 是 | 终点工厂 |
| `to_source_system` | 字符串 | 是 | 终点源系统 |
| `to_lot_key` | 字符串 | 是 | 终点批次主键 |
| `edge_kind` | `CONSUMPTION`、`SPLIT`、`MIX` | 是 | 关系类型 |
| `quantity` | 正数 | 是 | 数量 |
| `unit` | 字符串 | 是 | 质量或体积单位 |
| `occurred_at` | RFC 3339 时间戳 | 是 | 发生时间 |
| `source_system` | 字符串 | 是 | 数据来源 |
| `dry_run` | 布尔值 | 否 | 预览而不写入 |

端点在持久化前检查两点：起点与终点必须是已注册批次；`unit` 必须是系统认识的已知单位。连接未注册批次的边不会被接受，因为平台从不伪造源头数据。

**失败行为**

| 错误码 | 含义 |
|---|---|
| `GENEALOGY_EDGE_KIND_UNKNOWN` | `edge_kind` 无效 |
| `GENEALOGY_QUANTITY_INVALID` | 数量不是正有限数 |
| `GENEALOGY_UNIT_UNKNOWN` | 单位无法转换为已知质量或体积维度 |
| `GENEALOGY_LOT_NOT_REGISTERED` | 边的一端或两端未注册 |

**节来源**
- [genealogy.rs:431-654](file://crates/qms-api/src/routes/genealogy.rs#L431-L654)

### GET /genealogy/trace-back

查询根批次的正向输入链。它会向上回溯到所有进入根批次的上游批次，并统计每条边的输入流与输出流。

| 查询参数 | 必填 | 含义 |
|---|---:|---|
| `site_id` | 是 | 工厂 |
| `source_system` | 是 | 拥有该节点的源系统 |
| `lot_key` | 是 | 批次主键 |

### GET /genealogy/trace-forward

查询根批次向下可能影响的所有结果。它顺着出边访问下游，直到遇到已完成的批次为止；非完成且无下游记录的节点会产生阻塞。

两个追溯方法共享以下核心语义：

| 概念 | 规则 |
|---|---|
| 身份 | 由 `site_id`、`source_system`、`lot_key` 构成，批次号只是标签 |
| 追溯方向 | `BACKWARD` 指向上游；`FORWARD` 指向下游 |
| 覆盖语义 | 只要找到可达链路即为覆盖，不等于绝对安全 |
| `all_safe_claim_permitted` | 始终为 false |
| `coverage` | `complete` 为真时显示 `COMPLETE`，否则显示 `INCOMPLETE` |
| 重复批次号 | 若同一标签对应多个物理节点，`ambiguous_lot_refs` 会列出这些标签 |

**失败行为**

| 错误码 | 含义 |
|---|---|
| `GENEALOGY_LOT_NOT_FOUND` | 根节点在租户、工厂、源系统和主键下不存在 |

**节来源**
- [genealogy.rs:230-325](file://crates/qms-api/src/routes/genealogy.rs#L230-L325)
- [genealogy.rs:120-230](file://crates/qms-api/src/routes/genealogy.rs#L120-L230)

## 开关判定与追溯语义

### 门禁开关判定

`evaluate_gate` 从当前轮次的 `GateRecord` 中重新计算 `GateVerdict`。任何失败的结论都必须来自实际数据，而不能通过调用方修改存储来掩盖。

判定顺序如下：

```mermaid
flowchart TD
    Start(["开始评估"]) --> CheckMeta["检查 version、environment、sample、owner"]
    CheckMeta --> Evidence["检查 evidence 是否存在"]
    Evidence --> EvidenceItem["逐项比较 expected 与 actual"]
    EvidenceItem --> Difference{"是否差异未解释"}
    Difference -->|"是"| AddBlocker1["添加 ExpectedMissing / ActualMissing<br/>或 DifferenceUnexplained"]
    Difference -->|"否"| Defects["检查 open defects"]
    AddBlocker1 --> Defects
    Defects --> DefectType{"缺陷是否 HIGH"}
    DefectType -->|"HIGH"| AddBlocker2["Add HighRiskDefectOpen"]
    DefectType -->|"未豁免"| AddBlocker3["Add DefectOpen"]
    DefectType -->|"豁免"| SignOff["继续下一项"]
    AddBlocker2 --> SignOff
    AddBlocker3 --> SignOff
    SignOff --> GoLive{"是否 GO_LIVE_SIGNOFF"}
    GoLive -->|"需要项目"| Missing["收集缺失签批项目"]
    GoLive -->|"无"| FailedRound{"是否晚于上次失败轮次"}
    Missing --> FailedRound
    FailedRound -->|"否"| Recheck["添加 ReVerificationRequired"]
    FailedRound -->|"是"| Verdict["根据 blockers 决定 passed"]
    Recheck --> Verdict
    Verdict --> End(["结束"])
```

**图表来源**
- [acceptance.rs:280-370](file://crates/qms-kernel/src/acceptance.rs#L280-L370)

关键规则包括：

| 规则 | 结果 |
|---|---|
| 缺少版本、环境、样本或负责人 | 门禁不通过 |
| evidence 为空 | 门禁不通过 |
| `expected` 或 `actual` 为空 | 对应条目阻塞 |
| 结果不一致且没有解释与负责人 | `ACCEPTANCE_DIFFERENCE_UNEXPLAINED` |
| 开放的非豁免缺陷 | `ACCEPTANCE_DEFECT_OPEN` |
| 开放的高危缺陷 | `ACCEPTANCE_HIGH_RISK_DEFECT_OPEN`，且不可被豁免 |
| `GO_LIVE_SIGNOFF` 缺少签批项目 | `ACCEPTANCE_SIGNOFF_MISSING` |
| 新轮次数不大于上次失败轮次 | `ACCEPTANCE_REVERIFICATION_REQUIRED` |

### 基线与门禁的关联

基线表只保存数值、观测期和先前测量的基准率；它不直接改变门禁判断。`acceptance/baselines` 返回的是是否可以根据基线提出改进声明；真正的门禁结论由 `acceptance/rounds` 的 verditc 驱动。因此基线适合用于质量趋势和改进论证，而不是绕过门禁阻塞。

### Genealogy 的 DAG 语义

Genealogy 图以批次为主键节点、以边表示制造流向。内核对每个节点分别计算输入流和输出流，把单位归一后再比较守恒性。

```mermaid
flowchart LR
    Raw["RAW 批次"] --> Mid1["INTERMEDIATE 批次"]
    Raw --> Mid2["INTERMEDIATE 批次"]
    Mid1 --> Fin["FINISHED 批次"]
    Mid2 --> Fin
```

**图表来源**
- [genealogy.rs:520-620](file://crates/qms-kernel/src/genealogy.rs#L520-L620)

追溯过程要点：

| 检查项 | 失败语义 |
|---|---|
| 根未注册 | `RootUnknown` |
| 边引用未注册批次 | `LotUnknown` |
| 追溯的上游未声明供应批次 | `SourceMissing` |
| 边早于原材料过期时间 | `ExpiredInput` |
| 单位未知 | `UnitUnknown` |
| 输入与输出单位基准不一致 | `UnitIncompatible` |
| 物料或物料版本缺失 | `MaterialVersionMissing` |
| 同源物料版本在拆分或混合时发生变化 | `MaterialVersionMismatch` |
| 产出超过摄入 | `QuantityNotConserved` |
| 下游未完结且无下游记录 | `DownstreamUnknown` |

保守规则包括：

1. 同一物料的两种版本不得合并到同一批次。
2. 质量维度与体积维度不得互相换算。
3. 单位必须先统一为克或毫升后再比较。
4. 每批产出不可以大于投入；微小精度误差采用相对容差。
5. `complete` 为真只代表链条完整，不代表“全部安全”。
6. 如果同一批次标签对应多个物理节点，会把这些标签放入 `ambiguous_lot_refs`，防止报表因批次号而静默合并。

**节来源**
- [genealogy.rs:480-648](file://crates/qms-kernel/src/genealogy.rs#L480-L648)
- [acceptance.rs:280-370](file://crates/qms-kernel/src/acceptance.rs#L280-L370)

## 错误码汇总

| 分类 | 错误码 | 常见原因 |
|---|---|---|
| 验收轮次 | `ACCEPTANCE_ROUND_INVALID` | 轮次小于一 |
| 验收轮次 | `ACCEPTANCE_DEFECT_REF_INVALID` | 缺陷 ID 为空 |
| 验收轮次 | `ACCEPTANCE_DEFECT_DUPLICATE` | 同一轮中缺陷重复 |
| 验收轮次 | `ACCEPTANCE_ROUND_EXISTS` | 轮次幂等冲突 |
| 基线 | `ACCEPTANCE_METRIC_NAME_REQUIRED` | 缺少度量名 |
| 门禁 | `ACCEPTATION_SIGNOFF_NOT_APPLICABLE` | 非 go-live 门禁请求签批 |
| 门禁 | `ACCEPTANCE_SIGNOFF_ITEM_UNKNOWN` | 签批项不在七项之内 |
| 门禁 | `ACCEPTANCE_SIGNOFF_STATEMENT_REQUIRED` | 签批陈述为空 |
| 门禁 | `ACCEPTANCE_SIGNOFF_EXISTS` | 签批项已存在 |
| 门禁 | `ACCEPTANCE_GATE_NOT_PASSED` | 结论仍含阻塞 |
| 门禁 | `ACCEPTANCE_GATE_ALREADY_CLOSED` | 已关闭的门禁再次关闭 |
| 缺陷 | `ACCEPTANCE_DEFECT_NOT_FOUND` | 找不到该租户、门禁下的缺陷 |
| 缺陷 | `ACCEPTANCE_DEFECT_ALREADY_RESOLVED` | 已解决的缺陷再次处理 |
| 豁免 | `ACCEPTANCE_HIGH_RISK_NOT_WAIVABLE` | 高危缺陷不可豁免 |
| 豁免 | `ACCEPTANCE_WAIVER_REASON_REQUIRED` | 缺少豁免理由 |
| 豁免 | `ACCEPTANCE_WAIVER_APPROVER_REQUIRED` | 缺少批准人 |
| Genealogy | `GENEALOGY_LOT_EXISTS` | 批次主键冲突 |
| Genealogy | `GENEALOGY_LOT_KIND_UNKNOWN` | `lot_kind` 非法 |
| Genealogy | `GENEALOGY_EDGE_KIND_UNKNOWN` | 边类型非法 |
| Genealogy | `GENEALOGY_QUANTITY_INVALID` | 数量不是正有限数 |
| Genealogy | `GENEALOGY_UNIT_UNKNOWN` | 单位不在质量/体积表 |
| Genealogy | `GENEALOGY_LOT_NOT_REGISTERED` | 边连接了未注册的批次 |
| Genealogy | `GENEALOGY_LOT_NOT_FOUND` | 追溯根不存在 |

除上述应用错误外，未被鉴权的调用会返回鉴权层错误；未持有目标资源读取或写入权限时，同样会被拒绝。

**节来源**
- [acceptance.rs:400-830](file://crates/qms-api/src/routes/acceptance.rs#L400-L830)
- [acceptance.rs:970-1143](file://crates/qms-api/src/routes/acceptance.rs#L970-L1143)
- [genealogy.rs:285-654](file://crates/qms-api/src/routes/genealogy.rs#L285-L654)

## 数据模型与一致性

验收门禁使用五张相互独立的 append-only 表：轮次、缺陷、签批、关闭记录和基线。每张表都有租户隔离策略，并通过组合唯一索引防止轮次、缺陷、签批项和基线被覆盖。基线虽然使用 `ON CONFLICT ... UPDATE`，但仍保留审计所需的更新语义。

Genealogy 的两张表分别是批次注册表和边表。批次索引基于 `tenant_id`、`site_id`、`lot_ref`；边表建立从批次到批次的查询索引。由于 `lot_key` 不参与存储层的唯一键，业务层通过 `NodeKey` 保证“同一工厂、同一源系统、同一主键”的物理唯一性。

```mermaid
erDiagram
    ACCEPTANCE_ROUNDS ||--o{ ACCEPTANCE_DEFECTS : "同一门禁记录缺陷"
    ACCEPTANCE_GATES ||--o{ ACCEPTANCE_SIGN_OFFS : "Go Live 七个项目"
    ACCEPTANCE_GATES ||--o{ ACCEPTANCE_GATE_CLOSURES : "按轮次关闭"
    ACCEPTANCE_BASELINES ||..|| ACCEPTANCE_GATES : "度量用于改进声明"
    GENEALOGY_LOTS ||--o{ GENEALOGY_EDGES : "作为 from 或 to"
```

**图表来源**
- [20261205000011_acceptance_gates.sql:1-127](file://migrations/20261205000011_acceptance_gates.sql#L1-L127)
- [20261205000010_genealogy.sql:1-60](file://migrations/20261205000010_genealogy.sql#L1-L60)

所有变更都会写入对象记录或审计日志，并附带租户、演员、请求 ID 和动作代码。`object_records` 和修订表提供通用的对象状态与版本号骨架，而门禁、基线和谱系各自维护专用事实表。

**节来源**
- [20261205000011_acceptance_gates.sql:1-127](file://migrations/20261205000011_acceptance_gates.sql#L1-L127)
- [20261205000010_genealogy.sql:1-60](file://migrations/20261205000010_genealogy.sql#L1-L60)
- [20261205000003_object_records.sql:1-52](file://migrations/20261205000003_object_records.sql#L1-L52)

## 使用建议与排错

1. **先 dry_run**：批量注册批次或记录边前先用 `dry_run` 确认单位、数量和站点组合是否正确。
2. **避免依赖批次号**：查询与排查时应始终使用 `site_id`、`source_system`、`lot_key`。只有返回数据中出现 `ambiguous_lot_refs` 时才说明标签不足以区分物理批次。
3. **先修缺陷，再关闭门禁**：`close_gate` 只有在 `passed` 为真时接受；高風險缺陷即使调用了 `waive` 也会被继续阻塞。
4. **新版本必须高于上次失败轮次**：同一轮重试不会满足 `evaluate_gate` 的重新验证要求，应递增 `round`。
5. **go-live 七个签批缺一不可**：`required_sign_off` 会列出仍需批准的项目；`sign-off` 列出已完成项目。
6. **交付包不是安全证明**：`complete` 为真仅代表各项交付物均可分发；`all_safe_claim_permitted` 在 Genealogy 中也始终保持 false。
7. **排查门禁阻塞**：优先查看 `blockers.code()`；`DefectOpen` 和 `HighRiskDefectOpen` 的 `id` 可以直接定位缺陷，以便调用 `resolve` 或 `waive`。
8. **排查 Genealogy 不完整**：先确认根存在，再查看 `inputs` 与 `outputs`；若输入输出单位基准不一致，问题通常出现在单位转换或边记录上。
9. **排查单位**：`convert_units` 只允许质量之间或体积之间转换，跨维度转换必然失败，应在写入阶段纠正单位。

**节来源**
- [acceptance.rs:400-830](file://crates/qms-api/src/routes/acceptance.rs#L400-L830)
- [acceptance.rs:280-370](file://crates/qms-kernel/src/acceptance.rs#L280-L370)
- [genealogy.rs:285-648](file://crates/qms-kernel/src/genealogy.rs#L285-L648)

## 结论

验收门禁、交付包与 Genealogy API 共同构成一个可审计、可追溯的质量交接面。门禁结论不依赖外部赋值的通过标志，而是根据版本、环境、证据、缺陷和签批重新推导；交付包把源映射、证据、缺陷、对账、SOP、告警和出口策略合并成单一交付评估；Genealogy 用工厂、源系统和主键保证批次身份，并用保守的守恒、版本与单位规则维护上下游关系。

对外暴露的 API 应当被视为业务流程的一部分，而不是简单数据存储。调用方应结合 `blockers`、`coverage`、`complete`、`ambiguous_lot_refs` 和审计日志共同判断何时可以关闭门禁、发布交付包，或在质量事件中进行批次反向追溯与受影响批次正向通知。