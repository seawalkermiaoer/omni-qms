import type { SignInput } from '@/features/events/SignaturePanel'
import type {
  ActorType,
  AuditVerifyResult,
  AutoOqReport,
  Capa,
  CapaPlanInput,
  ContainmentAction,
  CreateContainmentInput,
  CreateRecallInput,
  EffectivenessInput,
  EffectivenessResult,
  EventStatus,
  OutboxMessage,
  QualityEvent,
  RecallBalanceResult,
  RecallCase,
  RecallQuantitiesInput,
  SourceFreshness,
} from '@/shared/types'

export interface AuditEntry {
  id: string
  action: string
  category: string
  actorKind: ActorType
  objectId: string
  occurredAt: string | null
  payload: Record<string, unknown>
}

export interface CreateEventFromSourceInput {
  sourceRecordId: string
  ruleId: string
  title: string
  severity: QualityEvent['severity']
  description: string
}

export interface ReviseEventInput {
  eventId: string
  version: number
  description: string
  reasonForChange: string
}

export interface SignEventInput extends SignInput {
  eventId: string
}

export interface TransitionEventInput {
  eventId: string
  toState: EventStatus
  reason: string
}

export interface ReplayOutboxInput {
  outboxId: string
  reason: string
}

export interface QmsDataApi {
  listEvents(siteId?: string): Promise<QualityEvent[]>
  createEventFromSource(input: CreateEventFromSourceInput): Promise<QualityEvent>
  getEvent(eventId: string): Promise<QualityEvent>
  reviseEvent(input: ReviseEventInput): Promise<void>
  signEvent(input: SignEventInput): Promise<void>
  transitionEvent(input: TransitionEventInput): Promise<void>
  listContainmentActions(eventId: string): Promise<ContainmentAction[]>
  createContainmentAction(input: CreateContainmentInput): Promise<ContainmentAction>
  listAuditEntries(objectId: string): Promise<AuditEntry[]>
  verifyAuditChain(): Promise<AuditVerifyResult>
  runAutoOq(): Promise<AutoOqReport>
  listCapas(eventId: string | null): Promise<Capa[]>
  createCapa(input: CapaPlanInput): Promise<Capa>
  submitCapaEffectiveness(input: EffectivenessInput): Promise<EffectivenessResult>
  createRecall(input: CreateRecallInput): Promise<RecallCase>
  listRecalls(): Promise<RecallCase[]>
  submitRecallQuantities(input: RecallQuantitiesInput): Promise<RecallBalanceResult>
  listOutboxMessages(): Promise<OutboxMessage[]>
  replayOutboxMessage(input: ReplayOutboxInput): Promise<OutboxMessage>
  listSourceFreshness(): Promise<SourceFreshness[]>
}
