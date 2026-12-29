import type { ApiClient } from '@/shared/api/client'
import type { AuditEntry, QmsDataApi, ReplayOutboxInput } from '@/shared/api/data'
import {
  auditListWireSchema,
  auditVerifyWireSchema,
  autoOqWireSchema,
  capaListWireSchema,
  capaWireSchema,
  containmentListWireSchema,
  containmentWireSchema,
  effectivenessWireSchema,
  esignResponseWireSchema,
  eventListWireSchema,
  eventWireSchema,
  outboxListWireSchema,
  outboxWireSchema,
  recallBalanceWireSchema,
  recallListWireSchema,
  recallWireSchema,
  revisionResponseWireSchema,
  sourceFreshnessListWireSchema,
} from '@/shared/api/wire'
import type {
  AuditVerifyResult,
  AutoOqReport,
  Capa,
  CapaPlanInput,
  ClosureBlocker,
  ContainmentAction,
  CreateContainmentInput,
  CreateRecallInput,
  EffectivenessInput,
  EffectivenessResult,
  EvidenceRefInput,
  OutboxMessage,
  QualityEvent,
  RecallBalanceResult,
  RecallCase,
  RecallCategory,
  RecallQuantitiesInput,
  SourceFreshness,
} from '@/shared/types'

function optionalString(value: unknown): string | null {
  return typeof value === 'string' && value.length > 0 ? value : null
}

function newIdempotencyKey(): string {
  return crypto.randomUUID()
}

function evidenceWire(refs: EvidenceRefInput[]): Array<Record<string, string>> {
  return refs.map((ref) => ({
    ref_type: ref.refType,
    ref_id: ref.refId,
    version: ref.version,
  }))
}

function mapCapa(wire: ReturnType<typeof capaWireSchema.parse>, input: CapaPlanInput | null): Capa {
  return {
    id: wire.id,
    title: optionalString(wire.title) ?? input?.title ?? '',
    rootCause: optionalString(wire.root_cause) ?? input?.rootCause ?? '',
    criteria: optionalString(wire.criteria) ?? input?.criteria ?? '',
    metric: optionalString(wire.metric) ?? input?.metric ?? '',
    observationWindowStart:
      optionalString(wire.observation_window_start) ?? input?.observationWindowStart ?? '',
    observationWindowEnd: optionalString(wire.observation_window_end) ?? input?.observationWindowEnd ?? '',
    ownerActorId: optionalString(wire.owner_actor_id) ?? input?.ownerActorId ?? '',
    reviewerActorId: optionalString(wire.reviewer_actor_id) ?? input?.reviewerActorId ?? '',
    dueDate: optionalString(wire.due_date) ?? input?.dueDate ?? '',
  }
}

function mapRecall(
  wire: ReturnType<typeof recallWireSchema.parse>,
  input: CreateRecallInput | null,
): RecallCase {
  return {
    id: wire.id,
    recallLevel: optionalString(wire.recall_level) ?? input?.recallLevel ?? '',
    scope: optionalString(wire.scope) ?? input?.scope ?? '',
    startedAt: optionalString(wire.started_at) ?? input?.startedAt ?? '',
  }
}

function mapContainment(
  item: ReturnType<typeof containmentWireSchema.parse>,
): ContainmentAction {
  return {
    id: item.id,
    actionType: item.action_type,
    instruction: `${item.action_type} ${item.target_ref}`,
    status: item.status,
    commandId: item.command_id,
    sourceSystem: item.target_source_system,
    actualState: optionalString(item.actual_state),
    verificationKind: optionalString(item.verification_kind),
    escalation: optionalString(item.escalation),
    evidence: (item.evidence ?? []).map(
      (evidence) => `${evidence.ref_type} · ${evidence.ref_id} · v${evidence.version}`,
    ),
    verifiedAt: optionalString(item.verified_at),
  }
}

