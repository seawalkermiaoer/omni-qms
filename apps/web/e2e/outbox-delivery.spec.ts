import { expect, test } from '@playwright/test'
import {
  QA,
  call,
  createEventFromSource,
  createSourceRecord,
  errorCode,
  inspectionPayload,
  isoOffsetDays,
  listAuditEntries,
  loginApi,
  must,
  uniqueRef,
} from './support/api'
import { loginAs, openBusinessPage } from './support/ui'

/**
 * 有限重试与死信：投递失败只重试有限次数，耗尽后进入死信并保留最后一次失败原因；
 * 死信不会被自动重试，只有带原因的人工重放才恢复预算；已送达的指令不再投递。
 * 人工身份（QA 会话）通过 API 操作，源系统与智能体令牌不进入浏览器。
 */
async function undeliveredCommand(token: string): Promise<{ outboxId: string }> {
  const lims = await createSourceRecord({
    sourceSystem: 'LIMS',
    sourceRecordId: uniqueRef('LIMS-DELIVERY'),
    occurredAt: new Date().toISOString(),
    payload: inspectionPayload('ABNORMAL', 42),
  })
  const event = await createEventFromSource({
    sourceRecordId: String(lims.id),
    title: uniqueRef('E2E 有限重试'),
    description: '有限重试用例：确定性规则触发',
  })

  const created = await call('POST', '/api/v1/containment-actions', {
    token,
    body: {
      event_id: String(event.id),
      action_type: 'LOT_HOLD',
      hold_reason: 'MICROBIOLOGICAL',
      target_source_system: uniqueRef('E2E-DELIVERY'),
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
  return { outboxId: String(action.outbox_message_id) }
}

test('有限重试：失败达上限进入死信，死信不自动重试，人工重放恢复预算且哈希链仍完整', async ({ page }) => {
  const qa = await loginApi(QA)
  const { outboxId } = await undeliveredCommand(qa.token)
  const path = `/api/v1/outbox/${outboxId}/delivery-attempt`

  for (let expected = 1; expected <= 4; expected += 1) {
    const attempted = await call('POST', path, {
      token: qa.token,
      body: { outcome: 'FAILED', detail: '源系统连接超时', dry_run: false },
    })
    const body = must(attempted, 200, 'delivery attempt')
    expect(body.status).toBe('PENDING')
    expect(body.attempts).toBe(expected)
    expect(body.max_attempts).toBe(5)
  }

  const last = await call('POST', path, {
    token: qa.token,
    body: { outcome: 'FAILED', detail: '源系统连接超时', dry_run: false },
  })
  const dead = must(last, 200, 'last allowed attempt')
  expect(dead.status).toBe('DEAD_LETTER')
  expect(dead.attempts).toBe(5)

  const refused = await call('POST', path, {
    token: qa.token,
    body: { outcome: 'FAILED', detail: '死信后再次尝试', dry_run: false },
  })
  expect(refused.status).toBe(409)
  expect(errorCode(refused.body)).toBe('OUTBOX_DEAD_LETTERED')

  const listed = await call<{ items: Array<Record<string, unknown>> }>('GET', '/api/v1/outbox', {
    token: qa.token,
  })
  const message = must(listed, 200, 'list outbox').items.find((item) => item.id === outboxId)
  expect(message?.status).toBe('DEAD_LETTER')
  expect(message?.last_error).toBe('源系统连接超时')

  const replayed = await call('POST', `/api/v1/outbox/${outboxId}/replay`, {
    token: qa.token,
    body: { reason: '源系统恢复，人工重放', dry_run: false },
  })
  const replayBody = must(replayed, 200, 'replay dead letter')
  expect(replayBody.status).toBe('PENDING')
  expect(replayBody.attempts).toBe(0)

  const audit = await listAuditEntries(qa.token)
  expect(
    audit.some((item) => item.action === 'OUTBOX_DELIVERY_ATTEMPT'),
    '每次投递尝试都必须留痕',
  ).toBe(true)

  await loginAs(page)
  await openBusinessPage(page, '审计验真')
  await page.getByRole('button', { name: 'SM3 哈希链一键验真' }).click()
  await expect(page.getByText('哈希链完整')).toBeVisible()

  const delivered = await call('POST', path, {
    token: qa.token,
    body: { outcome: 'DELIVERED', detail: 'E2E 模拟连接器恢复投递', dry_run: false },
  })
  expect(must(delivered, 200, 'deliver the replayed command').status).toBe('PUBLISHED')

  const final = await call<{ items: Array<Record<string, unknown>> }>('GET', '/api/v1/outbox?limit=500', {
    token: qa.token,
  })
  expect(must(final, 200, 'final outbox').items.find((item) => item.id === outboxId)?.status).toBe('PUBLISHED')
})

test('已送达的指令不再投递', async () => {
  const qa = await loginApi(QA)
  const { outboxId } = await undeliveredCommand(qa.token)
  const path = `/api/v1/outbox/${outboxId}/delivery-attempt`

  const delivered = await call('POST', path, {
    token: qa.token,
    body: { outcome: 'DELIVERED', dry_run: false },
  })
  const body = must(delivered, 200, 'delivered attempt')
  expect(body.status).toBe('PUBLISHED')
  expect(body.attempts).toBe(1)

  const refused = await call('POST', path, {
    token: qa.token,
    body: { outcome: 'FAILED', detail: '已送达后再次投递', dry_run: false },
  })
  expect(refused.status).toBe(409)
  expect(errorCode(refused.body)).toBe('OUTBOX_ALREADY_PUBLISHED')
})
