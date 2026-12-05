import { randomUUID } from 'node:crypto'

/**
 * API helpers for the acceptance suite.
 *
 * Agent and source-system identities are service tokens and must never reach
 * the browser, so those actions are driven here. Human actions go through the
 * UI in the specs.
 */

export const apiBaseUrl = (process.env.E2E_API_BASE_URL ?? 'http://127.0.0.1:8080').replace(/\/$/, '')

export const AGENT_TOKEN = process.env.QMS_AGENT_TOKEN ?? ''
export const SOURCE_TOKEN = process.env.QMS_SOURCE_TOKEN ?? ''

export interface Credentials {
  email: string
  password: string
}

export const QA: Credentials = {
  email: process.env.E2E_QA_EMAIL ?? 'qa@example.test',
  password: process.env.E2E_QA_PASSWORD ?? 'QaPass123!',
}

export const DIRECTOR: Credentials = {
  email: process.env.E2E_DIRECTOR_EMAIL ?? 'director@example.test',
  password: process.env.E2E_DIRECTOR_PASSWORD ?? 'Director456!',
}

export const TENANT_B_QA: Credentials = {
  email: process.env.E2E_TENANT_B_EMAIL ?? 'qa-b@example.test',
  password: process.env.E2E_TENANT_B_PASSWORD ?? 'QaPass456!',
}

export interface ApiResult<T = Record<string, unknown>> {
  status: number
  body: T
}

export interface CallOptions {
  token?: string
  body?: unknown
  ifMatch?: string
  /** Pass null to omit the header entirely. */
  idempotencyKey?: string | null
  headers?: Record<string, string>
}

export async function call<T = Record<string, unknown>>(
  method: 'GET' | 'POST' | 'PATCH',
  path: string,
  options: CallOptions = {},
): Promise<ApiResult<T>> {
  const headers: Record<string, string> = {}
  if (options.token !== undefined && options.token !== '') {
    headers.Authorization = `Bearer ${options.token}`
  }
  if (options.ifMatch !== undefined) headers['If-Match'] = options.ifMatch
  if (method !== 'GET') {
    const key = options.idempotencyKey === undefined ? randomUUID() : options.idempotencyKey
    if (key !== null) headers['Idempotency-Key'] = key
  }
  if (options.body !== undefined) headers['Content-Type'] = 'application/json'
  for (const [name, value] of Object.entries(options.headers ?? {})) headers[name] = value

  const init: RequestInit = { method, headers }
  if (options.body !== undefined) init.body = JSON.stringify(options.body)
  const response = await fetch(`${apiBaseUrl}${path}`, init)
  const text = await response.text()
  return {
    status: response.status,
    body: (text === '' ? null : JSON.parse(text)) as T,
  }
}

export function must<T>(result: ApiResult<T>, expected: number, label: string): T {
  if (result.status !== expected) {
    throw new Error(
      `${label}: expected HTTP ${expected}, got ${result.status} with body ${JSON.stringify(result.body)}`,
    )
  }
  return result.body
}

export function errorCode(body: unknown): string {
  const code = (body as { code?: unknown } | null)?.code
  if (typeof code !== 'string') {
    throw new Error(`expected an error envelope, got ${JSON.stringify(body)}`)
  }
  return code
}

export function uniqueRef(prefix: string): string {
  return `${prefix}-${Date.now().toString(36)}-${randomUUID().slice(0, 8)}`
}

export function isoOffsetDays(days: number): string {
  return new Date(Date.now() + days * 86_400_000).toISOString()
}

export interface Session {
  token: string
  actorId: string
  tenantId: string
  actorType: string
  displayName: string
}

export async function loginApi(credentials: Credentials): Promise<Session> {
  const result = await call<{
    token: string
    actor: { id: string; tenant_id: string; kind: string; display_name: string }
  }>('POST', '/api/v1/auth/login', { body: credentials })
  const body = must(result, 200, `login ${credentials.email}`)
  return {
    token: body.token,
    actorId: body.actor.id,
    tenantId: body.actor.tenant_id,
    actorType: body.actor.kind,
    displayName: body.actor.display_name,
  }
}

export interface SourceRecordInput {
  sourceSystem: string
  sourceRecordId: string
  occurredAt: string
  payload: Record<string, unknown>
  objectId?: string
  unit?: string
  siteId?: string
}