function mapEvent(wire: ReturnType<typeof eventWireSchema.parse>): QualityEvent {
  return {
    id: wire.id,
    bizCode: optionalString(wire.biz_code),
    title: wire.title,
    description: wire.description,
    severity: wire.severity,
    status: wire.status,
    version: wire.version,
    origin: wire.origin,
    createdByKind: wire.created_by_kind,
    traitRef: optionalString(wire.trait_ref),
    traitPayload: wire.trait_payload ?? {},
    citations: (wire.citations ?? []).map((citation) => ({
      refType: citation.ref_type,
      refId: citation.ref_id,
      version: String(citation.version),
      quote: citation.quote ?? '',
    })),
    sourceRefs: (wire.source_refs ?? []).map((source) => ({
      refType: source.ref_type,
      refId: source.ref_id,
      version: String(source.version),
    })),
    closure: {
      isClear: wire.closure_assessment.is_clear,
      blockers: wire.closure_assessment.blockers.map(
        (blocker): ClosureBlocker => ({
          code: blocker.code,
          detail:
            optionalString(blocker.detail) ??
            optionalString(blocker.test_code) ??
            optionalString(blocker.message),
        }),
      ),
    },
    closedAt: optionalString(wire.closed_at),
  }
}

function mapOutbox(wire: ReturnType<typeof outboxWireSchema.parse>): OutboxMessage {
  const cloudevent = wire.cloudevent
  const data = cloudevent?.['data']
  const payload =
    typeof data === 'object' && data !== null && !Array.isArray(data)
      ? (data as Record<string, unknown>)
      : {}
  return {
    id: wire.id,
    status: wire.status,
    attempts: wire.attempts,
    maxAttempts: wire.max_attempts,
    commandId: optionalString(payload['command_id']),
    targetSystem: optionalString(payload['target_source_system']),
    targetRef: optionalString(payload['target_ref']),
    lastError: optionalString(wire.last_error),
    claimedBy: optionalString(wire.claimed_by),
    claimExpiresAt: optionalString(wire.claim_expires_at),
    nextAttemptAt: optionalString(wire.next_attempt_at),
    deadLetteredAt: optionalString(wire.dead_lettered_at),
    publishedAt: optionalString(wire.published_at),
    createdAt: optionalString(wire.created_at),
  }
}

