export type ActorType = 'HUMAN' | 'AGENT' | 'SYSTEM'

export type EventStatus =
  | 'AI_DRAFTED'
  | 'OPEN'
  | 'CONTAINMENT_IN_PROGRESS'
  | 'INVESTIGATION'
  | 'CAPA_IN_PROGRESS'
  | 'EFFECTIVENESS_REVIEW'
  | 'CLOSED'

export type Severity = 'CRITICAL' | 'MAJOR' | 'MINOR'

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

export type ContainmentStatus = 'PENDING' | 'ACKNOWLEDGED' | 'VERIFIED' | 'FAILED'

export interface ContainmentAction {
  id: string
  actionType: 'LOT_HOLD' | 'LINE_STOP' | 'SHIPMENT_BLOCK' | 'RETEST'
  instruction: string
  status: ContainmentStatus
  commandId: string
  sourceSystem: string
  actualState: string | null
  evidence: string[]
  verifiedAt: string | null
}

export interface CreateContainmentInput {
  eventId: string
  actionType: ContainmentAction['actionType']
  holdReason: string
  targetSourceSystem: string
  targetRef: string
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

export interface AutoOqReport {
  cases: AutoOqCase[]
  disclaimer: string
}
