export type ActorType = 'HUMAN' | 'AGENT' | 'SYSTEM'

export type EventStatus =
  | 'AI_DRAFTED'
  | 'OPEN'
  | 'CONTAINMENT_IN_PROGRESS'
  | 'INVESTIGATION'
  | 'CAPA_IN_PROGRESS'
  | 'EFFECTIVENESS_REVIEW'
  | 'CLOSED'
  | 'CANCELLED'

/** 严重度在库里是自由文本，界面只展示，不得因词表之外的取值而解析失败。 */
export type Severity = string

export interface Citation {
  refType: string
  refId: string
  version: string
  quote: string
}

export interface SourceReference {
  refType: string
  refId: string
  version: string
}

export interface ClosureBlocker {
  code: string
  detail: string | null
}

export interface ClosureAssessment {
  isClear: boolean
  blockers: ClosureBlocker[]
}

export interface QualityEvent {
  id: string
  bizCode: string | null
  title: string
  description: string
  severity: Severity
  status: EventStatus
  version: number
  origin: string
  createdByKind: ActorType
  traitRef: string | null
  traitPayload: Record<string, unknown>
  citations: Citation[]
  sourceRefs: SourceReference[]
  closure: ClosureAssessment
  closedAt: string | null
}

export type SourceFreshnessStatus = 'NEVER' | 'FRESH' | 'STALE'

export type RiskLevel = 'LOW' | 'MEDIUM' | 'HIGH' | 'CRITICAL'

/** 数据源责任矩阵的一行：数据集、主账系统、具名负责人、访问范围、质量用途、保留要求与风险级别。 */
export interface SourceResponsibility {
  sourceSystem: string
  dataset: string
  masterSystem: string
  businessOwner: string
  interfaceOwner: string
  accessScope: string
  qualityPurpose: string
  retentionRequirement: string
  riskLevel: RiskLevel
}

export type EscalationReasonCode =
  | 'UNRECONCILED_RUN'
  | 'NEVER_SYNCED'
  | 'EVIDENCE_STALE'
  | 'CONTRACT_NOT_READY'

export interface EscalationReason {
  reason: EscalationReasonCode
  syncRunId: string | null
  ageSeconds: number | null
  maxAgeSeconds: number | null
  gaps: string[]
}

/** 断流或未对账时必须升级到的具名责任人。 */
export interface Escalation {
  sourceSystem: string
  riskLevel: RiskLevel
  businessOwner: string
  interfaceOwner: string
  reasons: EscalationReason[]
}

/**
 * 一个源系统的同步健康度：最后成功同步时间、证据新鲜度、尚未对账的同步运行，
 * 以及责任矩阵与升级对象。未对账或已断流的源系统会阻断高风险判断，界面必须
 * 如实展示而不是留白。
 */
export interface SourceFreshness {
  sourceSystem: string
  status: SourceFreshnessStatus
  lastIngestedAt: string | null
  maxAgeSeconds: number
  ageSeconds: number | null
  declaredRunCount: number
  unreconciledRuns: string[]
  freshnessLimitAgreed: boolean
  responsibility: SourceResponsibility | null
  escalation: Escalation | null
}

export type ContainmentStatus = 'PENDING' | 'ACKNOWLEDGED' | 'VERIFIED' | 'FAILED'

/** 界面可发起的围堵动作；服务端返回的动作类型可能是词表之外的值。 */
export type ContainmentActionType = 'LOT_HOLD' | 'LINE_STOP' | 'SHIPMENT_BLOCK' | 'RETEST'

/** 命令授权依据的种类；服务端只接受这四种。 */
export type AuthorizationKind = 'G3_SIGNATURE' | 'POLICY' | 'DELEGATION' | 'HUMAN_DECISION'

export interface ContainmentAction {
  id: string
  actionType: string
  instruction: string
  status: ContainmentStatus
  commandId: string
  sourceSystem: string
  actualState: string | null
  verificationKind: string | null
  escalation: string | null
  evidence: string[]
  verifiedAt: string | null
}

