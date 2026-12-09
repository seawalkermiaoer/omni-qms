import { expect, test } from '@playwright/test'
import {
  AGENT_TOKEN,
  QA,
  ackContainment,
  call,
  createEventFromSource,
  createSourceRecord,
  errorCode,
  inspectionPayload,
  isoOffsetDays,
  listAuditEntries,
  loginApi,
  must,
  recordSimulatedDelivery,
  sourceEvidenceRef,
  uniqueRef,
} from './support/api'

/**
 * 并发发运与出货承诺：只有源系统支持并发发运原子拦截，并且有冻结与发运竞争
 * 测试证据时，平台才可承诺阻止出货；否则必须落实现场兜底，且回执永远不能
 * 制造出这个承诺。
 */

const SYSTEM = 'WMS'
const UNDECLARED_SYSTEM = uniqueRef('E2E-UNDECLARED')

interface InterceptionBody {
  source_system: string
  may_promise_blocked: boolean
  blockers: Array<{ code: string; message: string }>
  entry: {
    capability: string
    concurrency_test_ref: string | null
    remediation: string | null
    onsite_fallback: { owner_name: string; instruction: string } | null
  } | null
}

async function eventFromLims(prefix: string): Promise<{
  sourceId: string
  eventId: string
}> {
  const lims = await createSourceRecord({
    sourceSystem: 'LIMS',
    sourceRecordId: uniqueRef('LIMS-INTERCEPT'),
    occurredAt: new Date().toISOString(),
    payload: inspectionPayload('ABNORMAL', 42),
  })
  const event = await createEventFromSource({
    sourceRecordId: String(lims.id),
    title: uniqueRef(prefix),
    description: '并发发运承诺用例：确定性规则触发',
  })
  return { sourceId: String(lims.id), eventId: String(event.id) }
}

function holdBody(
  eventId: string,
  targetRef: string,
  promise: boolean,
  system: string = SYSTEM,
): Record<string, unknown> {
  return {
    event_id: eventId,
    action_type: 'LOT_HOLD',
    hold_reason: 'MICROBIOLOGICAL',
    target_source_system: system,
    target_ref: targetRef,
    target_version: '1',
    authorization_basis: { kind: 'HUMAN_DECISION', reference: 'QA-DECISION-0001' },
    quantity: 100,
    unit: 'kg',
    deadline_at: isoOffsetDays(30),
    promise_shipment_block: promise,
    dry_run: false,
  }
}

async function readInterception(
  token: string,
  system: string = SYSTEM,
): Promise<InterceptionBody> {
  return must(
    await call<InterceptionBody>('GET', `/api/v1/source-interception/${system}`, { token }),
    200,
    '读取源系统拦截能力',
  )
}

async function registerInterception(
  token: string,
  body: Record<string, unknown>,
  system: string = SYSTEM,
): Promise<InterceptionBody> {
  return must(
    await call<InterceptionBody>('PUT', `/api/v1/source-interception/${system}`, {
      token,
      body: { ...body, dry_run: false },
    }),
    200,
    '登记源系统拦截能力',
  )
}

function blockerCodes(body: InterceptionBody): string[] {
  return body.blockers.map((blocker) => blocker.code)
}

test('未登记拦截能力的源系统不得承诺阻止出货', async () => {
  const qa = await loginApi(QA)

  const undeclared = await readInterception(qa.token, UNDECLARED_SYSTEM)
  expect(undeclared.may_promise_blocked).toBe(false)
  expect(blockerCodes(undeclared)).toEqual(['INTERCEPTION_CAPABILITY_UNDECLARED'])
  expect(undeclared.entry).toBeNull()

  const { eventId } = await eventFromLims('E2E 未登记拦截能力')
  const refused = await call('POST', '/api/v1/containment-actions', {
    token: qa.token,
    body: holdBody(eventId, uniqueRef('LOT-2026'), true, UNDECLARED_SYSTEM),
  })
  expect(refused.status).toBe(422)
  expect(errorCode(refused.body)).toBe('INTERCEPTION_PROMISE_REFUSED')
  const details = (refused.body as { details: { blockers: Array<{ code: string }> } }).details
  expect(details.blockers.map((blocker) => blocker.code)).toContain(
    'INTERCEPTION_CAPABILITY_UNDECLARED',
  )

  // 冻结本身仍然可以下发，只是不能承诺已阻止出货。
  const held = must(
    await call('POST', '/api/v1/containment-actions', {
      token: qa.token,
      body: holdBody(eventId, uniqueRef('LOT-2026'), false, UNDECLARED_SYSTEM),
    }),
    201,
    '下发不带承诺的冻结命令',
  )
  expect(held.shipment_block_promised).toBe(false)

  const actions = (await listAuditEntries(qa.token)).map((entry) => String(entry.action))
  expect(actions).toContain('SECURITY_INTERCEPTION_PROMISE_REJECTED')
  expect((await recordSimulatedDelivery(qa.token, String(held.outbox_message_id))).status).toBe('PUBLISHED')
  expect((await readInterception(qa.token, UNDECLARED_SYSTEM)).may_promise_blocked).toBe(false)
})

