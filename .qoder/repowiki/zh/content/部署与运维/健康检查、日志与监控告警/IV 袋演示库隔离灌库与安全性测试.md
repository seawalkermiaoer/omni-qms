# IV 袋演示库隔离灌库与安全性测试

<cite>
**本文档引用的文件**
- [scripts/demo-seed-safety.mjs](file://scripts/demo-seed-safety.mjs)
- [scripts/seed-demo-ivbag.mjs](file://scripts/seed-demo-ivbag.mjs)
- [scripts/e2e-acceptance.test.mjs](file://scripts/e2e-acceptance.test.mjs)
- [scripts/demo-ivbag-data.mjs](file://scripts/demo-ivbag-data.mjs)
- [scripts/demo-sm3.mjs](file://scripts/demo-sm3.mjs)
- [scripts/prepare-demo-ivbag.mjs](file://scripts/prepare-demo-ivbag.mjs)
- [scripts/demo-documents-sql.mjs](file://scripts/demo-documents-sql.mjs)
</cite>

## 目录

1. [介绍](#介绍)
2. [项目结构](#项目结构)
3. [核心组件](#core-components)
4. [架构总览](#架构总览)
5. [详细组件分析](#详细-component-analysis)
6. [依赖关系分析](#dependency-analysis)
7. [性能注意事项](#performance-considerations)
8. [故障排查指南](#troubleshooting-guide)
9. [结论](#conclusion)

## 介绍

IV 袋演示库模拟一家虚构企业“南通瑞康医用高分子有限公司”，用于在完全隔离的数据库和回环网络地址上验证质量管理系统。本专题只关注两类脚本：一是提供安全边界的共享工具；二是通过平台公开 API 把 LIMS、WMS、MES、ERP、DMS、HR、LMS、OA 等源系统数据灌入演示库，并在结束后校验审计链、对象 OQ、追溯图谱和事件状态。

该流程不直写业务主库，也不连接真实 ERP/MES/WMS；所有写入都由 `node scripts/seed-demo-ivbag.mjs` 经 `/api/v1/*` 完成，而数据库准备则由 `scripts/prepare-demo-ivbag.mjs` 和 `demo-documents-sql.mjs` 负责。单元测试 `scripts/e2e-acceptance.test.mjs` 只截取 acceptance 脚本的前置检查片段，并替换 `psql` 与 `rm`，确保非法参数在进入真正清理动作之前失败。

## 项目结构

```mermaid
flowchart TB
    A["prepare-demo-ivbag.mjs<br/>创建孤立数据库"] --> B["demo-documents-sql.mjs<br/>生成受控文件 SQL"]
    B --> C["demo-sm3.mjs<br/>SM3 内容哈希"]
    A --> D["seed-demo-ivbag.mjs<br/>公开 API 灌库"]
    E["demo-seed-safety.mjs<br/>安全工具"] --> D
    F["demo-ivbag-data.mjs<br/>虚构企业数据"] --> D
    D --> G["平台公共 API"]
    G --> H["PostgreSQL qms_demo_ivbag"]
    I["e2e-acceptance.test.mjs<br/>预检安全断言"] --> D
```

### 各文件职责

| 文件 | 角色 |
|---|---|
| [scripts/demo-seed-safety.mjs](file://scripts/demo-seed-safety.mjs) | 导出键、目标、环境变量、时钟、身份、字段路径、命令截止时间与结果核对函数，集中承担幂等性、环境白名单与一致性验证 |
| [scripts/seed-demo-ivbag.mjs](file://scripts/seed-demo-ivbag.mjs) | 编排整个灌库生命周期，从租户校验、治理配置、事实写入、事件、同步对账、基因谱系到 CAPA、召回、保留规则与 OQ 核验 |
| [scripts/demo-ivbag-data.mjs](file://scripts/demo-ivbag-data.mjs) | 企业、源系统、物料、批号、灭菌柜次、发运、事件、文档等全部虚构元数据 |
| [scripts/demo-documents-sql.mjs](file://scripts/demo-documents-sql.mjs) | 用 SM3 计算 `doc_no:version:title` 的内容哈希并生成只读导入 SQL |
| [scripts/demo-sm3.mjs](file://scripts/demo-sm3.mjs) | 纯 JS SM3 实现并通过标准向量自测 |
| [scripts/prepare-demo-ivbag.mjs](file://scripts/prepare-demo-ivbag.mjs) | 拒绝已有数据库，创建新库，更新演示租户并加载受控文件台账 |
| [scripts/e2e-acceptance.test.mjs](file://scripts/e2e-acceptance.test.mjs) | 只执行 acceptance 前置段，用 fake_psql 与 fake rm 保证危险操作不产生副作用 |

**章节来源**
- [scripts/demo-seed-safety.mjs:1-85](file://scripts/demo-seed-safety.mjs#L1-L85)
- [scripts/seed-demo-ivbag.mjs:1-200](file://scripts/seed-demo-ivbag.mjs#L1-L200)
- [scripts/demo-ivbag-data.mjs:1-30](file://scripts/demo-ivbag-data.mjs#L1-L30)
- [scripts/demo-documents-sql.mjs:1-78](file://scripts/demo-documents-sql.mjs#L1-L78)
- [scripts/demo-sm3.mjs:1-76](file://scripts/demo-sm3.mjs#L1-L76)
- [scripts/prepare-demo-ivbag.mjs:1-30](file://scripts/prepare-demo-ivbag.mjs#L1-L30)
- [scripts/e2e-acceptance.test.mjs:1-320](file://scripts/e2e-acceptance.test.mjs#L1-L320)

## 核心组件

### 安全边界导出

[scripts/demo-seed-safety.mjs](file://scripts/demo-seed-safety.mjs) 是整套流程的信任基座，它不访问 HTTP、不直接调用 psql，而是声明必须满足的条件：

| 导出 | 行为 |
|---|---|
| [seedKey](file://scripts/demo-seed-safety.mjs#L5-L8) | 基于方法、路径与稳定的 operation 标识生成 `ivbag-` 前缀 SHA-256 幂等键，防止重复写入被误判为冲突或绕过幂等保护 |
| [assertDemoTarget](file://scripts/demo-seed-safety.mjs#L10-L16) | 要求 API 协议为 http、主机为 127.0.0.1、端口存在且不能是 8080；数据库名必须匹配 `qms_demo_ivbag` 加可选后缀，且长度不超过 63 字节 |
| [demoPostgresEnv](file://scripts/demo-seed-safety.mjs#L18-L25) | 过滤继承的 PostgreSQL 连接变量，强制回环主机、端口 55432、用户 qms、UTF-8 客户端编码 |
| [demoClock](file://scripts/demo-seed-safety.mjs#L27-L37) | 使用 `wx` 模式独占创建时钟文件；若已存在则读取其 `started_at`，避免覆盖其他演练进程的时间基准 |
| [verifyDemoIdentity](file://scripts/demo-seed-safety.mjs#L39-L48) | 校验控制文档 id 是否为 UUID v4，并用令牌查询 API，逐一比对 id、tenant_id、doc_no、version 与 content_hash |
| [mappedFieldPaths](file://scripts/demo-seed-safety.mjs#L50-L58) | 递归展开数组与对象，输出稳定排序后的字段点分路径，用于计算数据契约映射域 |
| [commandDeadline](file://scripts/demo-seed-safety.mjs#L60-L62) | 若持久化的源系统回执不存在，则返回当前时间后 3 天；否则直接使用回执时间 |
| [verifyDemoResults](file://scripts/demo-seed-safety.mjs#L64-L85) | 校验控制命令已发布、审计链有效且未被破坏、OQ 的 golden_loop 与 checks 全部 PASS、genealogy 完整无 blocker，并要求事件数量与预期状态严格一致 |

其中 `assertDemoTarget` 是唯一一处阻止演示程序继续运行的显式生产入口检查：API URL 不允许开发服务器常见端口 8080，数据库名必须落在命名空间内。真正的运行环境类型则由灌库脚本中的健康检查接口决定。

**章节来源**
- [scripts/demo-seed-safety.mjs:1-85](file://scripts/demo-seed-safety.mjs#L1-L85)

### 灌库编排器

[scripts/seed-demo-ivbag.mjs](file://scripts/seed-demo-ivbag.mjs) 通过统一 `call` 封装向 `/api/v1` 发送请求。GET 不携带幂等键，其它方法自动把 HTTP 方法与路径合并进 `Idempotency-Key`。所有事务都带 `dry_run: false`，即实际落库；测试阶段应只在已通过 `DEMO_DATABASE_NAME` 确认的目标上运行。

它按以下阶段推进：

1. 校验租户 `RK-IVBAG` 是否存在于 `is_demo = true` 的隔离实例；
2. 确认 `idempotency_keys` 中不含非 `ivbag-` 前缀记录；
3. 检查健康端点，并拒绝 `production` 运行环境；
4. 用 `SOURCE_A` 令牌获取 `controlled_documents` 中 `QM-2026/C.0` 的运行时标识，交由 `verifyDemoIdentity` 再次核对；
5. 建立三个本地会话：qa、director、operator；
6. 定义固定边界时间 `BOUNDARY`，并把历史事实分为 `HIST-2026`，增量事实分为 `INC-261206`；
7. 配置八个源系统的责任矩阵、数据契约、最小完整度与最大年龄策略；
8. 写入第一批 LIMS/MES/WMS/ERP/DMS/LMS/OA 源事实；
9. 触发人工审核事件、AI 草稿及人员资质事件；
10. 写入与事件关联的第二批事实，包括复检记录、工艺偏离与围堵回执；
11. 登记同步运行，故意为 LIMS 历史缺失两份纸质记录填写责任人解释；
12. 录入基因谱系顶点与投料边；
13. 写入产品、供应商、客户、培训、物料批、检验规程、变更控制、风险、审计案例、受控文件与保留规则；
14. 最终调用 `verifyDemoResults`。

`canonicalSafe` 会将非整数数值转成字符串，使浮点测量值进入审计规范形式时不被 Rust kernel 拒绝。

```mermaid
sequenceDiagram
    participant Script as "seed-demo-ivbag.mjs"
    participant Safety as "demo-seed-safety.mjs"
    participant API as "平台公共 API"
    participant DB as "qms_demo_ivbag"
    participant Clock as "时钟文件"

    Script->>Safety: "assertDemoTarget(BASE, DATABASE)"
    Script->>DB: "查询 tenants / idempotency_keys"
    Script->>API: "GET /health"
    API-->>Script: "development 或 test"
    Script->>API: "GET controlled_documents/QM-2026/C.0"
    API-->>Script: "doc_no 版本信息"
    Script->>Safety: "verifyDemoIdentity(...)"
    Safety->>API: "GET /documents/{id}"
    Script->>Clock: "demoClock(...) wx 独占创建"
    loop 源系统数据契约
        Script->>API: "POST 或 PUT source-*"
    end
    loop 源事实与事件
        Script->>API: "POST source-records"
        API-->>Script: "source_record_id"
        Script->>API: "POST events/from-source"
    end
    Script->>API: "POST genealogy/lots 与 edges"
    Script->>Safety: "verifyDemoResults(...)"
```

**图表来源**
- [scripts/seed-demo-ivbag.mjs:201-450](file://scripts/seed-demo-ivbag.mjs#L201-L450)
- [scripts/seed-demo-ivbag.mjs:450-780](file://scripts/seed-demo-ivbag.mjs#L450-L780)
- [scripts/seed-demo-ivbag.mjs:780-1050](file://scripts/seed-demo-ivbag.mjs#L780-L1050)
- [scripts/demo-seed-safety.mjs:10-85](file://scripts/demo-seed-safety.mjs#L10-L85)

**章节来源**
- [scripts/seed-demo-ivbag.mjs:1-200](file://scripts/seed-demo-ivbag.mjs#L1-L200)
- [scripts/seed-demo-ivbag.mjs:201-780](file://scripts/seed-demo-ivbag.mjs#L201-L780)
- [scripts/seed-demo-ivbag.mjs:780-1050](file://scripts/seed-demo-ivbag.mjs#L780-L1050)

### 数据契约与事实映射

[LIMS](file://scripts/demo-ivbag-data.mjs#L30-L85)、[MES](file://scripts/demo-ivbag-data.mjs#L30-L85)、[WMS](file://scripts/demo-ivbag-data.mjs#L30-L85)、[ERP](file://scripts/demo-ivbag-data.mjs#L30-L85) 等源系统在 [demo-ivbag-data.mjs](file://scripts/demo-ivbag-data.mjs#L1-L195) 中声明数据集、责任人、风险等级与 token，灌库脚本再根据 `facts` 中出现的所有 `mappedFieldPaths` 动态填充 `mapped_fields`。契约以 `INGESTED_RECORDS` 作为完整性分子分母，未关闭门禁评估，因此吞吐计数只基于已成功入库的记录，而不假定外部源系统的总记录数已知。

### 基因谱系与批次语义

灌库脚本把原料、半成品、成品、灭菌柜次与库存快照分别建模。基因谱系顶点由 [demo-ivbag-data.mjs](file://scripts/demo-ivbag-data.mjs#L196-L680) 的 `GENEALOGY_LOTS`、`GENEALOGY_EDGES`、`GENEALOGY_COMPONENT_EDGES` 描述，平台仅接受指定质量和体积单位，因此组件按单重折算为 kg。灭菌柜次不作为物料批进入谱系边，而是作为 MES 工艺事实保存。

[scripts/seed-demo-ivbag.mjs](file://scripts/seed-demo-ivbag.mjs#L450-L780) 先把 LIMS 检验、MES 封口/泄漏/灌装与灭菌循环组装为 `facts`，再通过两个阶段提交：不含 link 的事实先入，再提交绑定事件的复检、异常与围堵回执。

**章节来源**
- [scripts/demo-ivbag-data.mjs:1-195](file://scripts/demo-ivbag-data.mjs#L1-L195)
- [scripts/demo-ivbag-data.mjs:196-680](file://scripts/demo-ivbag-data.mjs#L196-L680)
- [scripts/seed-demo-ivbag.mjs:201-450](file://scripts/seed-demo-ivbag.mjs#L201-L450)
- [scripts/seed-demo-ivbag.mjs:450-780](file://scripts/seed-demo-ivbag.mjs#L450-L780)

### 受控文件与审计哈希

[demo-documents-sql.mjs](file://scripts/demo-documents-sql.mjs#L1-L78) 与 [demo-sm3.mjs](file://scripts/demo-sm3.mjs#L1-L76) 共同实现平台使用的 SM3 哈希。前者对 `doc_no:version:title` 计算 hash，并为 `QM-2026/C.0` 生成随机 UUID，后者通过 GB/T 32905-2016 的“abc”向量进行启动自检。`content_hash` 随后参与 `verifyDemoIdentity` 的身份比对。

需要注意，灌库脚本中的 `verifyDemoIdentity` 直接调用的是 `/api/v1/documents/${document.id}`，而不是控制文档列表；而 SQL 生成器维护的是受控文件台账。两者共享 tenant_id `11111111-1111-1111-1111-111111111111`、`QM-2026/C.0` 与同一算法，但字段级断言集中在 `verifyDemoIdentity` 中执行。

```mermaid
flowchart TD
    Start(["开始"]) --> ReadDocs["读取 demo-ivbag-data DOCUMENTS"]
    ReadDocs --> Loop["遍历每一份受控文件"]
    Loop --> Hash["SM3(doc_no:version:title)"]
    Hash --> Id{"文档编号为 QM-2026 且版本为 C.0？"}
    Id -->|"是"| GenUuid["使用 gen_random_uuid() 生成 id"]
    Id -->|"否"| FixedId["使用预定义 cccc... 固定 ID"]
    GenUuid --> WriteSql["拼接 INSERT ... ON CONFLICT UPDATE"]
    FixedId --> WriteSql
    WriteSql --> End(["输出 .tools/demo-documents.sql"])
```

**图表来源**
- [scripts/demo-documents-sql.mjs:1-78](file://scripts/demo-documents-sql.mjs#L1-L78)
- [scripts/demo-sm3.mjs:1-76](file://scripts/demo-sm3.mjs#L1-L76)

**章节来源**
- [scripts/demo-documents-sql.mjs:1-78](file://scripts/demo-documents-sql.mjs#L1-L78)
- [scripts/demo-sm3.mjs:1-76](file://scripts/demo-sm3.mjs#L1-L76)
- [scripts/demo-seed-safety.mjs:39-L48](file://scripts/demo-seed-safety.mjs#L39-L48)

## 架构总览

```mermaid
graph TB
    subgraph Preparation["数据库准备阶段"]
        P1["prepare-demo-ivbag.mjs"]
        P2["demo-documents-sql.mjs"]
        P3["demo-sm3.mjs"]
    end

    subgraph Validation["运行前安全检查"]
        S1["assertDemoTarget"]
        S2["demoPostgresEnv"]
        S3["demoClock"]
        S4["verifyDemoIdentity"]
    end

    subgraph Ingestion["公开 API 灌库阶段"]
        I1["源事实写入"]
        I2["事件与 AI 草稿"]
        I3["同步对账解释"]
        I4["基因谱系"]
        I5["对象流转与电子签署"]
    end

    subgraph Verification["结果核验"]
        V1["verifyDemoResults"]
        V2["Audit 链有效性"]
        V3["Golden loop 与 Checks OQ"]
        V4["Genealogy 无 blocker"]
    end

    P1 --> P2
    P2 --> P3
    P1 --> S1
    P1 --> S2
    S1 --> S3
    S1 --> S4
    S4 --> I1
    I1 --> I2
    I2 --> I3
    I3 --> I4
    I4 --> I5
    I5 --> V1
    V1 --> V2
    V1 --> V3
    V1 --> V4
```

**图表来源**
- [scripts/prepare-demo-ivbag.mjs:1-30](file://scripts/prepare-demo-ivbag.mjs#L1-L30)
- [scripts/demo-seed-safety.mjs:1-85](file://scripts/demo-seed-safety.mjs#L1-L85)
- [scripts/seed-demo-ivbag.mjs:1-200](file://scripts/seed-demo-ivbag.mjs#L1-L200)
- [scripts/seed-demo-ivbag.mjs:780-1050](file://scripts/seed-demo-ivbag.mjs#L780-L1050)

## 详细组件分析

### 目标环境与数据库命名边界

`assertDemoTarget` 同时限制 API 和数据库。API 必须为 `http://127.0.0.1`，不允许端口 8080，也不允许查询串、片段或认证信息。数据库必须以 `qms_demo_ivbag` 开头，可带 `_[小写字母、数字或下划线]` 后缀，且整个名称不得超过 63 字节。

灌库脚本在此基础上增加了更严格的健康端点判断：如果返回环境是 `production`，即使数据库名合法也会抛出错误。这构成“数据库命名 + 运行环境 + 网络回环”三重隔离。

### 环境变量与 PostgreSQL 连接隔离

[demo-seed-safety.mjs](file://scripts/demo-seed-safety.mjs#L18-L25) 会丢弃继承环境中的 `PGHOST`、`PGPORT`、`PGUSER`、`PGDATABASE`、`PGSERVICEFILE`、`PGOPTIONS`、`PGCLIENTENCODING` 及其大小写变体，然后注入：

| 变量 | 固定值 |
|---|---|
| PGHOST | 127.0.0.1 |
| PGHOSTADDR | 127.0.0.1 |
| PGPORT | 55432 |
| PGUSER | qms |
| PGCLIENTENCODING | UTF8 |
| PGOPTIONS | 空字符串 |

[demo-documents-sql.mjs](file://scripts/demo-documents-sql.mjs#L1-L78) 与灌库脚本中的直接查询也使用该作用域。灌库脚本额外设置 `default_transaction_read_only=on`，以便任何非预期的直写数据库语句在事务中尽早报错。

### 时钟独占与确定性时序

[demo-seed-safety.mjs](file://scripts/demo-seed-safety.mjs#L27-L37) 的 `demoClock` 使用节点 `fs` 的 `wx` 标志写入 `.tools/<database>-clock.json`。如果文件已经存在，不会覆盖现有 `started_at`，只读取它；这样同一机器上的多个演练进程可以各自获得独立且不可覆盖的时间锚点。如果文件包含无效的 ISO 时间，后续 `Number.isFinite(clock.getTime())` 断言失败，阻止演示使用模糊时钟继续写入。

灌库脚本把所有业务日期定义为 `NOW + days * 86_400_000`，`INCREMANT_END` 比基准时间晚 1 秒，使得历史与增量边界清晰：边界之前是 `SYNC-HIST-2026`，之后是 `SYNC-INC-261206`。

### 幂等键与 Outbox 回执语义

对于每次非 GET 写入，脚本把 `[method, path, key]` 传给 [seedKey](file://scripts/demo-seed-safety.mjs#L5-L8)。这意味着同一方法、路径和操作标识只能成功一次；重复运行会命中幂等键约束。

控制命令的生命周期遵循“发出 → 下发 → 源系统回执 → 核实”。当验证发现 `persisted` 为假时，[commandDeadline](file://scripts/demo-seed-safety.mjs#L60-L62) 返回当前时间后三天，使等待逻辑不会立即失败。只有当源系统通过 OUTBOX 回执确认实际冻结状态后，相关事件才算闭环。

```mermaid
stateDiagram-v2
    [*] --> 命令已发出
    命令已发出 --> 等待回执 : "Outbox 下发"
    等待回执 --> 命令已发布 : "收到回执并已持久化"
    等待回执 --> 超时截止 : "超过 commandDeadline"
    命令已发布 --> 已核验 : "verifyDemoResults"
    超时截止 --> 验证失败 : "未完成源系统确认"
    命令已发布 --> 验证失败 : "verifyDemoResults 判定未发布"
```

**图表来源**
- [scripts/demo-seed-safety.mjs:5-L8](file://scripts/demo-seed-safety.mjs#L5-L8)
- [scripts/demo-seed-safety.mjs:60-L62](file://scripts/demo-sead-safety.mjs#L60-L62)
- [scripts/seed-demo-ivbag.mjs:201-L450](file://scripts/seed-demo-ivbag.mjs#L201-L450)

**章节来源**
- [scripts/demo-seed-safety.mjs:1-85](file://scripts/demo-seed-safety.mjs#L1-L85)
- [scripts/seed-demo-ivbag.mjs:1-200](file://scripts/seed-demo-ivbag.mjs#L1-L200)

### 十步灌库流程

灌库流程可分为准备、治理、事实、事件、对账、谱系、对象与核验八组任务。下面的流程图聚焦其中的关键决策：

```mermaid
flowchart TD
    A["初始化租户、健康检查与演示身份"] --> B["写入源系统责任、契约与新鲜度"]
    B --> C{"事实是否绑定事件？"}
    C -->|"否"| PhaseA["阶段 A：主数据、检验触发、库存、培训与履职"]
    C -->|"是"| WaitA["等待事件与 trigger record"]
    WaitA --> PhaseC["阶段 C：复检、工艺偏离与围堵回执"]
    PhaseA --> D["生成事件、智能体草稿与人员事件"]
    PhaseC --> E["申报同步运行并解释差异"]
    D --> E
    E --> F["录入基因谱系顶点和边"]
    F --> G["写入源系统与 QMS 拥有对象"]
    G --> H["沿契约推进状态并处理电子签署"]
    H --> I["verifyDemoResults 审计、OQ、谱系与事件核验"]
```

**图表来源**
- [scripts/seed-demo-ivbag.mjs:450-780](file://scripts/seed-demo-ivbag.mjs#L450-L780)
- [scripts/seed-demo-ivbag.mjs:780-1050](file://scripts/seed-demo-ivbag.mjs#L780-L1050)

#### 第 1 层：租户与演示身份

灌库脚本用本地 psql 调用检查 `tenants` 中 `code = 'RK-IVBAG' AND is_demo = true AND id = '11111111-1111-1111-1111-111111111111'`，并要求 `idempotency_keys` 中没有非 `ivbag-` 前缀记录。随后用 `SOURCE_A` 令牌取得 `controlled_documents` 里 `doc_no = 'QM-2026' AND version = 'C.0'` 的实际条目，交给 [verifyDemoIdentity](file://scripts/demo-seed-safety.mjs#L39-L48)。

这一步实现了四个安全目标：

1. 租户必须是 `RK-IVBAG`；
2. 必须由 `is_demo = true` 的租户承载；
3. 演示文档编号和版本号固定为 `QM-2026/C.0`；
4. 远程 API 返回内容与数据库行保持一致。

#### 第 2 层：治理契约

对每个源系统注册责任矩阵，写明数据来源、业务负责人、接口负责人、数据范围、质量用途、留存依据和风险级别。数据契约的 `required_fields` 来自 `CONTRACT_REQUIRED`，`mapped_fields` 基于脚本收集到的 `mappedFieldPaths`，`denominator` 采用 `INGESTED_RECORDS`，`minimum_completeness_bps` 设为 10000，`max_age_seconds` 按源系统分别为 172800、259200、604800、2592000 等。

契约登记完成后，脚本记录一条明确的免责声明，说明并发拦截能力尚未验证，不得据此承诺拦截发货。

#### 第 3 层：事实装配

[LIMS](file://scripts/seed-demo-ivbag.mjs#L201-L280) 事实包含 `INSPECTION_RESULT`，其中小数精度值会被 `canonicalSafe` 转换为字符串，并带上单位；不合格、复检、复检原因与被复验原始记录都会原样进入负载。[MES](file://scripts/seed-demo-ivbag.mjs#L201-L450) 事实包括封口、检漏、灌装与 `STERILIZATION_CYCLE`。[WMS](file://scripts/seed-demo-ivbag.mjs#L450-L780) 事实包括原料入库、成品库存与批量快照；`STOCK_SNAPSHOT` 还记录了被冻结批号的短名单。

#### 第 4 层：事件与人工签署边界

事件通过 `/events/from-source` 触发。AI 生成的 E6 草稿必须先写入 `/events/drafts`，引用真实的受控文件 `SOP-LB-002/V3.0`，再由人工审核转为正式事件。HR 与 OA 的人员事件则要求 `subject_ref` 或 `subject_actor_id` 正确关联到系统账号。

对象状态机中对 HIGH_RISK_TRANSITIONS 的边使用 `/esign` 而非普通 transition，涉及审批、生效与关闭三类签名含义。脚本通过 `advance` 搜索契约声明的路径，找不到路径时会反向探测目标是否仍可达，以避免重复执行时报错中断整条链路。

#### 第 5 层：同步对账

每个源系统各做一次历史导入与一次增量扫描。LIMS 历史故意声明比事实少两条纸质纯化水记录，脚本随后以 QA 身份提交 `RECORD_COUNT` 与 `QUANTITY` 两项解释，明确责任人、差异量与补录截止时间。最终断言对账结果为 `EXPLAINED`；无差异时为 `MATCHED`。

#### 第 6 层：基因谱系

脚本先将所有 `GENEALOGY_LOTS` 推送到 `/genealogy/lots`，再推送 `GENEALOGY_EDGES` 和 `GENEALOGY_COMPONENT_EDGES`。每条边都有稳定键，键中包含发生时间，便于在重复运行场景下识别不同批次投料。

#### 第 7 层：对象记录

对象数据分为两部分：由 SYSTEM 令牌创建的 ProductReference、ComplianceParty、TrainingRecord、LotGenealogy；以及由 QA 创建并由质量负责人电子签署的 ControlledDocument、InspectionSpec、ChangeControl、RiskItem、AuditCase 与保留规则。培训记录会根据状态推进到 `QUALIFIED` 或 `EXPIRED`。

#### 第 8 层：核验

[verifyDemoResults](file://scripts/demo-seed-safety.mjs#L64-L85) 依次断言：

| 检查项 | 条件 |
|---|---|
| 控制命令 | 列表中命令 id 与预期集合一致，且全部状态为 `PUBLISHED` |
| 审计链 | `valid` 为真、`broken_at_seq` 为空、`checked` 大于零 |
| golden_loop | 至少一个检查结果为 PASS |
| checks | 至少一个检查结果为 PASS |
| genealogy | complete 为真、blockers 为空、edges 非空 |
| 事件 | 总数等于 expectedEvents，并按 id 严格比较 status |

**章节来源**
- [scripts/seed-demo-ivbag.mjs:201-780](file://scripts/seed-demo-ivbag.mjs#L201-L780)
- [scripts/seed-demo-ivbag.mjs:780-1050](file://scripts/seed-demo-ivbag.mjs#L780-L1050)
- [scripts/demo-seed-safety.mjs:64-L85](file://scripts/demo-seed-safety.mjs#L64-L85)

### prepare-demo-ivbag.mjs 的安全前置

[scripts/prepare-demo-ivbag.mjs](file://scripts/prepare-demo-ivbag.mjs#L1-L30) 的关键点是：**绝不重置已有数据库**。它先用 `qms.admin` 的 `pg_database` 查询确认 `datname` 不存在，再以 `create-database` 模式调用 `qms-admin.exe prepare`，最后只更新固定租户与演示 actors，并加载 [demo-documents-sql.mjs](file://scripts/demo-documents-sql.mjs#L1-L78) 输出的文件。

此外，SQL 中的 `UPDATE tenants` 条件明确要求 `id = '11111111-1111-1111-1111-111111111111' AND is_demo = true`。如果数据库不是通过准备步骤创建的演示库，更新不会影响任何行。

**章节来源**
- [scripts/prepare-demo-ivbag.mjs:1-30](file://scripts/prepare-demo-ivbag.mjs#L1-L30)
- [scripts/demo-documents-sql.mjs:1-78](file://scripts/demo-documents-sql.mjs#L1-L78)

### e2e-acceptance.test.mjs 的只截取验证模型

[scripts/e2e-acceptance.test.mjs](file://scripts/e2e-acceptance.test.mjs#L1-L320) 的设计非常特殊：

1. 读取 `e2e-acceptance.sh` 源码；
2. 从 `DB=` 找到开始位置，到 `log "migrate and seed"` 找到结束位置；
3. 在 bash shell 中把 `psql` 替换成 `fake_psql`，把 `rm` 替换成 fake rm；
4. 执行截取出的 preflight 代码；
5. 断言退出码非零、没有打印 `FAKE_DROP` 或 `FAKE_RM`，并且 stderr 包含指定诊断文本。

它覆盖了：

| 测试主题 | 防御目标 |
|---|---|
| 默认 API 端口 | 期望 `QMS_HTTP_PORT:-8081` |
| 不安全数据库名 | 空值、`postgres`、`qms`、超长名、包含字符集、SQL 注入字符串等均在 DROP 前失败 |
| PostgreSQL 覆盖 | `PGHOST`、`PGUSER`、`PGPORT`、`PGSERVICE` 不合法时必须失败 |
| Windows 大小写变量 | 所有 PostgreSQL 变量的小写、混写和大小写变体都必须失败 |
| psql 启动文件 | `PGSERVICEFILE` 与 `PGOPTIONS` 不能泄露给 DROP |
| 对象存储根 | 不能指向仓库外、`.tools` 祖先目录、链接目标或不合规后缀目录 |
| API 端口 | 除 8080 外还需是合法端口，且不能占用已有进程 |
| Playwright 本地地址 | 禁止 https、loopback 网段别名、用户名密码、片段和查询串 |
| API readiness | 健康检查不应绕过自身进程存活检测 |
| 待处理控制命令 | pending 命令或非零查询退出码都应阻止通过 |

这些断言证明：即便 `e2e-acceptance.sh` 被修改，危险参数也必须停留在 `FAKE_DROP` 与 `FAKE_RM` 之前失败，从而不影响任何真实数据。

**章节来源**
- [scripts/e2e-acceptance.test.mjs:1-320](file://scripts/e2e-acceptance.test.mjs#L1-L320)

## 依赖关系分析

```mermaid
graph LR
    DemoSeedSafety["demo-seed-safety.mjs"] --> SeedIvbag["seed-demo-ivbag.mjs"]
    PrepareDemo["prepare-demo-ivbag.mjs"] --> DemoSeedSafety
    DemoDocuments["demo-documents-sql.mjs"] --> DemoSm3["demo-sm3.mjs"]
    DemoDocuments --> DemoIvbagData["demo-ivbag-data.mjs"]
    SeedIvbag --> DemoIvbagData
    SeedIvbag --> DemoSeedSafety
    AcceptanceTest["e2e-acceptance.test.mjs"] --> SeedIvbag
    SeedIvbag --> PlatformApi["平台公共 API"]
    PrepareDemo --> AdminTool["qms-admin"]
    SeedIvbag --> PsqlClient["本地 psql"]
```

**图表来源**
- [scripts/demo-seed-safety.mjs:1-85](file://scripts/demo-seed-safety.mjs#L1-L85)
- [scripts/seed-demo-ivbag.mjs:1-L200](file://scripts/seed-demo-ivbag.mjs#L1-L200)
- [scripts/prepare-demo-ivbag.mjs:1-L30](file://scripts/prepare-demo-ivbag.mjs#L1-L30)
- [scripts/demo-documents-sql.mjs:1-L78](file://scripts/demo-documents-sql.mjs#L1-L78)
- [scripts/e2e-acceptance.test.mjs:1-L200](file://scripts/e2e-acceptance.test.mjs#L1-L200)

### 耦合与风险点

- [demo-seed-safety.mjs](file://scripts/demo-seed-safety.mjs#L1-L85) 是被共享的最小信任面。它本身没有文件系统外的副作用，唯一文件操作是 `demoClock` 的独占写入。
- [seed-demo-ivbag.mjs](file://scripts/seed-demo-ivbag.mjs#L1-L200) 依赖三个外部资源：HTTP API、本地 PostgreSQL 与 `demo-ivbag-data.mjs` 提供的静态数据。
- [demo-documents-sql.mjs](file://scripts/demo-documents-sql.mjs#L1-L78) 只产出 SQL 文本；除非显式运行，否则不写 `.tools/demo-documents.sql`。
- [demo-sm3.mjs](file://scripts/demo-sm3.mjs#L1-L76) 是纯数学模块，有内置向量校验。
- [e2e-acceptance.test.mjs](file://scripts/e2e-acceptance.test.mjs#L1-L320) 通过源码切片规避对整个 acceptance 脚本的执行代价，同时屏蔽外部命令副作用。

需要特别说明的是：[demo-seed-safety.mjs](file://scripts/demo-seed-safety.mjs#L39-L48) 导出的 [verifyDemoIdentity](file://scripts/demo-seed-safety.mjs#L39-L48) 当前直接访问 `/api/v1/documents/{id}`；虽然 `seed-demo-ivbag.mjs` 用该接口验证 `QM-2026/C.0` 的一致性，但该函数的通用语义可能随服务端路由变化而改变。未来若改用控制文档专用端点，应避免遗漏其中任一断言字段。

**章节来源**
- [scripts/demo-seed-safety.mjs:1-85](file://scripts/demo-seed-safety.mjs#L1-L85)
- [scripts/seed-demo-ivbag.mjs:1-L200](file://scripts/seed-demo-ivbag.mjs#L1-L200)
- [scripts/demo-documents-sql.mjs:1-L78](file://scripts/demo-documents-sql.mjs#L1-L78)
- [scripts/demo-sm3.mjs:1-L76](file://scripts/demo-sm3.mjs#L1-L76)
- [scripts/e2e-acceptance.test.mjs:1-L320](file://scripts/e2e-acceptance.test.mjs#L1-L320)

## 性能注意事项

灌库流程包含大量独立 HTTP 请求和跨语言进程调用，因此顺序执行是主要瓶颈：

1. 同步对账会为每个源系统做历史与增量两次 `sync-runs`，并对 LIMS 历史重复发起两条解释写入；
2. 对象推进使用循环广度优先搜索契约图，对高频跳转的类型可能产生多次 `GET /objects/{type}/records/{id}`；
3. 幂等键在每个非 GET 调用中构造，虽是小对象 JSON 序列化，但在重复全量灌库时会显著增加 CPU 与网络往返；
4. 基因谱系的批次与边逐个 POST，适合脚本式演示，但不代表高吞吐导入通道。

建议只在以下情况下考虑优化：演示流水线耗时明显成为集成瓶颈，且能够确认每个 `Idempotency-Key` 仍然保持稳定。不要在单次数据迁移中尝试改写幂等语义或跳过契约校验。

## 故障排查指南

### 数据库名不合法

错误会出现在 [assertDemoTarget](file://scripts/demo-seed-safety.mjs#L10-L16)。请检查：

- `DEMO_DATABASE_NAME` 是否以 `qms_demo_ivbag` 开头；
- 后缀是否只包含小写字母、数字和下划线；
- 名称长度是否不超过 63；
- 是否已存在同名数据库。

### 演示目标被拒绝

若 API URL 是 8080、使用 https、指向 localhost 或其他主机，脚本会在最早阶段抛出错误。应将 `DEMO_API_BASE_URL` 设置为 `http://127.0.0.1` 加上非 8080 的本地监听端口。

### 健康端点提示 production

这是最严格的运行环境保护。即使数据库名合法，只要 API 报告 `env` 为 `production`，灌库流程就不会继续。请确认服务以 development 或 test 模式启动，并确保健康端点与业务 API 共用同一个实例。

### 幂等键重复

第二次运行同一数据库时，相同 method、path 与 `key` 会命中 `ivbag-` 幂等记录。如需全量重建，应先销毁演示库并重跑 `prepare-demo-ivbag.mjs`，不要试图覆盖旧库。

### 审计链无效或 broken

`verifyDemoResults` 在 `audit.valid === false`、`broken_at_seq` 不为 null 或缺少证据时会失败。常见原因是控制命令未获得源系统回执、事件缺少对应源记录、或者时间线出现无法解析的证据顺序。应先在同步对账阶段确认每个 `sync_run` 处于 `MATCHED` 或 `EXPLAINED`。

### OQ 未 PASS

golden_loop 和 checks 都需要至少一条 `result === 'PASS'`。如果检验规范尚未生效、对象流转路径不完整、或电子签署的边未按契约关闭，则 OQ 会失败。`advance` 抛出的“no path”错误能指出当前状态无法到达目标状态。

### Genealogy 有 blocker

阻断通常由缺失的投料边、非整数质量/体积单位、或未先录入 lot 顶点引起。脚本要求先 push lot，再 push edge，且组件应按 BOM 单重折算为 kg。

### e2e 验证意外触发了 DROP

如果 `e2e-acceptance.test.mjs` 的断言通过了 `FAKE_DROP` 或 `FAKE_RM`，说明某个前置校验已被删除或放行。应当恢复对 `QMS_E2E_DB`、`PG*`、`QMS_HTTP_PORT`、`QMS_OBJECT_STORE_ROOT` 和 Web 目标白名单的检查。

## 结论

这套 IV 袋演示库灌库机制的核心价值不是模拟生产规模的数据迁移，而是在可重复、可回溯、可验证的环境中展示：

- 源系统事实只能通过平台公开 API 提交；
- 人工质量判断必须在 QMS 中登录账号并签署；
- 控制命令要等到 Outbox 回执后才算履行；
- 数据库命名、网络协议与运行环境三者缺一不可；
- 演示租户、文档编号、版本号与内容哈希共同组成运行时身份；
- 幂等键、`wx` 时钟、隔离 psql 环境变量与只读事务形成纵深防御；
- 最终验收由审计链、OQ、基因谱系和事件状态联合裁决。

运维时应始终按照 “准备孤立数据库 → 校验 demo 目标 → 灌库 → 核验结果 → 销毁演示库”的顺序执行，不修改契约边界，不复制历史幂等记录，也不把 DEMO_DATABASE_NAME 指向已有租户库。