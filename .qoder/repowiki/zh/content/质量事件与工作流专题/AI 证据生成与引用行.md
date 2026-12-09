# AI 证据生成与引用行

<cite>
**本文档引用的文件**
- [ai_evidence.rs](file://crates/qms-kernel/src/ai_evidence.rs)
- [evidence.rs](file://crates/qms-kernel/src/evidence.rs)
- [events.rs](file://crates/qms-api/src/routes/events.rs)
- [ai_generation 表迁移](file://migrations/20261206000024_ai_generation_evidence.sql)
- [qmsData.ts](file://apps/web/src/shared/api/qmsData.ts)
- [types.ts](file://apps/web/src/shared/types.ts)
- [EvidenceRefRows.tsx](file://apps/web/src/shared/components/EvidenceRefRows.tsx)
- [事件本地化文案](file://apps/web/src/shared/locales/events.ts)
- [AI 证据集成测试](file://crates/qms-api/tests/ai_evidence.rs)
</cite>

## 目录

1. [文档目标与范围](#文档目标与范围)
2. [AI 证据模型：输入、切片与验证](#ai-证据模型输入切片与验证)
3. [证据快照引用与不可变指针](#证据快照引用与不可变指针)
4. [AI 生成触发入口](#ai-生成触发入口)
5. [证据回放接口](#证据回放接口)
6. [前端证据引用行组件](#前端证据引用行组件)
7. [数据流与时序](#数据流与时序)
8. [与原业务事实的可追溯性关系](#与原业务事实的可追溯性关系)
9. [API 请求体与响应结构示例](#api-请求体与响应结构示例)
10. [常见问题与处理策略](#常见问题与处理策略)
11. [架构总览图](#架构总览图)

### 文档目标与范围

本文聚焦质量事件工作区中由智能体生成的“证据”，以及前端用于填写、提交和审计可回放证据的机制。它覆盖以下对象：

| 主题 | 所在位置 | 主要责任 |
|---|---|---|
| AI 证据数据结构 | `crates/qms-kernel/src/ai_evidence.rs` | 定义生成时使用的模型、提示版本、输入与检索片段，并校验完整记录条件 |
| 证据指针 | `crates/qms-kernel/src/evidence.rs` | 定义证据引用的类型、标识、版本与负载哈希 |
| 智能体草稿写入 | `crates/qms-api/src/routes/events.rs` | 解析 `ai_generation`，校验并持久化到独立表，同时创建质量事件 |
| 回放读取 | `crates/qms-api/src/routes/events.rs` | 按租户隔离读出历史生成上下文，不重新调用模型 |
| 引用行表单 | `apps/web/src/shared/components/EvidenceRefRows.tsx` | 列出、新增、删除、清理并转换为服务端所需的证据引用列表 |
| 服务端 API 适配层 | `apps/web/src/shared/api/qmsData.ts` | 将前端证据引用数组映射为服务端的证据引用线 |
| 数据模型 | `apps/web/src/shared/types.ts` | 声明 `EvidenceRefInput` 等前后端共用类型 |
| 行为验收 | `crates/qms-api/tests/ai_evidence.rs` | 约束缺失证据时的错误码与回放响应结构 |

本专题不讨论具体自然语言模型的实现，只记录平台如何保存生成上下文、如何要求草稿携带证据，以及如何回放这些上下文以供审计。

**章节来源**
- [ai_evidence.rs:1-79](file://crates/qms-kernel/src/ai_evidence.rs#L1-L79)
- [evidence.rs:1-17](file://crates/qms-kernel/src/evidence.rs#L1-L17)
- [events.rs:21-760](file://crates/qms-api/src/routes/events.rs#L21-L760)
- [qmsData.ts:30-380](file://apps/web/src/shared/api/qmsData.ts#L30-L380)

### AI 证据模型：输入、切片与验证

智能体生成并不只是保存结果文本；平台把“这次生成到底用了什么”当作审计关键数据。核心结构是 `AiGeneration`：

| 字段 | 含义 | 约束 |
|---|---|---|
| `model` | 运行智能体的模型名称或版本 | 不能为空 |
| `prompt_version` | 所用提示词版本 | 不能为空 |
| `input` | 智能体收到的输入摘要 | 不能为空 |
| `rag_slices` | 检索增强的切片列表 | 每个切片的来源与正文都不能为空 |

每个检索切片都包含 `source` 和 `text`。这种设计允许审计人员看到：智能体在处理某条质量事件时，从哪个受控文档、哪份源记录或其他证据来源中读取了哪些内容。

校验函数 `validate_ai_generation` 确保任何进入系统的生成记录都具备基本完整性。若缺少模型、提示版本、输入，或者某个检索切片没有来源或正文，就会返回具体的证据错误码。错误类型包括：

| 错误码 | 用途 |
|---|---|
| `AI_MODEL_REQUIRED` | 未提供有效的模型 |
| `AI_PROMPT_VERSION_REQUIRED` | 未提供有效的提示版本 |
| `AI_INPUT_REQUIRED` | 未提供有效的生成输入 |
| `AI_RAG_SLICE_SOURCE_REQUIRED` | 检索切片缺少来源 |
| `AI_RAG_SLICE_TEXT_REQUIRED` | 检索切片缺少正文 |

这一层位于内核模块，因此 API 路由只需要把它映射成统一的 `UNPROCESSABLE_ENTITY` 响应。它的语义不是“模型是否可用”，而是“这次生成能否被完整复现”。

```mermaid
classDiagram
    class AiGeneration {
        +string model
        +string prompt_version
        +string input
        +RagSlice[] rag_slices
    }

    class RagSlice {
        +string source
        +string text
    }

    class AiEvidenceError {
        +ModelRequired
        +PromptVersionRequired
        +InputRequired
        +SliceSourceRequired
        +SliceTextRequired
        +as_str() string
        +message() string
    }

    class EvidenceRef {
        +RefType ref_type
        +Uuid ref_id
        +String version
        +payload_hash : Option~String~
    }

    AiGeneration --> RagSlice : "包含"
    EvidenceRef --> RefType : "使用"
```

**图表来源**
- [ai_evidence.rs:8-79](file://crates/qms-kernel/src/ai_evidence.rs#L8-L79)
- [evidence.rs:10-17](file://crates/qms-kernel/src/evidence.rs#L10-L17)

**章节来源**
- [ai_evidence.rs:1-79](file://crates/qms-kernel/src/ai_evidence.rs#L1-L79)

### 证据快照引用与不可变指针

`EvidenceRef` 表示一个“指向固定时间点上证据对象的引用”，其设计重点不在存储证据全文，而在说明证据的类型、标识与版本号：

| 字段 | 含义 |
|---|---|
| `ref_type` | 引用对象类型，例如来源记录版本、受控文档或证据快照 |
| `ref_id` | 被引用对象的主标识 |
| `version` | 该引用所对应的具体版本 |
| `payload_hash` | 可选的负载哈希，可用于检测底层负载是否发生变化 |

代码中的注释明确说明这是“对不可变证据对象的带版本指针”。因此，证据版本不一致的典型场景是：

1. 引用仍然指向旧版本；
2. 底层记录已被更新并产生新版本；
3. 引用需要人工判断是继续使用旧版本作为历史证据，还是补充新版本作为新事实。

当前 `EvidenceRef` 结构本身不负责强制“必须存在”，但引用中的版本信息与 `payload_hash` 共同构成断言基础：审计可以比较记录的当前状态、引用版本与负载哈希，从而确认引用是否仍然对应同一段不可变证据。

**章节来源**
- [evidence.rs:1-17](file://crates/qms-kernel/src/evidence.rs#L1-L17)

### AI 生成触发入口

真正创建智能体草稿的 HTTP 入口是 `POST /api/v1/events/drafts`。它在以下阶段处理 AI 证据：

1. 检查调用者是否拥有 `CreateAiDraft` 权限。
2. 解析标题、描述、严重级别、站点标识、对象特征引用及载荷。
3. 校验引用是否存在、是否适用。
4. 解析并校验 `ai_generation`。
5. 评估证据是否满足关闭条件。
6. 在真实写入时插入质量事件，再插入生成上下文。
7. 记录审核项并发布外部消息。

`parse_ai_generation` 的行为很严格：如果请求体中没有 `ai_generation` 字段，会直接返回 `AI_GENERATION_EVIDENCE_REQUIRED`。随后反序列化为 `AiGeneration`，再由内核校验模型、提示版本、输入与检索切片。只有全部通过，才会继续完成事务。

这意味着：**智能体草稿不能以“先写草稿、事后补证据”的方式绕过必填校验**。审计需要的最小上下文在写入事务前就必须完整。

```mermaid
flowchart TD
    Start["收到 POST /events/drafts"] --> Auth["校验 CreateAiDraft 权限"]
    Auth --> Parse["解析标题、严重级别、站点与引用"]
    Parse --> CitationCheck{"引用校验通过？"}
    CitationCheck -->|"否"| CitationError["返回引用相关错误"]
    CitationCheck --> ParseGen["解析 ai_generation"]
    ParseGen --> GenExists{"存在 ai_generation？"}
    GenExists -->|"否"| MissingError["返回 AI_GENERATION_EVIDENCE_REQUIRED"]
    GenExists --> GenValid{"模型、提示版本、输入、切片有效？"}
    GenValid -->|"否"| ValidationError["返回对应 AI_* 错误码"]
    GenValid --> Closure["评估证据是否阻断关闭"]
    Closure --> DryRun{"是否为 dry_run？"}
    DryRun -->|"是"| Preview["返回预览但不落库"]
    DryRun -->|"否"| WriteEvent["写入质量事件"]
    WriteEvent --> WriteGeneration["写入 ai_generations"]
    WriteGeneration --> Audit["记录审核项"]
    Audit --> Publish["发布外部消息"]
    Publish --> Result["返回已创建事件"]
```

**图表来源**
- [events.rs:544-760](file://crates/qms-api/src/routes/events.rs#L544-L760)

**章节来源**
- [events.rs:544-760](file://crates/qms-api/src/routes/events.rs#L544-L760)
- [ai_evidence.rs:44-79](file://crates/qms-kernel/src/ai_evidence.rs#L44-L79)
- [ai_evidence.rs:1-12](file://crates/qms-kernel/src/ai_evidence.rs#L1-L12)

### 证据回放接口

`GET /api/v1/events/:id/ai-generation` 是一个只读回放接口。它的设计目标是“原样取出审计所需上下文”，而不重新执行模型、提示或检索过程。

接口查询条件是租户 ID 与事件 ID：

- 找到记录则返回结构化 JSON；
- 找不到记录则返回 `AI_GENERATION_NOT_FOUND`；
- 跨租户访问会被数据库行级安全与租户隔离阻止，最终表现为 `NOT_FOUND`。

返回字段包括：

| 字段 | 含义 |
|---|---|
| `id` | AI 生成上下文主键 |
| `event_id` | 关联的质量事件 |
| `actor_id` | 发起方标识 |
| `actor_kind` | `HUMAN`、`AGENT` 或 `SYSTEM` |
| `model` | 使用的模型 |
| `prompt_version` | 使用的提示版本 |
| `input` | 生成输入 |
| `rag_slices` | 检索切片数组 |
| `created_at` | 生成上下文写入时间戳 |

持久化表结构要求每项生成都落在 `(tenant_id, event_id)` 唯一约束下，因此同一质量事件的历史生成信息不会因重复提交而无限增长。表还提供 `model`、`prompt_version` 和 `input` 的空值长度检查，使数据库成为第二道空内容防线。

**章节来源**
- [events.rs:1000-1040](file://crates/qms-api/src/routes/events.rs#L1000-L1040)
- [ai_generation 表迁移:1-25](file://migrations/20261206000024_ai_generation_evidence.sql#L1-L25)
- [AI 证据集成测试:100-159](file://crates/qms-api/tests/ai_evidence.rs#L100-L159)

### 前端证据引用行组件

`EvidenceRefRows` 是在事件工作区中管理证据引用的轻量表格组件。它不直接调用网络接口，而是负责：

1. 显示三列：证据类型、编号、版本；
2. 支持切换证据类型；
3. 编辑编号和版本；
4. 添加一行；
5. 移除非最后一行；
6. 将用户输入规范化后交给父组件提交。

组件内部维护 `EvidenceDraft` 数组：

| 字段 | 前端用途 |
|---|---|
| `refType` | 下拉选项：来源记录版本、受控文档或证据快照 |
| `refId` | 被引用对象编号 |
| `version` | 被引用版本 |

`toEvidenceRefs` 承担转换职责：它会清空每条记录两端的空白，丢弃空数组，并把 `refId` 或 `version` 为空的行视为无效整体，返回 `null`。这个空判定使得外层表单不会因为一行不完整而向服务器发送损坏的证据数组。

```mermaid
flowchart TD
    Rows["EvidenceDraft 数组"] --> Edit["编辑类型、编号或版本"]
    Edit --> UpdateState["生成新的行数组"]
    UpdateState --> Submit["父组件调用 toEvidenceRefs"]
    Submit --> Empty{"数组为空？"}
    Empty -->|"是"| NullResult["返回 null"]
    Empty -->|"否"| Trim["去除每行的空白"]
    Trim --> Valid{"ref_id 与 version 均非空？"}
    Valid -->|"否"| InvalidResult["返回 null"]
    Valid -->|"是"| Wire["转换为 EvidenceRefInput"]
    Wire --> Server["由 qmsData 或服务端契约发送"]
```

**图表来源**
- [EvidenceRefRows.tsx:6-109](file://apps/web/src/shared/components/EvidenceRefRows.tsx#L6-L109)

组件还使用了完整的无障碍属性，包括列标题、每行输入标签与按钮标签。本地化文件分别定义了中文与英文文案，并且证据类型值不会被翻译为其它字符串，这样保留的值可以直接参与服务端的断言与序列化。

**章节来源**
- [EvidenceRefRows.tsx:1-109](file://apps/web/src/shared/components/EvidenceRefRows.tsx#L1-L109)
- [事件本地化文案:101-226](file://apps/web/src/shared/locales/events.ts#L101-L226)
- [types.ts:140-145](file://apps/web/src/shared/types.ts#L140-L145)
- [qmsData.ts:36-44](file://apps/web/src/shared/api/qmsData.ts#L36-L44)

### 数据流与时序

AI 草稿的整体流程可分为“用户操作界面 → API → 内核校验 → 数据库 → 审计与外部消息”五段。

```mermaid
sequenceDiagram
    participant User as "操作人员"
    participant Web as "Web 应用"
    participant Events as "events.rs 路由"
    participant Kernel as "ai_evidence.rs"
    participant DB as "quality_events<br/>ai_generations"
    participant Audit as "审计与外部消息"

    User->>Web: "填写事件并提交智能体草稿"
    Web->>Events: "POST /api/v1/events/drafts<br/>包含 ai_generation"
    Events->>Kernel: "解析并校验生成证据"
    Kernel-->>Events: "通过或返回 AI_* 错误"
    Events->>Events: "校验引用与关闭条件"
    Events->>DB: "写入质量事件"
    Events->>DB: "写入 ai_generations"
    Events->>Audit: "记录审核项与外部消息"
    Audit-->>Web: "返回已创建事件"
    User->>Events: "GET /api/v1/events/:id/ai-generation"
    Events->>DB: "按租户与事件读取生成上下文"
    DB-->>Events: "id、event_id、actor、model、input、rag_slices、created_at"
    Events-->>User: "原样回放响应"
```

**图表来源**
- [events.rs:544-760](file://crates/qms-api/src/routes/events.rs#L544-L760)
- [events.rs:1000-1040](file://crates/qms-api/src/routes/events.rs#L1000-L1040)
- [ai_evidence.rs:24-79](file://crates/qms-kernel/src/ai_evidence.rs#L24-L79)
- [AI 证据集成测试:26-99](file://crates/qms-api/tests/ai_evidence.rs#L26-L99)

### 与原业务事实的可追溯性关系

证据生成这条链路与原业务事实之间存在三条独立但互相补充的可追溯轴：

| 追溯轴 | 内容 | 依据 |
|---|---|---|
| 业务事实 | 来源记录、受控文档、对象记录等原始材料 | 事件的 `source_refs` 与 `citations` |
| 证据引用 | 事件或 CAPA 提交的引用行 | `EvidenceRef` 的类型、标识与版本 |
| 生成上下文 | 智能体实际输入、模型、提示版本与检索切片 | `AiGeneration` 与 `ai_generations` 表 |

这三层不是相互替代的关系：

- 引用行回答“我主张这条证据是什么”；
- 生成上下文回答“我的 AI 草稿是用哪批上下文生成的”；
- 底层引用版本回答“这份证据当时是否稳定”。

平台特别强调：**回放接口不代表再次运行模型会产出相同文本**。因此，证据回放的价值在于“可解释、可审计、可核对输入来源”，而不是“保证字面结果可重复”。这一点在文档注释、测试与接口返回设计中保持一致。

**章节来源**
- [ai_evidence.rs:1-12](file://crates/qms-kernel/src/ai_evidence.rs#L1-L12)
- [evidence.rs:1-17](file://crates/qms-kernel/src/evidence.rs#L1-L17)
- [events.rs:1000-1040](file://crates/qms-api/src/routes/events.rs#L1000-L1040)
- [AI 证据集成测试:100-159](file://crates/qms-api/tests/ai_evidence.rs#L100-L159)

### API 请求体与响应结构示例

#### 智能体草稿请求体

`POST /api/v1/events/drafts` 的请求体必须包含事件内容与 `ai_generation` 字段。根据集成测试，核心结构包括：

| 路径 | 类型 | 说明 |
|---|---|---|
| `title` | 字符串 | 事件标题 |
| `description` | 字符串 | 事件描述 |
| `severity` | 字符串 | 严重级别 |
| `site_id` | 字符串 | 站点标识 |
| `trait_ref` | 字符串 | 可选对象特征引用 |
| `trait_payload` | 对象 | 当存在 trait 时必须提供 |
| `citations` | 数组 | 引用受控文档等 |
| `source_refs` | 数组 | 与事件关联的来源记录引用 |
| `ai_generation` | 对象 | 智能体生成证据 |
| `dry_run` | 布尔 | 是否仅预览 |

`ai_generation` 内部包含：

| 路径 | 类型 | 说明 |
|---|---|---|
| `model` | 字符串 | 必需，非空 |
| `prompt_version` | 字符串 | 必需，非空 |
| `input` | 字符串 | 必需，非空 |
| `rag_slices` | 数组 | 每个条目含 `source` 与 `text` |

注意：测试用例中的 `rag_slices.source` 采用了类似 `controlled_document:id@1.0` 的组合表达。这类值的实际解析规则取决于上层引用体系，而生成证据层只关心它非空且可被审计回放。

#### 回放接口响应结构

`GET /api/v1/events/:id/ai-generation` 的成功响应包含：

| 字段 | 类型 | 说明 |
|---|---|---|
| `id` | 字符串 UUID | 生成上下文主键 |
| `event_id` | 字符串 UUID | 关联事件 |
| `actor_id` | 字符串 UUID | 调用方标识 |
| `actor_kind` | 字符串 | `HUMAN`、`AGENT` 或 `SYSTEM` |
| `model` | 字符串 | 使用的模型 |
| `prompt_version` | 字符串 | 使用的提示版本 |
| `input` | 字符串 | 生成输入 |
| `rag_slices` | 数组 | 检索切片 |
| `created_at` | 时间戳 | 生成上下文写入时间 |

失败分支主要有两种：

| 场景 | 状态码 | 错误码 |
|---|---|---|
| 请求体缺少 `ai_generation` | `422` | `AI_GENERATION_EVIDENCE_REQUIRED` |
| 模型、提示版本或输入为空 | `422` | `AI_MODEL_REQUIRED`、`AI_PROMPT_VERSION_REQUIRED`、`AI_INPUT_REQUIRED` |
| 检索切片缺少来源或正文 | `422` | `AI_RAG_SLICE_SOURCE_REQUIRED`、`AI_RAG_SLICE_TEXT_REQUIRED` |
| 事件没有生成记录 | `404` | `AI_GENERATION_NOT_FOUND` |
| 跨租户读取 | `404` | 按租户隔离失败处理 |

**章节来源**
- [AI 证据集成测试:14-99](file://crates/qms-api/tests/ai_evidence.rs#L14-L99)
- [events.rs:544-760](file://crates/qms-api/src/routes/events.rs#L544-L760)
- [events.rs:1000-1040](file://crates/qms-api/src/routes/events.rs#L1000-L1040)
- [ai_evidence.rs:44-79](file://crates/qms-kernel/src/ai_evidence.rs#L44-L79)

### 常见问题与处理策略

#### 问题一：AI 生成失败后是否需要降级为手动补充

当前代码没有把“生成失败自动降级”写进 `create_draft`。相反，系统要求在创建智能体草稿时，就已具备完整的 AI 证据。这带来两个可操作的结论：

1. 如果上游模型调用失败，应该先修复调用链路，再回填完整 `ai_generation` 后重试。
2. 对于不能保证始终可用的模型，建议通过 `dry_run` 先行校验引用、证据新鲜度与关闭评估，避免误认为“草稿已成功生成”。

如果业务流程确实需要在无 AI 能力时继续流转，更合适的做法是保留人类草稿入口，而不是让 AI 证据必填逻辑形同虚设。因为这条必填约束的核心目的是保留可回放审计链。

#### 问题二：证据版本不一致时如何处理

由于 `EvidenceRef` 是带版本的指针，版本不一致通常意味着证据快照与其底层的不可变负载之间发生了时间差。推荐的处理顺序是：

1. 通过 `ref_id` 和 `version` 定位当前证据的实际状态；
2. 若有 `payload_hash`，将其与底层负载哈希比对；
3. 如果引用仍代表历史事实，保留旧版本作为审计证据；
4. 如果应反映最新业务事实，补充新版本引用；
5. 如需回退，不要静默修改历史引用，而是形成新的变更与原因记录。

此外，引用行在前端会进行空白裁剪，但只要任一行的 `refId` 或 `version` 为空，整组证据都会被视为无效，这样能避免半构造引用进入系统。

#### 问题三：跨租户读取历史生成记录

回放接口按 `tenant_id` 和 `event_id` 查询。测试验证了同一事件在不同租户令牌下返回 `NOT_FOUND`。运维排查时应优先检查：

1. 调用的租户上下文是否正确；
2. 请求中的事件 ID 是否属于当前租户；
3. 数据库中该行是否存在；
4. 是否误以为其他租户也能查看本租户的生成上下文。

**章节来源**
- [events.rs:544-760](file://crates/qms-api/src/routes/events.rs#L544-L760)
- [events.rs:1000-1040](file://crates/qms-api/src/routes/events.rs#L1000-L1040)
- [EvidenceRefRows.tsx:20-37](file://apps/web/src/shared/components/EvidenceRefRows.tsx#L20-L37)
- [EvidenceRefRows.test.tsx:43-50](file://apps/web/src/features/events/EvidenceRefRows.test.tsx#L43-L50)
- [AI 证据集成测试:120-159](file://crates/qms-api/tests/ai_evidence.rs#L120-L159)

### 架构总览图

下图展示 AI 证据从输入、生成上下文、事件草稿到回放查询的整体依赖关系。

```mermaid
graph TB
    subgraph Frontend["Web 前端"]
        RefRows["EvidenceRefRows 组件"]
        QmsData["qmsData 适配器"]
    end

    subgraph Api["QMS API"]
        Draft["创建智能体草稿<br/>POST /events/drafts"]
        Replay["读取生成上下文<br/>GET /events/:id/ai-generation"]
    end

    subgraph Kernel["内核与规则"]
        AIGen["AiGeneration 与校验"]
        EvidRef["EvidenceRef 指针"]
    end

    subgraph Storage["PostgreSQL"]
        EventsTable["quality_events"]
        GenTable["ai_generations"]
        SourceTable["source_records 等源证据"]
    end

    RefRows --> QmsData
    QmsData --> Draft
    Draft --> AIGen
    Draft --> EvidRef
    Draft --> EventsTable
    AIGen --> GenTable
    EvidRef --> SourceTable
    Replay --> GenTable
    Replay --> EventsTable
```

**图表来源**
- [events.rs:544-760](file://crates/qms-api/src/routes/events.rs#L544-L760)
- [events.rs:1000-1040](file://crates/qms-api/src/routes/events.rs#L1000-L1040)
- [ai_evidence.rs:8-79](file://crates/qms-kernel/src/ai_evidence.rs#L8-L79)
- [evidence.rs:10-17](file://crates/qms-kernel/src/evidence.rs#L10-L17)
- [EvidenceRefRows.tsx:1-109](file://apps/web/src/shared/components/EvidenceRefRows.tsx#L1-L109)
- [qmsData.ts:36-44](file://apps/web/src/shared/api/qmsData.ts#L36-L44)
- [ai_generation 表迁移:6-17](file://migrations/20261206000024_ai_generation_evidence.sql#L6-L17)