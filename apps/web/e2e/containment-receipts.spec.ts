import { expect, test } from '@playwright/test'
import {
  QA,
  SOURCE_TOKEN,
  call,
  createEventFromSource,
  createSourceRecord,
  errorCode,
  getEvent,
  inspectionPayload,
  isoOffsetDays,
  loginApi,
  must,
  recordSimulatedDelivery,
  sourceEvidenceRef,
  uniqueRef,
} from './support/api'

/**
 * 回执的失败路径：源系统拒绝即失败并阻断结案；重复回执只生效一次，已核实的
 * 冻结不会被后来的回执改口降级。
 */

const SYSTEM = 'WMS'

async function heldEvent(prefix: string): Promise<{
  sourceId: string
  eventId: string
  actionId: string
  commandId: string
  outboxId: string
}> {
  const lims = await createSourceRecord({
    sourceSystem: 'LIMS',
    sourceRecordId: uniqueRef('LIMS-RECEIPT'),
    occurredAt: new Date().toISOString(),
    payload: inspectionPayload('ABNORMAL', 42),
  })
  const event = await createEventFromSource({
    sourceRecordId: String(lims.id),
    title: uniqueRef(prefix),
    description: '回执失败路径用例：确定性规则触发',
  })
  const held = must(
    await call('POST', '/api/v1/containment-actions', {
      token: (await loginApi(QA)).token,
      body: {
        event_id: String(event.id),
        action_type: 'LOT_HOLD',
        hold_reason: 'MICROBIOLOGICAL',
        target_source_system: SYSTEM,
        target_ref: uniqueRef('LOT-2026'),
        target_version: '1',
        authorization_basis: { kind: 'HUMAN_DECISION', reference: 'QA-DECISION-0001' },
        quantity: 100,
        unit: 'kg',
        deadline_at: isoOffsetDays(30),
        dry_run: false,
      },
    }),
    201,
    '下发冻结命令',
  )
  return {
    sourceId: String(lims.id),
    eventId: String(event.id),
    actionId: String(held.id),
    commandId: String(held.command_id),
    outboxId: String(held.outbox_message_id),
  }
}

function ackBody(
  commandId: string,
  sourceId: string,
  status: string,
  actualState: string,
): Record<string, unknown> {
  return {
    command_id: commandId,
    target_version: '1',
    source_system: SYSTEM,
    status,
    actual_state: actualState,
    evidence: sourceEvidenceRef(sourceId),
    dry_run: false,
  }
}

test('源系统拒绝回执即失败，且失败必须阻断结案', async () => {
  const qa = await loginApi(QA)
  const { sourceId, eventId, actionId, commandId, outboxId } = await heldEvent('E2E 回执被拒绝')

  const rejected = must(
    await call('POST', `/api/v1/containment-actions/${actionId}/source-ack`, {
      token: SOURCE_TOKEN,
      body: ackBody(commandId, sourceId, 'REJECTED', 'NOT_HELD'),
    }),
    200,
    '源系统拒绝回执',
  )
  expect(rejected.status).toBe('FAILED')

  const event = await getEvent(qa.token, eventId)
  const blockers = (
    event.closure_assessment as { blockers: Array<{ code: string }> }
  ).blockers.map((blocker) => blocker.code)
  expect(blockers).toContain('CONTAINMENT_FAILED')

  const delivered = await recordSimulatedDelivery(qa.token, outboxId)
  expect(delivered.status).toBe('PUBLISHED')
})

test('重复回执只生效一次，已核实的冻结不会被改口降级', async () => {
  const qa = await loginApi(QA)
  const { sourceId, actionId, commandId, outboxId } = await heldEvent('E2E 重复回执')
  const sourceToken = SOURCE_TOKEN

  const key = uniqueRef('ACK')
  const verifying = ackBody(commandId, sourceId, 'VERIFIED', 'HELD')
  const first = must(
    await call('POST', `/api/v1/containment-actions/${actionId}/source-ack`, {
      token: sourceToken,
      idempotencyKey: key,
      body: verifying,
    }),
    200,
    '第一次核实回执',
  )
  expect(first.status).toBe('VERIFIED')

  const replay = await call('POST', `/api/v1/containment-actions/${actionId}/source-ack`, {
    token: sourceToken,
    idempotencyKey: key,
    body: verifying,
  })
  expect([200, 409]).toContain(replay.status)
  if (replay.status === 200) {
    expect(replay.replayed).toBe(true)
  }

  // 同一命令再来一条声称未隔离的回执，也不得把已核实的冻结降级。
  const downgrading = await call('POST', `/api/v1/containment-actions/${actionId}/source-ack`, {
    token: sourceToken,
    body: ackBody(commandId, sourceId, 'ACCEPTED', 'NOT_HELD'),
  })
  expect(downgrading.status).toBe(409)
  expect(errorCode(downgrading.body)).toBe('CONTAINMENT_ALREADY_VERIFIED')

  const listed = must(
    await call<{ items: Array<Record<string, unknown>> }>(
      'GET',
      '/api/v1/containment-actions?limit=1000',
      { token: qa.token },
    ),
    200,
    '列出冻结命令',
  )
  const action = listed.items.find((item) => String(item.id) === actionId)
  expect(action?.status).toBe('VERIFIED')

  const delivered = await recordSimulatedDelivery(qa.token, outboxId)
  expect(delivered.status).toBe('PUBLISHED')
})
