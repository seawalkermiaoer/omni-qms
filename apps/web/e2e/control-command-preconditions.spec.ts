import { expect, test } from '@playwright/test'
import {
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
import { eventRecordDrawer, loginAs, openEvent } from './support/ui'

/**
 * 控制命令前置条件：唯一 ID、目标与版本、授权依据、截止时间；回执必须针对
 * 命令所依据的目标版本；过期的命令不再投递，也不再重放。
 */

const SYSTEM = 'WMS'

async function eventFromLims(prefix: string): Promise<{
  sourceId: string
  eventId: string
  title: string
}> {
  const lims = await createSourceRecord({
    sourceSystem: 'LIMS',
    sourceRecordId: uniqueRef('LIMS-CMD'),
    occurredAt: new Date().toISOString(),
    payload: inspectionPayload('ABNORMAL', 42),
  })
  const event = await createEventFromSource({
    sourceRecordId: String(lims.id),
    title: uniqueRef(prefix),
    description: '控制命令前置条件用例：确定性规则触发',
  })
  return { sourceId: String(lims.id), eventId: String(event.id), title: String(event.title) }
}

function commandBody(eventId: string, targetRef: string): Record<string, unknown> {
  return {
    event_id: eventId,
    action_type: 'LOT_HOLD',
    hold_reason: 'MICROBIOLOGICAL',
    target_source_system: SYSTEM,
    target_ref: targetRef,
    target_version: '1',
    authorization_basis: { kind: 'HUMAN_DECISION', reference: 'QA-DECISION-0001' },
    quantity: 100,
    unit: 'kg',
    deadline_at: isoOffsetDays(30),
    dry_run: false,
  }
}

test('控制命令前置条件：唯一 ID、目标版本、授权依据与截止时间缺一不可', async () => {
  const qa = await loginApi(QA)
  const { eventId } = await eventFromLims('E2E 命令前置条件')
  const targetRef = uniqueRef('LOT-2026')

  const withoutVersion = commandBody(eventId, targetRef)
  delete withoutVersion.target_version
  const refusedVersion = await call('POST', '/api/v1/containment-actions', {
    token: qa.token,
    body: withoutVersion,
  })
  expect(refusedVersion.status).toBe(422)
  expect(errorCode(refusedVersion.body)).toBe('COMMAND_TARGET_VERSION_REQUIRED')

  const withoutBasis = commandBody(eventId, targetRef)
  delete withoutBasis.authorization_basis
  const refusedBasis = await call('POST', '/api/v1/containment-actions', {
    token: qa.token,
    body: withoutBasis,
  })
  expect(refusedBasis.status).toBe(422)
  expect(errorCode(refusedBasis.body)).toBe('COMMAND_AUTHORIZATION_BASIS_REQUIRED')

  const unknownKind = commandBody(eventId, targetRef)
  unknownKind.authorization_basis = { kind: 'VIBES', reference: 'QA-DECISION-0001' }
  const refusedKind = await call('POST', '/api/v1/containment-actions', {
    token: qa.token,
    body: unknownKind,
  })
  expect(refusedKind.status).toBe(422)
  expect(errorCode(refusedKind.body)).toBe('COMMAND_AUTHORIZATION_KIND_UNKNOWN')

  const pastDeadline = commandBody(eventId, targetRef)
  pastDeadline.deadline_at = isoOffsetDays(-1)
  const refusedDeadline = await call('POST', '/api/v1/containment-actions', {
    token: qa.token,
    body: pastDeadline,
  })
  expect(refusedDeadline.status).toBe(422)
  expect(errorCode(refusedDeadline.body)).toBe('COMMAND_DEADLINE_IN_PAST')

  const commandId = uniqueRef('CMD')
  const issued = await call('POST', '/api/v1/containment-actions', {
    token: qa.token,
    body: { ...commandBody(eventId, targetRef), command_id: commandId },
  })
  const action = must(issued, 201, 'hold command')
  expect(action.command_id).toBe(commandId)
  expect(action.target_version).toBe('1')
  expect(action.authorization_basis).toEqual({
    kind: 'HUMAN_DECISION',
    reference: 'QA-DECISION-0001',
  })

  const duplicate = await call('POST', '/api/v1/containment-actions', {
    token: qa.token,
    body: { ...commandBody(eventId, targetRef), command_id: commandId },
  })
  expect(duplicate.status).toBe(409)
  expect(errorCode(duplicate.body)).toBe('COMMAND_ID_NOT_UNIQUE')

  const audit = await listAuditEntries(qa.token)
  const entry = audit.find(
    (item) => item.action === 'CONTAINMENT_COMMAND_ISSUED' && item.object_id === String(action.id),
  )
  expect(entry, '下发命令必须留痕').toBeTruthy()
  const payload = entry?.payload as Record<string, unknown>
  expect(payload?.target_version).toBe('1')
  expect((payload?.authorization_basis as Record<string, unknown>)?.kind).toBe('HUMAN_DECISION')

  const delivered = await recordSimulatedDelivery(qa.token, String(action.outbox_message_id))
  expect(delivered.status).toBe('PUBLISHED')
})

test('回执必须针对命令所依据的目标版本；过期的命令不再投递也不再重放', async () => {
  const qa = await loginApi(QA)
  const { sourceId, eventId } = await eventFromLims('E2E 命令版本与过期')
  const targetRef = uniqueRef('LOT-2026')

  const issued = await call('POST', '/api/v1/containment-actions', {
    token: qa.token,
    body: commandBody(eventId, targetRef),
  })
  const action = must(issued, 201, 'hold command')
  const actionId = String(action.id)
  const commandId = String(action.command_id)

  const moved = await ackContainment({
    sourceSystem: SYSTEM,
    actionId,
    commandId,
    targetVersion: '2',
    status: 'ACCEPTED',
    actualState: 'UNKNOWN',
    evidence: sourceEvidenceRef(sourceId),
  })
  expect(moved.status).toBe(409)
  expect(errorCode(moved.body)).toBe('COMMAND_TARGET_VERSION_MISMATCH')

  const acked = await ackContainment({
    sourceSystem: SYSTEM,
    actionId,
    commandId,
    targetVersion: '1',
    status: 'ACCEPTED',
    actualState: 'HELD',
    evidence: sourceEvidenceRef(sourceId),
  })
  expect(acked.status).toBe(200)

  // A command that passed its deadline is never delivered again and never replayed.
  const expiring = await call('POST', '/api/v1/containment-actions', {
    token: qa.token,
    body: commandBody(eventId, uniqueRef('LOT-2026')),
  })
  const expiringAction = must(expiring, 201, 'second hold command')
  const outboxId = String(expiringAction.outbox_message_id)

  const expired = await call('POST', `/api/v1/outbox/${outboxId}/delivery-attempt`, {
    token: qa.token,
    body: { outcome: 'EXPIRED', detail: '命令已过截止时间', dry_run: false },
  })
  const expiredMessage = must(expired, 200, 'record the expired command')
  expect(expiredMessage.status).toBe('EXPIRED')
  expect(expiredMessage.expired_at).toBeTruthy()

  const replayed = await call('POST', `/api/v1/outbox/${outboxId}/replay`, {
    token: qa.token,
    body: { reason: '源系统恢复', dry_run: false },
  })
  expect(replayed.status).toBe(409)
  expect(errorCode(replayed.body)).toBe('OUTBOX_EXPIRED')

  const retried = await call('POST', `/api/v1/outbox/${outboxId}/delivery-attempt`, {
    token: qa.token,
    body: { outcome: 'FAILED', detail: '再次尝试', dry_run: false },
  })
  expect(retried.status).toBe(409)
  expect(errorCode(retried.body)).toBe('OUTBOX_EXPIRED')

  const delivered = await recordSimulatedDelivery(qa.token, String(action.outbox_message_id))
  expect(delivered.status).toBe('PUBLISHED')
})

test('界面发起围堵必须填写目标版本与授权依据', async ({ page }) => {
  const { title, eventId } = await eventFromLims('E2E 命令界面前置条件')

  await loginAs(page)
  await openEvent(page, title)

  const eventDrawer = eventRecordDrawer(page)
  await eventDrawer.locator('.containment-list').getByRole('button', { name: '新增记录', exact: true }).click()
  const form = eventDrawer.locator('.containment-form')
  await expect(form).toBeVisible()
  const containmentDrawer = eventDrawer.locator('.containment-list > dialog[open]')
  await expect.poll(() => containmentDrawer.evaluate((element) => element.matches(':modal'))).toBe(true)
  await expect(eventDrawer.locator('.event-workbench')).toBeVisible()
  await form.getByLabel('围堵原因').fill('MICROBIOLOGICAL')
  await form.getByLabel('目标系统').fill(SYSTEM)
  await form.getByLabel('目标对象').fill('LOT-2026-0001')
  await form.getByLabel('数量', { exact: true }).fill('100')
  await form.getByLabel('截止时间').fill(isoOffsetDays(30))

  await form.getByRole('button', { name: '发起围堵' }).click()
  await expect(form.getByRole('alert')).toContainText('必须填写目标版本')

  await form.getByLabel('目标版本').fill('1')
  await form.getByRole('button', { name: '发起围堵' }).click()
  await expect(form.getByRole('alert')).toContainText('必须填写授权依据')

  await form.getByLabel('授权依据种类').selectOption('HUMAN_DECISION')
  await form.getByLabel('授权依据', { exact: true }).fill('QA-DECISION-0001')
  const responsePromise = page.waitForResponse(
    (response) =>
      response.request().method() === 'POST' &&
      new URL(response.url()).pathname === '/api/v1/containment-actions',
  )
  await form.getByRole('button', { name: '发起围堵' }).click()
  const response = await responsePromise
  expect(response.status()).toBe(201)
  expect(response.request().postDataJSON().event_id).toBe(eventId)
  const action: Record<string, unknown> = await response.json()
  expect(action.event_id).toBe(eventId)
  await expect(form).toHaveCount(0)

  await expect(eventDrawer.getByText('LOT_HOLD LOT-2026-0001')).toBeVisible()

  const qa = await loginApi(QA)
  const delivered = await recordSimulatedDelivery(qa.token, String(action.outbox_message_id))
  expect(delivered.status).toBe('PUBLISHED')
})
