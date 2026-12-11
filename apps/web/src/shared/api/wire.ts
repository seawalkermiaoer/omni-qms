import { z } from 'zod'

export const actorKindWireSchema = z.enum(['HUMAN', 'AGENT', 'SYSTEM'])

export const eventStatusWireSchema = z.enum([
  'AI_DRAFTED',
  'OPEN',
  'CONTAINMENT_IN_PROGRESS',
  'INVESTIGATION',
  'CAPA_IN_PROGRESS',
  'EFFECTIVENESS_REVIEW',
  'CLOSED',
  'CANCELLED',
])

const versionWireSchema = z.union([z.string(), z.number()])

export const citationWireSchema = z.looseObject({
  ref_type: z.string(),
  ref_id: z.string(),
  version: versionWireSchema,
  quote: z.string().nullish(),
})

export const sourceRefWireSchema = z.looseObject({
  ref_type: z.string(),
  ref_id: z.string(),
  version: versionWireSchema,
})

export const closureBlockerWireSchema = z.looseObject({
  code: z.string(),
})

export const eventWireSchema = z.looseObject({
  id: z.string(),
  biz_code: z.string().nullish(),
  title: z.string(),
  description: z.string(),
  severity: z.string(),
  status: eventStatusWireSchema,
  version: z.number(),
  origin: z.string(),
  created_by_kind: actorKindWireSchema,
  trait_ref: z.string().nullish(),
  trait_payload: z.record(z.string(), z.unknown()).nullish(),
  citations: z.array(citationWireSchema).optional(),
  source_refs: z.array(sourceRefWireSchema).optional(),
  closure_assessment: z.looseObject({
    is_clear: z.boolean(),
    blockers: z.array(closureBlockerWireSchema),
  }),
  closed_at: z.string().nullish(),
})

export const eventListWireSchema = z.looseObject({ items: z.array(eventWireSchema) })

export const containmentWireSchema = z.looseObject({
  id: z.string(),
  event_id: z.string().optional(),
  action_type: z.string(),
  target_source_system: z.string(),
  target_ref: z.string(),
  command_id: z.string(),
  status: z.enum(['PENDING', 'ACKNOWLEDGED', 'VERIFIED', 'FAILED']),
  actual_state: z.string().nullish(),
  verification_kind: z.string().nullish(),
  escalation: z.string().nullish(),
  verified_at: z.string().nullish(),
  evidence: z
    .array(
      z.looseObject({
        ref_type: z.string(),
        ref_id: z.string(),
        version: versionWireSchema,
      }),
    )
    .optional(),
})

export const containmentListWireSchema = z.looseObject({ items: z.array(containmentWireSchema) })

export const auditWireSchema = z.looseObject({
  seq: z.number().optional(),
  action: z.string(),
  category: z.string(),
  actor_kind: actorKindWireSchema,
  object_id: z.string().nullish(),
  payload: z.record(z.string(), z.unknown()).optional(),
  occurred_at: z.string().nullish(),
  created_at: z.string().nullish(),
})

export const auditListWireSchema = z.looseObject({ items: z.array(auditWireSchema) })

export const auditVerifyWireSchema = z.looseObject({
  valid: z.boolean(),
  checked: z.number(),
  broken_at_seq: z.number().nullish(),
  limitation: z.string(),
  tip_hash: z.string().nullish(),
})

export const autoOqWireSchema = z.looseObject({
  checks: z.array(
    z.looseObject({
      id: z.string(),
      result: z.enum(['PASS', 'FAIL']),
      title: z.string().nullish(),
      detail: z.string().nullish(),
    }),
  ),
  disclaimer: z.string(),
  golden_loop: z
    .array(
      z.looseObject({
        step: z.string(),
        name: z.string(),
        self_test: z.string(),
        result: z.enum(['PASS', 'FAIL']),
        measurements: z.record(z.string(), z.union([z.number(), z.boolean()])),
      }),
    )
    .default([]),
  golden_loop_note: z.string().default(''),
  substitutes_for_customer_acceptance: z.boolean().default(false),
})

export const revisionResponseWireSchema = z.looseObject({ version: z.number() })

export const esignResponseWireSchema = z.looseObject({})

export const capaWireSchema = z.looseObject({
  id: z.string(),
  title: z.string().nullish(),
  root_cause: z.string().nullish(),
  criteria: z.string().nullish(),
  metric: z.string().nullish(),
  observation_window_start: z.string().nullish(),
  observation_window_end: z.string().nullish(),
  owner_actor_id: z.string().nullish(),
  reviewer_actor_id: z.string().nullish(),
  due_date: z.string().nullish(),
})

export const capaListWireSchema = z.looseObject({ items: z.array(capaWireSchema) })

export const effectivenessWireSchema = z.looseObject({
  status: z.enum(['EFFECTIVE', 'REOPENED']),
  reopen: z.boolean().optional(),
  escalate: z.boolean().optional(),
  reopened_count: z.number().optional(),
})