export interface CreateContainmentInput {
  eventId: string
  actionType: ContainmentActionType
  holdReason: string
  targetSourceSystem: string
  targetRef: string
  targetVersion: string
  authorizationKind: AuthorizationKind
  authorizationReference: string
  quantity: number
  unit: string
  deadlineAt: string
}

export interface ApiErrorBody {
  code: string
  message: string
  details?: unknown
  request_id: string
}

export interface EvidenceRefInput {
  refType: string
  refId: string
  version: string
}

export interface CapaPlanInput {
  eventId: string | null
  title: string
  rootCause: string
  rootCauseEvidence: EvidenceRefInput[]
  criteria: string
  metric: string
  observationWindowStart: string
  observationWindowEnd: string
  ownerActorId: string
  reviewerActorId: string
  dueDate: string
}

export interface Capa {
  id: string
  title: string
  rootCause: string
  criteria: string
  metric: string
  observationWindowStart: string
  observationWindowEnd: string
  ownerActorId: string
  reviewerActorId: string
  dueDate: string
}

export interface EffectivenessInput {
  capaId: string
  outcome: 'EFFECTIVE' | 'INEFFECTIVE'
  evidence: EvidenceRefInput[]
  reviewerActorId: string
  reviewedAt: string
  metricResult: string
}

export interface EffectivenessResult {
  status: 'EFFECTIVE' | 'REOPENED'
  reopen: boolean
  escalate: boolean
  reopenedCount: number
}

export type RecallCategory =
  | 'INVENTORY_HELD'
  | 'RECOVERED_PENDING_DISPOSAL'
  | 'DISPOSED'
  | 'IN_TRANSIT_CONTROLLED'
  | 'UNRECOVERED'

export interface LotAllocation {
  lotRef: string
  quantity: number
  unit: string
  category: RecallCategory
}

export interface RecallExplanation {
  difference: number
  reason: string
  namedOwner: string
}

export interface CreateRecallInput {
  recallLevel: string
  scope: string
  startedAt: string
}

export interface RecallCase {
  id: string
  recallLevel: string
  scope: string
  startedAt: string
}

export interface RecallQuantitiesInput {
  recallId: string
  asOf: string
  affectedQuantity: number
  unit: string
  allocations: LotAllocation[]
  explanations: RecallExplanation[]
}

export interface RecallBalanceResult {
  difference: number
  balanced: boolean
  categories: Partial<Record<RecallCategory, number>>
  explanationsCount: number
}

export type OutboxStatus = 'PENDING' | 'PUBLISHED' | 'DEAD_LETTER' | 'EXPIRED'

/**
 * 一条控制指令的投递状态。投递成功只代表源系统业务 API 收了指令，
 * 不代表现场已隔离，所以这里不携带任何核实结论。
 */
export interface OutboxMessage {
  id: string
  status: OutboxStatus
  attempts: number
  maxAttempts: number
  commandId: string | null
  targetSystem: string | null
  targetRef: string | null
  lastError: string | null
  claimedBy: string | null
  claimExpiresAt: string | null
  nextAttemptAt: string | null
  deadLetteredAt: string | null
  publishedAt: string | null
  createdAt: string | null
}

export interface AuditVerifyResult {
  valid: boolean
  checkedRows: number
  brokenSeqId: number | null
  tipHash: string | null
  limitation: string
}

export interface AutoOqCase {
  id: string
  title: string
  status: 'PASSED' | 'FAILED'
  detail: string
}

export interface GoldenLoopStep {
  step: string
  name: string
  selfTest: string
  status: 'PASSED' | 'FAILED'
  measurements: Record<string, number | boolean>
}

export interface AutoOqReport {
  cases: AutoOqCase[]
  disclaimer: string
  goldenLoop: GoldenLoopStep[]
  goldenLoopNote: string
  substitutesForCustomerAcceptance: boolean
}