test('只有人才能登记源系统的拦截能力', async () => {
  const refused = await call('PUT', `/api/v1/source-interception/${SYSTEM}`, {
    token: AGENT_TOKEN,
    body: { capability: 'ATOMIC', concurrency_test_ref: 'RACE-AGENT', dry_run: false },
  })
  expect(refused.status).toBe(403)
  expect(errorCode(refused.body)).toBe('INTERCEPTION_HUMAN_ONLY')

  const qa = await loginApi(QA)
  const actions = (await listAuditEntries(qa.token)).map((entry) => String(entry.action))
  expect(actions).toContain('SECURITY_INTERCEPTION_REJECTED')
})

test('不支持原子拦截的源系统必须落实具名现场兜底，且永远不得承诺', async () => {
  const qa = await loginApi(QA)

  const withoutFallback = await registerInterception(qa.token, { capability: 'NOT_ATOMIC' })
  expect(withoutFallback.may_promise_blocked).toBe(false)
  expect(blockerCodes(withoutFallback)).toEqual([
    'INTERCEPTION_NOT_ATOMIC',
    'INTERCEPTION_FALLBACK_MISSING',
  ])

  const { eventId } = await eventFromLims('E2E 非原子拦截')
  const refused = await call('POST', '/api/v1/containment-actions', {
    token: qa.token,
    body: holdBody(eventId, uniqueRef('LOT-2026'), true),
  })
  expect(refused.status).toBe(422)
  expect(errorCode(refused.body)).toBe('INTERCEPTION_PROMISE_REFUSED')

  const withFallback = await registerInterception(qa.token, {
    capability: 'NOT_ATOMIC',
    onsite_fallback: {
      owner_name: '仓储班长',
      instruction: '冻结实物并逐托盘核对后回传照片',
    },
  })
  expect(blockerCodes(withFallback)).toEqual(['INTERCEPTION_NOT_ATOMIC'])
  expect(withFallback.entry?.onsite_fallback?.owner_name).toBe('仓储班长')
  expect(withFallback.may_promise_blocked).toBe(false)

  const stillRefused = await call('POST', '/api/v1/containment-actions', {
    token: qa.token,
    body: holdBody(eventId, uniqueRef('LOT-2026'), true),
  })
  expect(stillRefused.status).toBe(422)
  expect(errorCode(stillRefused.body)).toBe('INTERCEPTION_PROMISE_REFUSED')
})

test('原子能力必须有冻结与发运竞争测试证据才可承诺', async () => {
  const qa = await loginApi(QA)

  const untested = await registerInterception(qa.token, { capability: 'ATOMIC' })
  expect(untested.may_promise_blocked).toBe(false)
  expect(blockerCodes(untested)).toEqual(['INTERCEPTION_CONCURRENCY_TEST_MISSING'])

  const { eventId } = await eventFromLims('E2E 原子拦截')
  const refused = await call('POST', '/api/v1/containment-actions', {
    token: qa.token,
    body: holdBody(eventId, uniqueRef('LOT-2026'), true),
  })
  expect(refused.status).toBe(422)
  expect(errorCode(refused.body)).toBe('INTERCEPTION_PROMISE_REFUSED')

  const raceRef = uniqueRef('RACE-WMS')
  const proven = await registerInterception(qa.token, {
    capability: 'ATOMIC',
    concurrency_test_ref: raceRef,
  })
  expect(proven.may_promise_blocked).toBe(true)
  expect(blockerCodes(proven)).toEqual([])
  expect(proven.entry?.concurrency_test_ref).toBe(raceRef)

  const held = must(
    await call('POST', '/api/v1/containment-actions', {
      token: qa.token,
      body: holdBody(eventId, uniqueRef('LOT-2026'), true),
    }),
    201,
    '对已证明原子拦截的源系统承诺阻止出货',
  )
  expect(held.shipment_block_promised).toBe(true)

  const actions = (await listAuditEntries(qa.token)).map((entry) => String(entry.action))
  expect(actions).toContain('SOURCE_INTERCEPTION_SET')
  expect((await recordSimulatedDelivery(qa.token, String(held.outbox_message_id))).status).toBe('PUBLISHED')
})

test('回执核实实际状态，但永远不能制造出货承诺', async () => {
  const qa = await loginApi(QA)
  const { sourceId, eventId } = await eventFromLims('E2E 回执不制造承诺')

  const held = must(
    await call('POST', '/api/v1/containment-actions', {
      token: qa.token,
      body: holdBody(eventId, uniqueRef('LOT-2026'), false),
    }),
    201,
    '下发不带承诺的冻结命令',
  )
  expect(held.shipment_block_promised).toBe(false)

  const acked = must(
    await ackContainment({
      actionId: String(held.id),
      commandId: String(held.command_id),
      targetVersion: '1',
      status: 'VERIFIED',
      actualState: 'HELD',
      evidence: sourceEvidenceRef(sourceId),
      sourceSystem: SYSTEM,
    }),
    200,
    '源系统回执核实',
  )
  expect(acked.status).toBe('VERIFIED')
  expect(acked.shipment_block_promised).toBe(false)
  expect((await recordSimulatedDelivery(qa.token, String(held.outbox_message_id))).status).toBe('PUBLISHED')
})