export async function createSourceRecord(input: SourceRecordInput): Promise<Record<string, unknown>> {
  const body: Record<string, unknown> = {
    source_system: input.sourceSystem,
    source_record_id: input.sourceRecordId,
    source_version: '1',
    site_id: input.siteId ?? 'SITE-A',
    occurred_at: input.occurredAt,
    unit: input.unit ?? 'cfu_per_25g',
    payload: input.payload,
    sync_run_id: uniqueRef('SYNC'),
    object_type: 'QUALITY_EVENT',
    dry_run: false,
  }
  if (input.objectId !== undefined) body.object_id = input.objectId

  const result = await call('POST', '/api/v1/source-records', { token: SOURCE_TOKEN, body })
  return must(result, 201, `create source record ${input.sourceRecordId}`)
}

export function inspectionPayload(status: 'ABNORMAL' | 'NORMAL', value: number): Record<string, unknown> {
  return {
    test_code: 'MICRO-01',
    method_version: 'M-1',
    spec_version: 'SPEC-1',
    status,
    value,
  }
}

export interface EventFromSourceInput {
  sourceRecordId: string
  title: string
  description: string
  severity?: 'CRITICAL' | 'MAJOR' | 'MINOR'
  ruleId?: string
}

export async function createEventFromSource(
  input: EventFromSourceInput,
): Promise<Record<string, unknown>> {
  const result = await call('POST', '/api/v1/events/from-source', {
    token: SOURCE_TOKEN,
    body: {
      source_record_id: input.sourceRecordId,
      rule_id: input.ruleId ?? 'RULE_INSPECTION_ABNORMAL',
      severity: input.severity ?? 'MAJOR',
      title: input.title,
      description: input.description,
      dry_run: false,
    },
  })
  return must(result, 201, `create event from source ${input.sourceRecordId}`)
}

export interface AgentDraftInput {
  title: string
  description: string
  citations: unknown[]
  severity?: 'CRITICAL' | 'MAJOR' | 'MINOR'
  traitRef?: string
  traitPayload?: Record<string, unknown>
}

export async function createAgentDraft(input: AgentDraftInput): Promise<Record<string, unknown>> {
  const result = await call('POST', '/api/v1/events/drafts', {
    token: AGENT_TOKEN,
    body: {
      title: input.title,
      description: input.description,
      severity: input.severity ?? 'MAJOR',
      site_id: 'SITE-A',
      trait_ref: input.traitRef ?? 'food.temperature_excursion',
      trait_payload: input.traitPayload ?? {
        product_ref: 'PROD-001',
        lot_ref: 'LOT-2026-0001',
        measured_value: 92,
        limit_min: 80,
        limit_max: 90,
        unit: 'celsius',
        duration_seconds: 180,
        instrument_ref: 'TEMP-01',
      },
      citations: input.citations,
      source_refs: [],
      dry_run: false,
    },
  })
  return must(result, 201, `agent draft ${input.title}`)
}

export async function findEffectiveDocument(token: string): Promise<{ id: string; version: string }> {
  const result = await call<{ items: Array<Record<string, unknown>> }>('GET', '/api/v1/documents', {
    token,
  })
  const body = must(result, 200, 'list documents')
  const effective = body.items.find((item) => item.status === 'EFFECTIVE')
  if (effective === undefined) throw new Error('no EFFECTIVE controlled document is seeded')
  return { id: String(effective.id), version: String(effective.version) }
}

export interface SourceAckInput {
  actionId: string
  commandId: string
  status: string
  actualState: string
  evidence: unknown[]
  sourceSystem?: string
}

export async function ackContainment(input: SourceAckInput): Promise<ApiResult> {
  return call('POST', `/api/v1/containment-actions/${input.actionId}/source-ack`, {
    token: SOURCE_TOKEN,
    body: {
      command_id: input.commandId,
      source_system: input.sourceSystem ?? 'WMS',
      status: input.status,
      actual_state: input.actualState,
      evidence: input.evidence,
      dry_run: false,
    },
  })
}

export function sourceEvidenceRef(sourceRecordId: string): unknown[] {
  return [{ ref_type: 'SOURCE_RECORD_VERSION', ref_id: sourceRecordId, version: '1' }]
}

export async function getEvent(
  token: string,
  eventId: string,
): Promise<Record<string, unknown>> {
  const result = await call('GET', `/api/v1/events/${eventId}`, { token })
  return must(result, 200, `get event ${eventId}`)
}

export async function listContainmentActions(
  token: string,
): Promise<Array<Record<string, unknown>>> {
  const result = await call<{ items: Array<Record<string, unknown>> }>(
    'GET',
    '/api/v1/containment-actions?limit=200',
    { token },
  )
  return must(result, 200, 'list containment actions').items
}

export async function listAuditEntries(token: string): Promise<Array<Record<string, unknown>>> {
  const result = await call<{ items: Array<Record<string, unknown>> }>(
    'GET',
    '/api/v1/audit?limit=500',
    { token },
  )
  return must(result, 200, 'list audit entries').items
}
