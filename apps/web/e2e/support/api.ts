import { randomUUID } from 'node:crypto'

/**
 * API helpers for the acceptance suite.
 *
 * Agent and source-system identities are service tokens and must never reach
 * the browser, so those actions are driven here. Human actions go through the
 * UI in the specs.
 */

function validateApiBaseUrl(value: string): string {
  // Keep standalone helpers fail-closed even without the Playwright config.
  const match = /^http:\/\/(127\.0\.0\.1|localhost|\[::1\]):([0-9]{1,5})\/?$/.exec(value)
  const host = match?.[1]
  const port = Number(match?.[2])
  if (!host || match?.[0] !== value || port < 1 || port > 65535 || port === 8080) {
    throw new Error('E2E_API_BASE_URL must be a local HTTP root URL with an explicit port (1-65535, excluding 8080), without credentials, query or hash')
  }
  return `http://${host}:${port}`
}

export const apiBaseUrl = validateApiBaseUrl(process.env.E2E_API_BASE_URL ?? 'http://127.0.0.1:8081')

export const AGENT_TOKEN = process.env.QMS_AGENT_TOKEN ?? ''
export const SOURCE_TOKEN = process.env.QMS_SOURCE_TOKEN ?? ''
export const SOURCE_B_TOKEN = process.env.QMS_SOURCE_B_TOKEN ?? ''

export interface Credentials {
  company_name: string
  email: string
  password: string
}

export const QA: Credentials = {
  company_name: process.env.E2E_COMPANY_NAME ?? 'Synthetic Tenant A (development only)',
  email: process.env.E2E_QA_EMAIL ?? 'qa@example.test',
  password: process.env.E2E_QA_PASSWORD ?? 'QaPass123!',
}

export const DIRECTOR: Credentials = {
  company_name: process.env.E2E_COMPANY_NAME ?? 'Synthetic Tenant A (development only)',
  email: process.env.E2E_DIRECTOR_EMAIL ?? 'director@example.test',
  password: process.env.E2E_DIRECTOR_PASSWORD ?? 'Director456!',
}

export const TENANT_B_QA: Credentials = {
  company_name: process.env.E2E_TENANT_B_COMPANY_NAME ?? 'Synthetic Tenant B (development only)',
  email: process.env.E2E_TENANT_B_EMAIL ?? 'qa-b@example.test',
  password: process.env.E2E_TENANT_B_PASSWORD ?? 'QaPass456!',
}

export const OPERATOR: Credentials = {
  company_name: process.env.E2E_COMPANY_NAME ?? 'Synthetic Tenant A (development only)',
  email: process.env.E2E_OPERATOR_EMAIL ?? 'operator@example.test',
  password: process.env.E2E_OPERATOR_PASSWORD ?? 'Operator789!',
}

