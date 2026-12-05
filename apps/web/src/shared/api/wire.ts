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
  severity: z.enum(['CRITICAL', 'MAJOR', 'MINOR']),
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
  action_type: z.enum(['LOT_HOLD', 'LINE_STOP', 'SHIPMENT_BLOCK', 'RETEST']),
  target_source_system: z.string(),
  target_ref: z.string(),
  command_id: z.string(),
  status: z.enum(['PENDING', 'ACKNOWLEDGED', 'VERIFIED', 'FAILED']),
  actual_state: z.string().nullish(),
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