export const recallWireSchema = z.looseObject({
  id: z.string(),
  recall_level: z.string().nullish(),
  scope: z.string().nullish(),
  started_at: z.string().nullish(),
})

export const recallListWireSchema = z.looseObject({ items: z.array(recallWireSchema) })

export const recallBalanceWireSchema = z.looseObject({
  difference: z.number(),
  balanced: z.boolean(),
  categories: z.record(z.string(), z.number()).optional(),
  explanations_count: z.number().optional(),
})

export const outboxWireSchema = z.looseObject({
  id: z.string(),
  status: z.enum(['PENDING', 'PUBLISHED', 'DEAD_LETTER', 'EXPIRED']),
  attempts: z.number(),
  max_attempts: z.number(),
  cloudevent: z.record(z.string(), z.unknown()).nullish(),
  created_at: z.string().nullish(),
  published_at: z.string().nullish(),
  last_error: z.string().nullish(),
  dead_lettered_at: z.string().nullish(),
  claimed_by: z.string().nullish(),
  claim_expires_at: z.string().nullish(),
  next_attempt_at: z.string().nullish(),
})

export const outboxListWireSchema = z.looseObject({ items: z.array(outboxWireSchema) })

const riskLevelWireSchema = z.enum(['LOW', 'MEDIUM', 'HIGH', 'CRITICAL'])

export const sourceResponsibilityWireSchema = z.looseObject({
  source_system: z.string(),
  dataset: z.string(),
  master_system: z.string(),
  business_owner: z.string(),
  interface_owner: z.string(),
  access_scope: z.string(),
  quality_purpose: z.string(),
  retention_requirement: z.string(),
  risk_level: riskLevelWireSchema,
})

export const escalationWireSchema = z.looseObject({
  source_system: z.string(),
  risk_level: riskLevelWireSchema,
  business_owner: z.string(),
  interface_owner: z.string(),
  reasons: z.array(
    z.looseObject({
      reason: z.enum(['UNRECONCILED_RUN', 'NEVER_SYNCED', 'EVIDENCE_STALE', 'CONTRACT_NOT_READY']),
      sync_run_id: z.string().nullish(),
      age_seconds: z.number().nullish(),
      max_age_seconds: z.number().nullish(),
      gaps: z.array(z.string()).nullish(),
    }),
  ),
})

export const sourceFreshnessWireSchema = z.looseObject({
  source_system: z.string(),
  status: z.enum(['NEVER', 'FRESH', 'STALE']),
  last_ingested_at: z.string().nullish(),
  max_age_seconds: z.number(),
  age_seconds: z.number().nullish(),
  declared_run_count: z.number().default(0),
  unreconciled_runs: z.array(z.string()).default([]),
  freshness_limit_agreed: z.boolean().default(false),
  responsibility: sourceResponsibilityWireSchema.nullish(),
  escalation: escalationWireSchema.nullish(),
})

export const sourceFreshnessListWireSchema = z.looseObject({
  items: z.array(sourceFreshnessWireSchema),
})

export const objectTransitionWireSchema = z.looseObject({
  from: z.string(),
  to: z.string(),
  action: z.string(),
  requires_signature: z.boolean(),
  signing_meaning: z.string().nullish(),
})

export const objectContractWireSchema = z.looseObject({
  name: z.string(),
  description: z.string(),
  workflow_status: z.string(),
  ownership: z.enum(['QMS_OWNED', 'SOURCE_OWNED']),
  create_action: z.string(),
  source_systems: z.array(z.string()),
  states: z.array(z.string()),
  initial_state: z.string(),
  transitions: z.array(objectTransitionWireSchema),
  required_fields: z.array(z.string()),
})

export const objectContractListWireSchema = z.looseObject({
  items: z.array(objectContractWireSchema),
  total: z.number(),
})

export const objectLinkedRefWireSchema = z.looseObject({
  object_type: z.string(),
  id: z.string(),
})

export const objectRecordWireSchema = z.looseObject({
  id: z.string(),
  object_type: z.string(),
  status: z.string(),
  version: z.number(),
  payload: z.record(z.string(), z.unknown()),
  linked_refs: z.array(objectLinkedRefWireSchema),
  source_system: z.string().nullish(),
  source_record_ref: z.string().nullish(),
  created_by_kind: z.string(),
  revisions: z
    .array(
      z.looseObject({
        version: z.number(),
        status: z.string(),
        payload: z.record(z.string(), z.unknown()),
        reason: z.string(),
        changed_by_kind: z.string(),
        created_at: z.string(),
      }),
    )
    .optional(),
  signatures: z
    .array(
      z.looseObject({
        id: z.string(),
        object_version: z.number(),
        signer_kind: z.string(),
        signing_meaning: z.string(),
        record_digest: z.string(),
        signed_at: z.string(),
      }),
    )
    .optional(),
})

export const objectRecordListWireSchema = z.looseObject({
  items: z.array(objectRecordWireSchema),
  total: z.number(),
})
