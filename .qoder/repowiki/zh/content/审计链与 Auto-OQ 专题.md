# 审计链与 Auto-OQ 专题

<cite>
**本文引用的文件 **
- [audit.rs](file://crates/qms-kernel/src/audit.rs)
- [canonical.rs](file://crates/qms-kernel/src/canonical.rs)
- [audit_route.rs](file://crates/qms-api/src/routes/audit.rs)
- [outbox_worker.rs](file://crates/qms-api/src/outbox_worker.rs)
- [AuditVerifyPanel.tsx](file://apps/web/src/features/audit/AuditVerifyPanel.tsx)
- [AuditVerifyPanel.test.tsx](file://apps/web/src/features/audit/AuditVerifyPanel.test.tsx)
- [AutoOqPanel.tsx](file://apps/web/src/features/autooq/AutoOqPanel.tsx)
- [types.ts](file://apps/web/src/shared/types.ts)
- [audit_chain_test.rs](file://crates/qms-kernel/tests/audit_chain.rs)
- [object_records.sql](file://migrations/20261205000003_object_records.sql)
- [demo-sm3.mjs](file://scripts/demo-sm3.mjs)
</cite>

## 目录

1. [文档目的与设计边界](#文档目的与设计边界)
2. [项目结构中的审计证据位置](#项目结构中的审计证据位置)
3. [SM3 哈希链与 AuditEntry 追加写入设计](#sm3-哈希链与-auditentry-追加写入设计)
4. [审计链查询与验真流程](#审计链查询与验真流程)
5. [Auto-OQ 自动化证据任务](#auto-oq-自动化证据任务)
6. [前端 AuditVerifyPanel 的验真结果呈现](#前端-auditverifypanel-的验真结果呈现)
7. [哈希计算与 canonicalize 的关系](#哈希计算与-canonicalize-的关系)
8. [合规审查视角下的审计报告输出](#合规审查视角下的审计报告输出)
9. [依赖与组件关系分析](#依赖与组件关系分析)
10. [故障排查指南](#故障排查指南)
11. [性能考虑](#性能考虑)
12. [结论](#结论)

## 文档目的与设计边界

本专题说明该质量管理系统中审计不可变链与 Auto-OQ 自动验证证据的技术实现，以及它们在合规审计中应当如何被解释。

系统采用每租户独立的 SM3 哈希链。每个租户链通过序列号、前一条记录哈希和当前记录规范化内容链接。这样可以在数据库范围内发现对已记录条目的未同步篡改，但不能单独证明数据源头事实为真，也不能防御特权攻击者同时重写整条链。系统在审计导出和 Auto-OQ 报告中都显式记录了这一限制。

审计链负责“平台是否完整记录并一致链接已提交的审计条目”，它不是来源系统的业务认证。合规审查时，应将哈希链视为可重复计算的完整性证据，而把真实性责任保留给外部锚定、来源系统确认和人工判断。

**章节来源**
- [audit.rs:1-25](file://crates/qms-kernel/src/audit.rs#L1-L25)
- [audit_route.rs:1-25](file://crates/qms-api/src/routes/audit.rs#L1-L25)

## 项目结构中的审计证据位置

| 层次 | 主要职责 | 相关路径 |
|---|---|---|
| 内核层 | 定义 `AuditRecord`、生成区段初始哈希、将字段转换为可复现规范形式、执行链验证 | [audit.rs](file://crates/qms-kernel/src/audit.rs) |
| 内核层 | 提供确定性的 JSON 规范化器与 SM3 十六进制摘要函数 | [canonical.rs](file://crates/qms-kernel/src/canonical.rs) |
| API 路由层 | 暴露 `/api/v1/audit` 与 `/api/v1/audit/verify`，并在 Auto-OQ 任务中复用内核能力 | [audit_route.rs](file://crates/qms-api/src/routes/audit.rs) |
| 前台面板 | 展示链是否有效、已检查条目数、断裂序列号和原始局限说明 | [AuditVerifyPanel.tsx](file://apps/web/src/features/audit/AuditVerifyPanel.tsx) |
| Auto-OQ 面板 | 显示用例状态、黄金闭环步骤、提示与免责声明 | [AutoOqPanel.tsx](file://apps/web/src/features/autooq/AutoOqPanel.tsx) |
| 类型定义 | 声明前台接收的验证结果与报告字段结构 | [types.ts](file://apps/web/src/shared/types.ts) |
| 迁移文件 | 用行级安全与修订表体现对象记录的不可变历史思想 | [object_records.sql](file://migrations/20261205000003_object_records.sql) |
| 脚本与测试 | 提供独立 SM3 向量和审计链单元测试 | [demo-sm3.mjs](file://scripts/demo-sm3.mjs)、[audit_chain_test.rs](file://crates/qms-kernel/tests/audit_chain.rs) |

```mermaid
graph TB
    kernel_audit["内核审计模块<br/>SM3 链与验真"]
    kernel_canonical["内核规范化模块<br/>JSON 与哈希"]
    api_audit["API 审计路由<br/>查询与验真端点"]
    api_autooq["API Auto-OQ 入口"]
    verify_panel["审计验真面板"]
    auto_oq_panel["Auto-OQ 面板"]
    database["租户数据库"]
    worker["出站投递工作者"]
    
    api_audit --> kernel_audit
    api_audit --> database
    api_autooq --> kernel_audit
    api_autooq --> kernel_canonical
    api_autooq --> database
    api_autooq --> api_audit
    verify_panel --> api_audit
    auto_oq_panel --> api_autooq
    worker --> database
    kernel_canonical --> kernel_audit
```

**图表来源**
- [audit_route.rs:1-25](file://crates/qms-api/src/routes/audit.rs#L1-L25)
- [audit_route.rs:201-320](file://crates/qms-api/src/routes/audit.rs#L201-L320)
- [audit.rs:1-182](file://crates/qms-kernel/src/audit.rs#L1-L182)
- [canonical.rs:1-142](file://crates/qms-kernel/src/canonical.rs#L1-L142)
- [AuditVerifyPanel.tsx:1-42](file://apps/web/src/features/audit/AuditVerifyPanel.tsx#L1-L42)
- [AutoOqPanel.tsx:1-72](file://apps/web/src/features/autooq/AutoOqPanel.tsx#L1-L72)
- [outbox_worker.rs:1-60](file://crates/qms-api/src/outbox_worker.rs#L1-L60)

## SM3 哈希链与 AuditEntry 追加写入设计

### 审计记录的核心结构

单条审计记录至少包含：

- 唯一记录标识；
- 租户标识，用于保证每条链隔离；
- 单调递增序列号；
- 微秒级截断时间戳，避免 PostgreSQL `timestamptz` 往返后改变哈希；
- 操作者身份种类和编号；
- 动作名称和分类；
- 可选业务对象类型、编号、请求编号及相关编号；
- JSON 负载；
- 前一条记录的哈希；
- 自身记录哈希。

`AuditRecord::new` 在构造阶段即把前一条哈希纳入规范内容，再计算 `record_hash`。因此每次修改字段后都必须重新计算哈希，否则后续链接会被判错。

### 追加写入模型

系统没有使用传统的主键自增作为链序，而是通过显式 `seq` 与 `prev_hash` 共同决定顺序。读取时按 `tenant_id` 过滤并按 `seq` 降序列出最新条目，验真时从第 1 个条目开始按升序逐项验证。这种设计使删除、重排或替换某条记录都会破坏后继记录链。

### 初始化链段哈希

每个租户的链从一个由租户 UUID 推导出的固定字符串派生哈希开始。`genesis_hash` 把固定前缀与租户 ID 组合后再做 SM3 哈希，长度是固定的 64 位小写十六进制。不同租户的初始哈希必须不同，否则会失去多租户隔离语义。

### 与对象记录版本控制的对应关系

对象记录迁移文件没有直接描述审计表，但体现了同一类追加历史范式：一条主记录维护最新版本，所有历史保存在带版本号且具备 `(object_record_id, version)` 唯一约束的修订表中。这与审计链的“序列号 + 前一哈希”思路互补——对象版本控制适合业务记录生命周期，审计链适合全量操作轨迹的可复核性。

| 要素 | 审计链 | 对象记录版本表 |
|---|---|---|
| 主索引键 | 物理主键 | 对象记录主键 |
| 排序键 | `seq` | `version` |
| 版本绑定 | `prev_hash` | 父对象外键加版本号唯一约束 |
| 租户隔离 | SQL 条件查询配合应用层租户上下文 | 迁移中启用行级安全策略 |
| 防篡改机制 | SM3 前后项链接 | 修订表只追加、禁止重复版本 |
| 合规价值 | 审计轨迹可独立校验 | 业务变更记录可溯源 |

**章节来源**
- [audit.rs:25-120](file://crates/qms-kernel/src/audit.rs#L25-L120)
- [object_records.sql:1-52](file://migrations/20261205000003_object_records.sql#L1-L52)

## 审计链查询与验真流程

### `/api/v1/audit` 查询接口

`list_audit` 接受可选分页上限，默认值较小，最大支持到 5000 条。调用方通过 `limit` 查询参数控制返回规模。服务端先开启事务，按租户查询最近条目，按 `seq` 倒序取出指定数量，再提交事务并映射成统一 JSON 结构。

响应对象包含全部链路字段：

| 字段 | 含义 |
|---|---|
| `id` | 记录主键 |
| `tenant_id` | 租户 ID |
| `seq` | 链内序列号 |
| `occurred_at` | 发生时间 |
| `actor_kind` | 操作者身份种类 |
| `actor_id` | 操作者标识 |
| `action` | 动作名 |
| `category` | 分类 |
| `object_type` | 关联对象类型 |
| `object_id` | 关联对象 ID |
| `request_id` | 请求追踪编号 |
| `correlation_id` | 相关性编号 |
| `payload` | 扩展负载 |
| `prev_hash` | 前条哈希 |
| `record_hash` | 本条哈希 |

由于列表响应按 `seq` 降序输出，客户端若需要自行验真，应先在本地把结果按 `seq` 升序排序，再交给内核验真逻辑处理。

### `/api/v1/audit/verify` 验真接口

验真端点不接收任何业务参数，仅基于当前租户上下文加载整条链，然后调用内核的 `verify_chain`。其典型响应字段如下：

| 字段 | 含义 |
|---|---|
| `valid` | 整条链是否通过连续验证 |
| `checked` | 已成功验证的记录数量 |
| `broken_at_seq` | 发现异常时的目标序列号 |
| `reason` | 人类可读原因 |
| `limitation` | SM3 链不能替代来源真实性验证的说明 |
| `tenant_id` | 被验证的租户 ID |

### 验真时序

```mermaid
sequenceDiagram
    participant 前端 as "前端"
    participant audit_api as "审计路由"
    participant db as "租户数据库"
    participant chain as "内核链验真"

    前端->>audit_api: "GET /api/v1/audit/verify"
    audit_api->>db: "按租户载入审计链"
    db-->>audit_api: "升序排列的 AuditRecord"
    audit_api->>chain: "传入租户 ID 与记录数组"
    chain->>chain: "从租户创世哈希开始逐项比对 prev_hash"
    chain->>chain: "规范化字段后重算 record_hash"
    chain-->>audit_api: "ChainVerification 结果"
    audit_api-->>前端: "valid、checked、broken_at_seq、reason、limitation、tenant_id"
```

**图表来源**
- [audit_route.rs:60-125](file://crates/qms-api/src/routes/audit.rs#L60-L125)
- [audit.rs:125-182](file://crates/qms-kernel/src/audit.rs#L125-L182)

### 验真算法逻辑

`verify_chain` 以租户创世哈希作为期望的前项哈希，逐条验证三项内容：

1. `seq` 是否严格从 1 递增；
2. 当前记录的 `prev_hash` 是否等于上一条的实际 `record_hash`；
3. 当前记录的 `record_hash` 是否等于对其规范化字段和前项哈希重新计算的 SM3 哈希。

任一失败都会立即返回断裂位置和原因，不再继续向后扫描。成功结束时返回实际通过的数量和空断裂信息。

```mermaid
flowchart TD
    Start["进入验真"] --> ExpectGenesis["取租户创世哈希作为期望的前项哈希"]
    ExpectGenesis --> NextRecord["按 seq 升序取下一条记录"]
    NextRecord --> SequenceCheck{"seq 是否连续递增？"}
    SequenceCheck -->|否| FailSequence["返回断裂位置与序号错误"]
    SequenceCheck -->|是| PrevHashCheck{"prev_hash 是否与上一条相符？"}
    PrevHashCheck -->|否| FailPrev["返回断裂位置与前项哈希错误"]
    PrevHashCheck -->|是| CanonicalCheck{"规范化并重算哈希是否匹配？"}
    CanonicalCheck -->|否| FailDigest["返回断裂位置与哈希不一致"]
    CanonicalCheck -->|是| UpdateNext["更新期望前项哈希并计数"]
    UpdateNext --> HasMore{"是否还有记录？"}
    HasMore -->|是| NextRecord
    HasMore -->|否| Success["返回 valid 为 true 及检查数"]
    FailSequence --> End["结束"]
    FailPrev --> End
    FailDigest --> End
    Success --> End
```

**图表来源**
- [audit.rs:125-182](file://crates/qms-kernel/src/audit.rs#L125-L182)

**章节来源**
- [audit_route.rs:40-125](file://crates/qms-api/src/routes/audit.rs#L40-L125)
- [audit.rs:125-182](file://crates/qms-kernel/src/audit.rs#L125-L182)

## Auto-OQ 自动化证据任务

### `/api/v1/auto-oq/run` 的任务目标

Auto-OQ 是一个确定性自检接口，不是认证，也不是监管确认。它的目标是运行一组可以复现实验环境行为的技术检查，并为每一次检查输出原因和测量值。

### 基础检查项

服务端首先构造一个模拟的 QA 管理员角色，以固定参数执行两次相同的状态机迁移，要求两者结果完全一致。该检查名为 `KERNEL_FSM_DETERMINISM`。

随后，Auto-OQ 在同一租户之外创建一个临时探针租户，构造两条审计记录，形成完整链。接着复制第一条记录并把负载改为虚假值，再次验真。预期结果是原链通过验证，被篡改链在第 1 条即检测到断裂。该项检查覆盖了 `KERNEL_AUDIT_CHAIN_SELF_TEST`。

第三个检查验证回收分发的平衡公式：总数量减去各互斥类别分配之和应为零；存在无法解释差异时应拒绝。

第四个检查探测数据库中启用的行级安全表和策略数量，确保多租户隔离处于启用状态。

第五个检查直接对当前租户的审计链执行真实验真，并命名为 `TENANT_AUDIT_CHAIN_VERIFIED`。

### 黄金闭环步骤

Auto-OQ 在基础检查之后运行一个六步黄金闭环，每一步都带有机器可读的自测条件和一个面向租户的真实数据快照。

| 步骤 | 名称 | 自测内容 | 真实数据测量 |
|---|---|---|---|
| A | 引用拒收 | AI 草稿缺少引用、引用解析失败、引用非适用时被拒 | AI 草稿数量和未引用草稿数量 |
| B | 幂等 | 方法、路径、载荷相同时指纹相同，其他输入指纹不同 | 幂等键总数、未设置指纹数和非法指纹数 |
| C | G3 拒绝 | Agent 签名被拒绝、G2 人员也被拒绝，只有 G3 人员允许 | 特定审计拒绝计数 |
| D | 人签事务 | 签名者种类必须是人，签名绑定记录版本摘要 | 签名总数和非人类、未绑定、孤立签名计数 |
| E | 篡改检出 | 探针完整链通过，被篡改链被定位 | 探针检测标志 |
| F | 自动测试报告 | 报告本身输出证据与局限 | 已通过检查数和总检查数 |

```mermaid
flowchart LR
    A["步骤 A 引用拒收"] --> B["步骤 B 幂等"]
    B --> C["步骤 C G3 拒绝"]
    C --> D["步骤 D 人签事务"]
    D --> E["步骤 E 篡改检出"]
    E --> F["步骤 F 自动测试报告"]
```

**图表来源**
- [audit_route.rs:320-568](file://crates/qms-api/src/routes/audit.rs#L320-L568)

### Auto-OQ 响应结构

| 字段 | 含义 |
|---|---|
| `disclaimer` | 明确这是自动化测试证据，不构成认证、验证或监管确认 |
| `generated_at` | 报告生成时间 |
| `tenant_id` | 被测租户 |
| `checks` | 基础检查结果，每项含 id、result 和 detail |
| `passed` | 基础检查通过数 |
| `total` | 基础检查总数 |
| `golden_loop` | A 到 F 的步骤清单 |
| `golden_loop_passed` | 黄金闭环通过数 |
| `golden_loop_total` | 黄金闭环总数 |
| `golden_loop_note` | 说明技术闭环不能替代五条真实数据验收门禁 |
| `substitutes_for_customer_acceptance` | 固定为 false |
| `limitation` | SM3 链审计局限说明 |

### Auto-OQ 与审计链的关系

Auto-OQ 并不是审计数据的生产服务，而是审计数据的“自我复核服务”。它在运行时构建内存中的审计记录，调用 `verify_chain` 观察行为一致性，并通过 `TENANT_AUDIT_CHAIN_VERIFIED` 把对数据库真实链的验真结果也纳入证据。

### Auto-OQ 与后台工作者的分工

出站投递工作者处理的是源系统命令投递、租约、重试和死信队列，它并不直接实现 Auto-OQ。Auto-OQ 负责质量门和业务规则复测，工作者负责控制命令交付的可靠性。二者都通过 `append_audit` 或事务边界写入审计信息，从而把各自的行为接入审计链。

**章节来源**
- [audit_route.rs:125-320](file://crates/qms-api/src/routes/audit.rs#L125-L320)
- [audit_route.rs:320-568](file://crates/qms-api/src/routes/audit.rs#L320-L568)
- [outbox_worker.rs:1-60](file://crates/qms-api/src/outbox_worker.rs#L1-L60)

## 前端 AuditVerifyPanel 的验真结果呈现

### 组件属性

`AuditVerifyPanel` 接收三项属性：

| 属性 | 含义 |
|---|---|
| `pending` | 是否正在发起验真，控制按钮禁用状态 |
| `result` | 验真结果对象，或尚未验真时为 null |
| `onVerify` | 点击按钮时触发的回调 |

### 结果分支

组件根据 `result` 是否存在分为三种呈现：

1. `result` 为 `null`：显示尚未验真的提示信息；
2. `result.valid` 为 `true`：显示链完整提示、已核验行数，以及在存在终端哈希时显示哈希；
3. `result.valid` 为 `false`：以告警元素显示篡改检测，提示断裂序列号、已核验行数，并在存在终端哈希时显示哈希。

无论哪种分支，组件都展示原始的局限说明文本。这一点很重要：界面只翻译用户可见标签，不翻译技术限制声明。

### 国际化与原始文本保留

测试用例覆盖三条关键路径：失败分支应显示“检测到篡改”，切换语言后仍然显示相同的数字、哈希和技术限制原文；通过分支应显示链完整和已校验行数；尚未验真时不得出现结论。

```mermaid
stateDiagram-v2
    [*] --> 等待验真
    等待验真 --> 加载中 : "单击验真按钮"
    加载中 --> 验证通过 : "后端返回 valid 为 true"
    加载中 --> 发现篡改 : "后端返回 valid 为 false"
    验证通过 --> 等待验真 : "再次触发验真"
    发现篡改 --> 等待验真 : "再次触发验真"
```

**图表来源**
- [AuditVerifyPanel.tsx:1-42](file://apps/web/src/features/audit/AuditVerifyPanel.tsx#L1-L42)
- [AuditVerifyPanel.test.tsx:1-73](file://apps/web/src/features/audit/AuditVerifyPanel.test.tsx#L1-L73)

**章节来源**
- [AuditVerifyPanel.tsx:1-42](file://apps/web/src/features/audit/AuditVerifyPanel.tsx#L1-L42)
- [AuditVerifyPanel.test.tsx:1-73](file://apps/web/src/features/audit/AuditVerifyPanel.test.tsx#L1-L73)

## 哈希计算与 canonicalize 的关系

### 为什么必须使用规范化 JSON

PostgreSQL 的 `jsonb` 不会保留用户输入的空白字符，也可能以不同二进制形式表示相同的 JSON 结构。如果审计哈希直接对数据库存储字节或任意序列化顺序计算，同一业务记录在不同时间、不同读写路径下会产生不同哈希，链就会在无篡改的情况下断裂。

`canonicalize` 解决了这个问题。它保证对象键按字典序展开、不输出无意义空白，并对数值进行严格判定。浮点数被显式拒绝，因为 `jsonb` 可能丢失精确浮点十进制形式，一旦出现漂移就会破坏整个哈希链。整数则通过 Rust 的 `i64`/`u64` 判别后稳定输出。

### 哈希计算公式

单条记录的哈希不是普通字段摘要，而是两个部分的组合：

1. 上一条记录的 `prev_hash`；
2. 当前记录的规范化 JSON 字符串。

这两个字节序列拼合后做 SM3 哈希，得到新的 `record_hash`。因此更改中间任一条记录的所有下游记录都会因 `prev_hash` 失配而被检测出来。

### 规范化过程细节

`write_canonical` 对以下类型分别处理：

| 输入类型 | 处理方式 |
|---|---|
| `null` | 输出字面量 |
| 布尔值 | 输出 `true` 或 `false` |
| 有符号与无符号整数 | 输出十进制字符串 |
| 浮点数 | 返回规范化错误 |
| 非标数值 | 返回不支持的错误 |
| 字符串 | 进行 JSON 双引号转义 |
| 数组 | 按顺序递归序列化 |
| 对象 | 按键排序后递归序列化 |

这保证了 Rust 进程内部生成的 JSON 与 `json!` 宏产生的 JSON 之间保持稳定等价。

### SM3 向量的跨语言一致性

内核代码中有一个针对 ASCII abc 的 SM3 向量测试，JavaScript 演示脚本也实现了完整的块扩展、压缩循环和位运算。两者输出相同 64 位小写十六进制字符串。这个向量使得外部审计脚本可以用纯 JavaScript 复现链段哈希，便于第三方验证程序参与合规检查。

```mermaid
flowchart TD
    Record["审计记录字段"] --> BuildJson["构建字段 JSON"]
    BuildJson --> Canonical["canonicalize 规范化"]
    Canonical --> RejectFloat{"是否含浮点数？"}
    RejectFloat -->|是| Error["返回规范化错误"]
    RejectFloat -->|否| JoinPrev["拼接 prev_hash"]
    JoinPrev --> Sm3["SM3 摘要"]
    Sm3 --> Hex["十六进制输出"]
    Hex --> RecordHash["record_hash"]
```

**图表来源**
- [canonical.rs:1-142](file://crates/qms-kernel/src/canonical.rs#L1-L142)
- [audit.rs:70-120](file://crates/qms-kernel/src/audit.rs#L70-L120)
- [demo-sm3.mjs:1-76](file://scripts/demo-sm3.mjs#L1-L76)

**章节来源**
- [canonical.rs:1-142](file://crates/qms-kernel/src/canonical.rs#L1-L142)
- [audit.rs:70-120](file://crates/qms-kernel/src/audit.rs#L70-L120)
- [demo-sm3.mjs:1-76](file://scripts/demo-sm3.mjs#L1-L76)

## 合规审查视角下的审计报告输出

### 两份互补的报告

| 报告 | 提供者 | 主要用途 |
|---|---|---|
| 审计链报告 | `/api/v1/audit/verify` | 证明租户链的哈希连续性和内容一致性 |
| Auto-OQ 报告 | `/api/v1/auto-oq/run` | 证明文件系统、引用规则、幂等、授权阈值、签名行为和审计链自检行为 |

### 审计报告的强制披露项

审计验真响应必须包含 `limitation`。该说明指出：SM3 链只能检测对已记录条目的未同步变更，不能证明来源事实为真，也不能防止特权攻击者在缺乏外部锚定的情况下改写或重建整条链。

### 黄金闭环的合规解释

A 到 F 的黄金闭环是技术测试证据，不应与客户真实数据验收混为一谈。`golden_loop_note` 明确说明它不能替代计划中的五条真实数据验收门禁，后者仍需要客户自己的批次、环境、样品、负责人和签字确认。

### 证据归档建议

| 归档对象 | 保存要点 |
|---|---|
| `/api/v1/audit/verify` 响应 | 保存 `tenant_id`、`generated_at`、`valid`、`checked`、`broken_at_seq`、`reason` 和 `limitation` |
| Auto-OQ 响应 | 保存完整 `golden_loop`，不仅要看 `passed` 总和 |
| 断裂明细 | 保存 `broken_at_seq` 对应的具体审计记录，尤其检查 `prev_hash` 和 `record_hash` |
| SM3 向量参考 | 保存 `abc` 的预期值，作为跨语言哈希对照基线 |
| 外部锚定 | 如企业另有区块链、电子签章存证或审计日志仓库，应建立链接而非替代关系 |

### 审计缺陷的常见合规判断

| 现象 | 可能的技术含义 | 合规处置 |
|---|---|---|
| `broken_at_seq` 指向第一条 | 租户创世哈希不匹配，通常表示拿错了租户链 | 退回给运维核对租户 ID |
| `reason` 提示 `prev_hash` 不匹配 | 链条中间某条记录被修改或被插入 | 对比相邻记录的 `record_hash`，定位最早断裂点 |
| `reason` 提示 `record_hash` 不匹配 | 字段或 `prev_hash` 变化导致记录摘要不一致 | 从断裂点起重建链段 |
| 规范化失败 | 负载中包含浮点数或其他不受支持数字类型 | 修复上游记录建模，不要在审计负载中使用浮点 |
| 链整体通过但仍怀疑篡改 | 特权攻击者可同时重算整条链 | 引入外部锚定和来源系统回执 |

**章节来源**
- [audit_route.rs:90-125](file://crates/qms-api/src/routes/audit.rs#L90-L125)
- [audit_route.rs:290-335](file://crates/qms-api/src/routes/audit.rs#L290-L335)
- [audit.rs:1-25](file://crates/qms-kernel/src/audit.rs#L1-L25)

## 依赖与组件关系分析

### 运行时调用关系

```mermaid
classDiagram
    class AuditRoute {
        +list_audit()
        +verify_audit()
        +auto_oq()
        +golden_loop()
    }

    class AuditKernel {
        +AuditRecord
        +genesis_hash()
        +verify_chain()
        +AUDIT_LIMITATION_NOTE
    }

    class Canonical {
        +canonicalize()
        +sm3_hex()
        +digest_value()
    }

    class AuditVerifyPanel {
        +props.pending
        +props.result
        +props.onVerify()
    }

    class AutoOqPanel {
        +props.pending
        +props.report
        +props.onRun()
    }

    AuditRoute --> AuditKernel : "导入"
    AuditKernel --> Canonical : "使用规范化与摘要"
    AuditVerifyPanel --> AuditRoute : "调用验真相关接口"
    AutoOqPanel --> AuditRoute : "调用 Auto-OQ 接口"
```

**图表来源**
- [audit_route.rs:1-25](file://crates/qms-api/src/routes/audit.rs#L1-L25)
- [audit.rs:25-120](file://crates/qms-kernel/src/audit.rs#L25-L120)
- [canonical.rs:1-142](file://crates/qms-kernel/src/canonical.rs#L1-L142)
- [AuditVerifyPanel.tsx:1-42](file://apps/web/src/features/audit/AuditVerifyPanel.tsx#L1-L42)
- [AutoOqPanel.tsx:1-72](file://apps/web/src/features/autooq/AutoOqPanel.tsx#L1-L72)

### 组件耦合评价

- 内核模块只依赖 Rust 生态库，不含 HTTP 细节，因此可以被 API 服务和 Auto-OQ 共同复用。
- API 路由层依赖内核模块和 SQL 数据访问逻辑。
- 前端面板与后端通过 REST 数据契约解耦，测试只依赖 React Rendering 与用户事件。
- 规范化模块与 SM3 摘要模块高度内聚，共同保证跨语言哈希稳定性。
- 前端类型定义与后端响应结构需要同步演进，新增字段应在接口侧增加校验或使用前端类型保护。

### 测试覆盖情况

内核测试覆盖了创世哈希租户唯一性、完整链验证、异租户链失败、负载篡改、动作篡改、记录删除、记录重排、单条记录重新哈希但未重建链的情况、空链有效性，以及限制说明的文字要素。前端测试覆盖了通过分支、失败分支、语言和原始文本保留，以及未验真状态。

**章节来源**
- [audit_chain_test.rs:1-131](file://crates/qms-kernel/tests/audit_chain.rs#L1-L131)
- [AuditVerifyPanel.test.tsx:1-73](file://apps/web/src/features/audit/AuditVerifyPanel.test.tsx#L1-L73)

## 故障排查指南

### 验真立即报断裂

| 原因 | 检查方式 | 处理 |
|---|---|---|
| 序列号不连续 | 查看 `broken_at_seq` 处的 `seq` 字段 | 确认没有跳过或并发写入导致缺失 |
| `prev_hash` 不一致 | 检查断裂点的 `prev_hash` 和上一条 `record_hash` | 从断点向前回溯记录 |
| `record_hash` 不一致 | 用同版本 `canonicalize` 重新计算记录内容 | 排除 payload 含浮点数或不稳定字段 |
| 租户链错位 | 比较 `tenant_id` 与 `genesis_hash` 预期 | 恢复正确的租户上下文 |
| 前端传参未按 `seq` 升序排序 | 对列表返回结果先排序再验真 | 调整客户端数据处理流程 |

### 审计导出过多或过慢

`/api/v1/audit` 默认可获取 200 条，最多 5000 条。如果导出场景需要更大批量，应先确认数据库索引和查询计划，再通过限流与分页策略分批拉取。审计表上有租户和序列号维度，但实际 SQL 查询按 `tenant_id` 加 `seq DESC LIMIT N` 执行。

### Auto-OQ 报告出现意外失败

黄金闭环每一步都有机器可读的 `self_test_passed`、`measurements` 和最终 `result`。优先检查：

1. A 步骤是否仍有 AI 草稿缺少引用；
2. B 步骤是否存在长度为非 64 的幂等键；
3. C 步骤中是否有异常高的 agent 签名拒绝；
4. D 步骤是否存在非人类签名、空摘要签名或未关联审计记录的签名；
5. E 步骤探针检测是否被阻断；
6. F 步骤基础检查是否全部通过。

`golden_loop_note` 提醒：即使全部通过，也不代表客户真实验收已完成。

### 审计链通过但仍需加强信任

SM3 链不是权威来源证明。如需更高层级的信任，应结合：

- 来源系统写入回执；
- 外部审计日志或不可篡改存证；
- 定期离线下载整条链并锚定；
- 对特权账号访问数据库的操作附加外部审计标记；
- 对审计负载中的敏感字段做字段级脱敏，避免把明文凭证写入哈希前可观测对象。

**章节来源**
- [audit_route.rs:60-125](file://crates/qms-api/src/routes/audit.rs#L60-L125)
- [audit_route.rs:290-568](file://crates/qms-api/src/routes/audit.rs#L290-L568)
- [audit.rs:125-182](file://crates/qms-kernel/src/audit.rs#L125-L182)

## 性能考虑

1. 审计链验真需要按 `seq` 升序遍历租户的全部记录，时间复杂度约为 O(n)，空间复杂度取决于加载后的记录数组。租户级别的数据规模直接影响单次验真成本。
2. 每次 `record_hash` 都要构造 JSON 并跑一遍 `canonicalize`，因此频繁创建记录时会带来额外 CPU 开销。建议在应用层缓存稳定的业务负载，不要在负载中放入巨大日志。
3. 规范化会拒绝浮点数，这对审计数据安全是加分项，但也意味着上游如果使用了浮点数建模，必须在入库前转为整数单位或明确接受的数值类型。
4. 列表接口有固定上限，可以避免一次性拉取大租户的全量链；Auto-OQ 的金银闭环还会执行若干统计查询，不适合在高频 UI 操作中循环调用。
5. 审计导出应结合分页、租户隔离和审计窗口缩小范围，避免长期持有大量连接和事务。

## 结论

SM3 审计链提供了低成本、可重复的链内完整性证据：只要序列号、前项哈希和记录哈希三者连续，就可以确定至少有一条记录的内容或链接被改动。它适用于日常自检、问题定位和合规审计的完整性核验。

Auto-OQ 在此基础上把状态机确定性、引用规则、幂等、权限阈值、签名行为和租户审计链整合成一份结构化报告。它帮助开发者和审计人员在部署变更时快速发现回归，但它明确声明自己不是认证或监管确认。

最稳健的合规实践是把这条链视为证据链中的一环：用规范化与 SM3 保证链可复现，用租户隔离保证链可识别，用 Auto-OQ 保证业务规则可自检，再用来源回执、外部锚定和人工评审共同承担真实性的最终责任。