export interface ApiResult<T = Record<string, unknown>> {
  status: number
  body: T
  /** True when the platform answered from the stored result of the same key. */
  replayed: boolean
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
  method: 'GET' | 'POST' | 'PATCH' | 'PUT',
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
    replayed: response.headers.get('x-idempotent-replay') === 'true',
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

export async function recordSimulatedDelivery(token: string, outboxId: string): Promise<Record<string, unknown>> {
  return must(await call('POST', `/api/v1/outbox/${outboxId}/delivery-attempt`, {
    token,
    body: { outcome: 'DELIVERED', detail: 'E2E 模拟连接器投递；不代表实际状态已核实', dry_run: false },
  }), 200, 'record simulated delivery')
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
  syncRunId?: string
  quantity?: number
}

export async function createSourceRecord(
  input: SourceRecordInput,
  token: string = SOURCE_TOKEN,
): Promise<Record<string, unknown>> {
  const body: Record<string, unknown> = {
    source_system: input.sourceSystem,
    source_record_id: input.sourceRecordId,
    source_version: '1',
    site_id: input.siteId ?? 'SITE-A',
    occurred_at: input.occurredAt,
    unit: input.unit ?? 'cfu_per_25g',
    payload: input.payload,
    sync_run_id: input.syncRunId ?? uniqueRef('SYNC'),
    object_type: 'QUALITY_EVENT',
    dry_run: false,
  }
  if (input.objectId !== undefined) body.object_id = input.objectId
  if (input.quantity !== undefined) body.quantity = input.quantity

  const result = await call('POST', '/api/v1/source-records', { token, body })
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
  token?: string
}

export async function createEventFromSource(
  input: EventFromSourceInput,
): Promise<Record<string, unknown>> {
  const result = await call('POST', '/api/v1/events/from-source', {
    token: input.token ?? SOURCE_TOKEN,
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
      ai_generation: {
        model: 'qms-drafter-2026-11',
        prompt_version: 'draft-v3',
        input: '冷链温度曲线 2026-11-01 至 2026-11-03',
        rag_slices: [
          {
            source: 'controlled_document:batch cold chain clause 4.2',
            text: 'clause 4.2 cold chain limit',
          },
        ],
      },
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
  targetVersion: string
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
      target_version: input.targetVersion,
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

export interface ObjectRecordBody {
  id: string
  status: string
  version: number
  [key: string]: unknown
}

export async function createObjectRecord(
  token: string,
  objectType: string,
  payload: Record<string, unknown>,
): Promise<ObjectRecordBody> {
  const result = await call<ObjectRecordBody>('POST', `/api/v1/objects/${objectType}/records`, {
    token,
    body: { ...payload, dry_run: false },
  })
  return must(result, 201, `create ${objectType} record`)
}

export async function transitionObjectRecord(
  token: string,
  objectType: string,
  recordId: string,
  body: Record<string, unknown>,
): Promise<ApiResult> {
  return call('POST', `/api/v1/objects/${objectType}/records/${recordId}/transition`, {
    token,
    body: { ...body, dry_run: false },
  })
}

export async function getObjectRecord(
  token: string,
  objectType: string,
  recordId: string,
): Promise<ObjectRecordBody> {
  const result = await call<ObjectRecordBody>(
    'GET',
    `/api/v1/objects/${objectType}/records/${recordId}`,
    { token },
  )
  return must(result, 200, `get ${objectType} record ${recordId}`)
}

export interface SyncRunDeclaration {
  sourceSystem: string
  syncRunId: string
  declaredRecordCount: number
  declaredQuantity: number
  unit: string
  windowStart: string
  windowEnd: string
  runKind?: 'INCREMENTAL' | 'HISTORICAL_IMPORT'
  snapshotBoundary?: string
}

export async function declareSyncRun(
  input: SyncRunDeclaration,
  token: string = SOURCE_TOKEN,
): Promise<ApiResult> {
  const body: Record<string, unknown> = {
    source_system: input.sourceSystem,
    sync_run_id: input.syncRunId,
    declared_record_count: input.declaredRecordCount,
    declared_quantity: input.declaredQuantity,
    unit: input.unit,
    window_start: input.windowStart,
    window_end: input.windowEnd,
    dry_run: false,
  }
  if (input.runKind !== undefined) body.run_kind = input.runKind
  if (input.snapshotBoundary !== undefined) body.snapshot_boundary = input.snapshotBoundary

  return call('POST', '/api/v1/sync-runs', { token, body })
}

export async function recordSyncExplanation(
  runId: string,
  explanation: {
    dimension: 'RECORD_COUNT' | 'QUANTITY'
    difference: number
    reason: string
    named_owner: string
  },
  token: string,
): Promise<ApiResult> {
  return call('POST', `/api/v1/sync-runs/${runId}/explanations`, {
    token,
    body: { ...explanation, dry_run: false },
  })
}

export async function getSyncRun(token: string, runId: string): Promise<ApiResult> {
  return call('GET', `/api/v1/sync-runs/${runId}`, { token })
}

export async function listSourceFreshness(
  token: string,
): Promise<ApiResult<{ items: Array<Record<string, unknown>> }>> {
  return call('GET', '/api/v1/source-freshness', { token })
}

/**
 * The instant a source system is covered through. A reconciled run moves it
 * forward, so a run declared after it has to start at or before it.
 */
export async function sourceCheckpoint(token: string, system: string): Promise<string | null> {
  const freshness = must(await listSourceFreshness(token), 200, 'list source freshness')
  const item = freshness.items.find((entry) => entry.source_system === system)
  const checkpoint = item?.checkpoint as { covered_through?: string } | null | undefined
  return checkpoint?.covered_through ?? null
}

export function shiftHours(iso: string, hours: number): string {
  return new Date(new Date(iso).getTime() + hours * 3_600_000)
    .toISOString()
    .replace('.000Z', 'Z')
}

export async function setFreshnessPolicy(
  sourceSystem: string,
  maxAgeSeconds: number,
  token: string,
): Promise<ApiResult> {
  return call('PUT', `/api/v1/source-freshness/${sourceSystem}`, {
    token,
    body: { max_age_seconds: maxAgeSeconds },
  })
}

export interface SourceResponsibilityInput {
  dataset: string
  masterSystem: string
  businessOwner: string
  interfaceOwner: string
  accessScope: string
  qualityPurpose: string
  retentionRequirement: string
  riskLevel: 'LOW' | 'MEDIUM' | 'HIGH' | 'CRITICAL'
}

export async function setSourceResponsibility(
  sourceSystem: string,
  input: SourceResponsibilityInput,
  token: string,
): Promise<ApiResult> {
  return call('PUT', `/api/v1/source-responsibilities/${sourceSystem}`, {
    token,
    body: {
      dataset: input.dataset,
      master_system: input.masterSystem,
      business_owner: input.businessOwner,
      interface_owner: input.interfaceOwner,
      access_scope: input.accessScope,
      quality_purpose: input.qualityPurpose,
      retention_requirement: input.retentionRequirement,
      risk_level: input.riskLevel,
      dry_run: false,
    },
  })
}

export async function listSourceResponsibilities(
  token: string,
): Promise<ApiResult<{ items: Array<Record<string, unknown>> }>> {
  return call('GET', '/api/v1/source-responsibilities', { token })
}

export interface SourceContractInput {
  dataset: string
  riskLevel: 'LOW' | 'MEDIUM' | 'HIGH' | 'CRITICAL'
  requiredFields: Array<{ path: string; kind: 'TEXT' | 'NUMBER' | 'TIMESTAMP' | 'BOOLEAN' }>
  mappedFields: string[]
  denominator: 'DECLARED_RECORDS' | 'INGESTED_RECORDS'
  minimumCompletenessBps: number
  maxAgeSeconds?: number | undefined
  historyFrom?: string | undefined
  historyTo?: string | undefined
}

export async function setSourceContract(
  sourceSystem: string,
  input: SourceContractInput,
  token: string,
): Promise<ApiResult> {
  const body: Record<string, unknown> = {
    dataset: input.dataset,
    risk_level: input.riskLevel,
    required_fields: input.requiredFields,
    mapped_fields: input.mappedFields,
    denominator: input.denominator,
    minimum_completeness_bps: input.minimumCompletenessBps,
    dry_run: false,
  }
  if (input.maxAgeSeconds !== undefined) body.max_age_seconds = input.maxAgeSeconds
  if (input.historyFrom !== undefined) body.history_from = input.historyFrom
  if (input.historyTo !== undefined) body.history_to = input.historyTo

  return call('PUT', `/api/v1/source-contracts/${sourceSystem}`, { token, body })
}

export async function listSourceContracts(
  token: string,
): Promise<ApiResult<{ items: Array<Record<string, unknown>> }>> {
  return call('GET', '/api/v1/source-contracts', { token })
}

export async function contractReadiness(
  sourceSystem: string,
  token: string,
  syncRunId?: string,
): Promise<ApiResult<Record<string, unknown>>> {
  const query = syncRunId === undefined ? '' : `?sync_run_id=${encodeURIComponent(syncRunId)}`
  return call('GET', `/api/v1/source-contracts/${sourceSystem}/readiness${query}`, { token })
}