export function createQmsDataApi(client: ApiClient): QmsDataApi {
  return {
    async listEvents(siteId) {
      const body = await client.request(`/api/v1/events?limit=100${siteId ? `&site_id=${encodeURIComponent(siteId)}` : ''}`, {
        method: 'GET',
        schema: eventListWireSchema,
      })
      return body.items.map(mapEvent)
    },

    async createEventFromSource(input) {
      const wire = await client.request('/api/v1/events/from-source', {
        method: 'POST',
        idempotencyKey: newIdempotencyKey(),
        body: {
          source_record_id: input.sourceRecordId,
          rule_id: input.ruleId,
          title: input.title,
          severity: input.severity,
          description: input.description,
          dry_run: false,
        },
        schema: eventWireSchema,
      })
      return mapEvent(wire)
    },

    async getEvent(eventId) {
      const wire = await client.request(`/api/v1/events/${eventId}`, {
        method: 'GET',
        schema: eventWireSchema,
      })
      return mapEvent(wire)
    },

    async reviseEvent(input) {
      await client.request(`/api/v1/events/${input.eventId}`, {
        method: 'PATCH',
        ifMatch: `"${input.version}"`,
        idempotencyKey: newIdempotencyKey(),
        body: {
          changes: { description: input.description },
          reason_for_change: input.reasonForChange,
          dry_run: false,
        },
        schema: revisionResponseWireSchema,
      })
    },

    async signEvent(input) {
      const body: Record<string, unknown> = {
        password: input.password,
        signing_meaning: input.signingMeaning,
        dry_run: false,
      }
      if (input.signingMeaning === 'CLOSE') body.to_state = 'CLOSED'

      await client.request(`/api/v1/events/${input.eventId}/esign`, {
        method: 'POST',
        idempotencyKey: newIdempotencyKey(),
        body,
        schema: esignResponseWireSchema,
      })
    },

    async transitionEvent(input) {
      await client.request(`/api/v1/events/${input.eventId}/transition`, {
        method: 'POST',
        idempotencyKey: newIdempotencyKey(),
        body: {
          to_state: input.toState,
          reason: input.reason,
          dry_run: false,
        },
        schema: revisionResponseWireSchema,
      })
    },

    async listContainmentActions(eventId) {
      const body = await client.request('/api/v1/containment-actions?limit=200', {
        method: 'GET',
        schema: containmentListWireSchema,
      })
      return body.items
        .filter((item) => item.event_id === undefined || item.event_id === eventId)
        .map(mapContainment)
    },

    async createContainmentAction(input: CreateContainmentInput) {
      const wire = await client.request('/api/v1/containment-actions', {
        method: 'POST',
        idempotencyKey: newIdempotencyKey(),
        body: {
          event_id: input.eventId,
          action_type: input.actionType,
          hold_reason: input.holdReason,
          target_source_system: input.targetSourceSystem,
          target_ref: input.targetRef,
          target_version: input.targetVersion,
          authorization_basis: {
            kind: input.authorizationKind,
            reference: input.authorizationReference,
          },
          quantity: input.quantity,
          unit: input.unit,
          deadline_at: input.deadlineAt,
          dry_run: false,
        },
        schema: containmentWireSchema,
      })
      return mapContainment(wire)
    },

    async listAuditEntries(objectId) {
      const body = await client.request('/api/v1/audit?limit=500', {
        method: 'GET',
        schema: auditListWireSchema,
      })
      return body.items
        .filter(
          (item): item is typeof item & { object_id: string } => item.object_id === objectId,
        )
        .map(
          (item, index): AuditEntry => ({
            id: item.seq === undefined ? `${item.action}-${item.object_id}-${index}` : `seq-${item.seq}`,
            action: item.action,
            category: item.category,
            actorKind: item.actor_kind,
            objectId: item.object_id,
            occurredAt: optionalString(item.occurred_at) ?? optionalString(item.created_at),
            payload: item.payload ?? {},
          }),
        )
    },

    async verifyAuditChain() {
      const wire = await client.request('/api/v1/audit/verify', {
        method: 'GET',
        schema: auditVerifyWireSchema,
      })
      const result: AuditVerifyResult = {
        valid: wire.valid,
        checkedRows: wire.checked,
        brokenSeqId: wire.broken_at_seq ?? null,
        tipHash: optionalString(wire.tip_hash),
        limitation: wire.limitation,
      }
      return result
    },

    async runAutoOq() {
      const wire = await client.request('/api/v1/auto-oq/run', {
        method: 'GET',
        schema: autoOqWireSchema,
      })
      const report: AutoOqReport = {
        disclaimer: wire.disclaimer,
        cases: wire.checks.map((check) => ({
          id: check.id,
          title: check.title ?? check.id,
          status: check.result === 'PASS' ? 'PASSED' : 'FAILED',
          detail: check.detail ?? '',
        })),
        goldenLoop: wire.golden_loop.map((step) => ({
          step: step.step,
          name: step.name,
          selfTest: step.self_test,
          status: step.result === 'PASS' ? 'PASSED' : 'FAILED',
          measurements: step.measurements,
        })),
        goldenLoopNote: wire.golden_loop_note,
        substitutesForCustomerAcceptance: wire.substitutes_for_customer_acceptance,
      }
      return report
    },

    async listCapas(eventId) {
      const filter = eventId === null ? '' : `&event_id=${encodeURIComponent(eventId)}`
      const body = await client.request(`/api/v1/capas?limit=200${filter}`, {
        method: 'GET',
        schema: capaListWireSchema,
      })
      return body.items.map((item) => mapCapa(item, null))
    },

    async createCapa(input) {
      const body: Record<string, unknown> = {
        title: input.title,
        root_cause: input.rootCause,
        root_cause_evidence: evidenceWire(input.rootCauseEvidence),
        criteria: input.criteria,
        metric: input.metric,
        observation_window_start: input.observationWindowStart,
        observation_window_end: input.observationWindowEnd,
        owner_actor_id: input.ownerActorId,
        reviewer_actor_id: input.reviewerActorId,
        due_date: input.dueDate,
        dry_run: false,
      }
      if (input.eventId !== null) body.event_id = input.eventId

      const wire = await client.request('/api/v1/capas', {
        method: 'POST',
        idempotencyKey: newIdempotencyKey(),
        body,
        schema: capaWireSchema,
      })
      return mapCapa(wire, input)
    },

    async submitCapaEffectiveness(input: EffectivenessInput) {
      const wire = await client.request(`/api/v1/capas/${input.capaId}/effectiveness`, {
        method: 'POST',
        idempotencyKey: newIdempotencyKey(),
        body: {
          outcome: input.outcome,
          evidence: evidenceWire(input.evidence),
          reviewer_actor_id: input.reviewerActorId,
          reviewed_at: input.reviewedAt,
          metric_result: input.metricResult,
          dry_run: false,
        },
        schema: effectivenessWireSchema,
      })
      const result: EffectivenessResult = {
        status: wire.status,
        reopen: wire.reopen ?? wire.status === 'REOPENED',
        escalate: wire.escalate ?? false,
        reopenedCount: wire.reopened_count ?? 0,
      }
      return result
    },

    async createRecall(input) {
      const wire = await client.request('/api/v1/recalls', {
        method: 'POST',
        idempotencyKey: newIdempotencyKey(),
        body: {
          recall_level: input.recallLevel,
          scope: input.scope,
          started_at: input.startedAt,
          dry_run: false,
        },
        schema: recallWireSchema,
      })
      return mapRecall(wire, input)
    },

    async listRecalls() {
      const body = await client.request('/api/v1/recalls', {
        method: 'GET',
        schema: recallListWireSchema,
      })
      return body.items.map((item) => mapRecall(item, null))
    },

    async submitRecallQuantities(input: RecallQuantitiesInput) {
      const wire = await client.request(`/api/v1/recalls/${input.recallId}/quantities`, {
        method: 'POST',
        idempotencyKey: newIdempotencyKey(),
        body: {
          as_of: input.asOf,
          affected_quantity: input.affectedQuantity,
          unit: input.unit,
          allocations: input.allocations.map((allocation) => ({
            lot_ref: allocation.lotRef,
            quantity: allocation.quantity,
            unit: allocation.unit,
            category: allocation.category,
          })),
          explanations: input.explanations.map((explanation) => ({
            difference: explanation.difference,
            reason: explanation.reason,
            named_owner: explanation.namedOwner,
          })),
          dry_run: false,
        },
        schema: recallBalanceWireSchema,
      })
      const result: RecallBalanceResult = {
        difference: wire.difference,
        balanced: wire.balanced,
        categories: (wire.categories ?? {}) as Partial<Record<RecallCategory, number>>,
        explanationsCount: wire.explanations_count ?? 0,
      }
      return result
    },

    async listOutboxMessages() {
      const body = await client.request('/api/v1/outbox?limit=200', {
        method: 'GET',
        schema: outboxListWireSchema,
      })
      return body.items.map(mapOutbox)
    },

    async replayOutboxMessage(input: ReplayOutboxInput) {
      const wire = await client.request(`/api/v1/outbox/${input.outboxId}/replay`, {
        method: 'POST',
        idempotencyKey: newIdempotencyKey(),
        body: { reason: input.reason, dry_run: false },
        schema: outboxWireSchema,
      })
      return mapOutbox(wire)
    },

    async listSourceFreshness() {
      const body = await client.request('/api/v1/source-freshness', {
        method: 'GET',
        schema: sourceFreshnessListWireSchema,
      })
      return body.items.map(
        (item): SourceFreshness => ({
          sourceSystem: item.source_system,
          status: item.status,
          lastIngestedAt: optionalString(item.last_ingested_at),
          maxAgeSeconds: item.max_age_seconds,
          ageSeconds: typeof item.age_seconds === 'number' ? item.age_seconds : null,
          declaredRunCount: item.declared_run_count,
          unreconciledRuns: item.unreconciled_runs,
          freshnessLimitAgreed: item.freshness_limit_agreed,
          responsibility:
            item.responsibility === null || item.responsibility === undefined
              ? null
              : {
                  sourceSystem: item.responsibility.source_system,
                  dataset: item.responsibility.dataset,
                  masterSystem: item.responsibility.master_system,
                  businessOwner: item.responsibility.business_owner,
                  interfaceOwner: item.responsibility.interface_owner,
                  accessScope: item.responsibility.access_scope,
                  qualityPurpose: item.responsibility.quality_purpose,
                  retentionRequirement: item.responsibility.retention_requirement,
                  riskLevel: item.responsibility.risk_level,
                },
          escalation:
            item.escalation === null || item.escalation === undefined
              ? null
              : {
                  sourceSystem: item.escalation.source_system,
                  riskLevel: item.escalation.risk_level,
                  businessOwner: item.escalation.business_owner,
                  interfaceOwner: item.escalation.interface_owner,
                  reasons: item.escalation.reasons.map((reason) => ({
                    reason: reason.reason,
                    syncRunId: optionalString(reason.sync_run_id),
                    ageSeconds: typeof reason.age_seconds === 'number' ? reason.age_seconds : null,
                    maxAgeSeconds:
                      typeof reason.max_age_seconds === 'number' ? reason.max_age_seconds : null,
                    gaps: reason.gaps ?? [],
                  })),
                },
        }),
      )
    },
  }
}
