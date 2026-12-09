import { expect, test } from '@playwright/test'
import {
  QA,
  TENANT_B_QA,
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
  uniqueRef,
} from './support/api'
import { loginAs, openBusinessPage } from './support/ui'

const SYSTEM = uniqueRef('E2E-OUTAGE')

/**
 * 断网恢复：源系统断网时未送达的围堵指令必须可见、可带原因重放并留痕，
 * 已送达的指令不得重放，另一租户既看不到也不能重放。
 * 人工身份（QA 会话）通过 API 操作，源系统与智能体令牌不进入浏览器。
 */
async function undeliveredCommand(token: string): Promise<{ outboxId: string; title: string }> {
  const lims = await createSourceRecord({
    sourceSystem: 'LIMS',
    sourceRecordId: uniqueRef('LIMS-OUTAGE'),
    occurredAt: new Date().toISOString(),
    payload: inspectionPayload('ABNORMAL', 42),
  })
  const title = uniqueRef('E2E 断网恢复')
  const event = await createEventFromSource({
    sourceRecordId: String(lims.id),
    title,
    description: '断网恢复用例：确定性规则触发',
  })

  const created = await call('POST', '/api/v1/containment-actions', {
    token,
    body: {
      event_id: String(event.id),
      action_type: 'LOT_HOLD',
      hold_reason: 'MICROBIOLOGICAL',
      target_source_system: SYSTEM,
      target_ref: 'LOT-2026-0001',
      target_version: '1',
      authorization_basis: { kind: 'HUMAN_DECISION', reference: 'QA-DECISION-0001' },
      quantity: 100,
      unit: 'kg',
      deadline_at: isoOffsetDays(30),
      dry_run: false,
    },
  })
  const action = must(created, 201, 'hold command')
  return { outboxId: String(action.outbox_message_id), title }
}

test('断网恢复：未送达指令可见、无原因拒绝重放、有原因重放后留痕且哈希链仍完整', async ({ page }) => {
  const qa = await loginApi(QA)
  const { outboxId } = await undeliveredCommand(qa.token)

  const listed = await call<{ items: Array<Record<string, unknown>> }>('GET', '/api/v1/outbox', {
    token: qa.token,
  })
  const items = must(listed, 200, 'list outbox').items
  const message = items.find((item) => item.id === outboxId)
  expect(message, '未送达的指令必须在发件箱可见').toBeDefined()
  expect(message?.status).toBe('PENDING')
  expect(message?.attempts).toBe(0)
  expect(typeof (message?.cloudevent as { type?: unknown })?.type).toBe('string')

  const refused = await call('POST', `/api/v1/outbox/${outboxId}/replay`, {
    token: qa.token,
    body: { dry_run: false },
  })
  expect(refused.status).toBe(422)
  expect(errorCode(refused.body)).toBe('VALIDATION_FAILED')

  const replayed = await call('POST', `/api/v1/outbox/${outboxId}/replay`, {
    token: qa.token,
    body: { reason: '源系统断网，指令未送达', dry_run: false },
  })
  const replayBody = must(replayed, 200, 'replay outbox')
  expect(replayBody.status).toBe('PENDING')
  expect(replayBody.attempts).toBe(1)

  const audit = await listAuditEntries(qa.token)
  expect(
    audit.some((item) => item.action === 'OUTBOX_REPLAYED'),
    '重放必须留痕',
  ).toBe(true)

  await loginAs(page)
  await openBusinessPage(page, '审计验真')
  await page.getByRole('button', { name: 'SM3 哈希链一键验真' }).click()
  await expect(page.getByText('哈希链完整')).toBeVisible()

  const delivered = await recordSimulatedDelivery(qa.token, outboxId)
  expect(delivered.status).toBe('PUBLISHED')
})

test('断网恢复：另一租户既看不到也不能重放未送达指令', async () => {
  const qa = await loginApi(QA)
  const { outboxId } = await undeliveredCommand(qa.token)

  const tenantB = await loginApi(TENANT_B_QA)
  const listed = await call<{ items: Array<Record<string, unknown>> }>('GET', '/api/v1/outbox', {
    token: tenantB.token,
  })
  const items = must(listed, 200, 'list outbox as tenant B').items
  expect(items.some((item) => item.id === outboxId)).toBe(false)

  const replayed = await call('POST', `/api/v1/outbox/${outboxId}/replay`, {
    token: tenantB.token,
    body: { reason: '越权重放', dry_run: false },
  })
  expect(replayed.status).toBe(404)
  expect(errorCode(replayed.body)).toBe('OUTBOX_MESSAGE_NOT_FOUND')

  const delivered = await recordSimulatedDelivery(qa.token, outboxId)
  expect(delivered.status).toBe('PUBLISHED')
})
