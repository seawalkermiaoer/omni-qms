import { expect, test } from '@playwright/test'
import {
  AGENT_TOKEN,
  QA,
  call,
  createEventFromSource,
  createSourceRecord,
  errorCode,
  inspectionPayload,
  isoOffsetDays,
  listAuditEntries,
  listContainmentActions,
  loginApi,
  must,
  sourceEvidenceRef,
  uniqueRef,
} from './support/api'
import { loginAs, openEvent } from './support/ui'

/**
 * 人工兜底：指令始终没有到达源系统时，由被授权的人现场核实并留痕。
 * 兜底必须写明原因并附证据，必须审计，智能体永远不能记录，
 * 且绝不能把已核实的冻结改回未冻结，也绝不能冒充源系统回执。
 * 人工身份（QA 会话）通过 API 操作，源系统与智能体令牌不进入浏览器。
 */
async function pendingHold(token: string): Promise<{
  actionId: string
  evidenceId: string
  title: string
}> {
  const lims = await createSourceRecord({
    sourceSystem: 'LIMS',
    sourceRecordId: uniqueRef('LIMS-FALLBACK'),
    occurredAt: new Date().toISOString(),
    payload: inspectionPayload('ABNORMAL', 42),
  })
  const title = uniqueRef('E2E 人工兜底')
  const event = await createEventFromSource({
    sourceRecordId: String(lims.id),
    title,
    description: '人工兜底用例：确定性规则触发',
  })

  const created = await call('POST', '/api/v1/containment-actions', {
    token,
    body: {
      event_id: String(event.id),
      action_type: 'LOT_HOLD',
      hold_reason: 'MICROBIOLOGICAL',
      target_source_system: uniqueRef('E2E-FALLBACK'),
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
  for (let attempt = 1; attempt <= 5; attempt += 1) {
    const delivery = must(await call('POST', `/api/v1/outbox/${action.outbox_message_id}/delivery-attempt`, {
      token,
      body: { outcome: 'FAILED', detail: 'E2E 模拟持续断网，指令未送达', dry_run: false },
    }), 200, 'record simulated outage')
    expect(delivery.status).toBe(attempt === 5 ? 'DEAD_LETTER' : 'PENDING')
  }
  return { actionId: String(action.id), evidenceId: String(lims.id), title }
}

function fallbackBody(evidenceId: string, reason: string, actualState: string): Record<string, unknown> {
  return {
    reason,
    actual_state: actualState,
    evidence: sourceEvidenceRef(evidenceId),
    dry_run: false,
  }
}

async function holdState(
  token: string,
  actionId: string,
): Promise<{ status: string; verificationKind: string | null }> {
  const items = await listContainmentActions(token)
  const found = items.find((item) => item.id === actionId)
  if (found === undefined) throw new Error(`containment action ${actionId} must be listed`)
  return {
    status: String(found.status),
    verificationKind: found.verification_kind === undefined ? null : (found.verification_kind as string | null),
  }
}

test('人工兜底：智能体被拒、缺原因或缺证据被拒、授权人兜底后留痕且界面不得表述为源系统回执', async ({ page }) => {
  const qa = await loginApi(QA)
  const { actionId, evidenceId, title } = await pendingHold(qa.token)
  const path = `/api/v1/containment-actions/${actionId}/manual-fallback`

  const byAgent = await call('POST', path, {
    token: AGENT_TOKEN,
    body: fallbackBody(evidenceId, '智能体声称现场已冻结', 'HELD'),
  })
  expect(byAgent.status).toBe(403)
  expect((await holdState(qa.token, actionId)).status).toBe('PENDING')

  const withoutReason = await call('POST', path, {
    token: qa.token,
    body: fallbackBody(evidenceId, '   ', 'HELD'),
  })
  expect(withoutReason.status).toBe(422)
  expect(errorCode(withoutReason.body)).toBe('CONTAINMENT_FALLBACK_REQUIRES_REASON')

  const withoutEvidence = await call('POST', path, {
    token: qa.token,
    body: { reason: '现场已冻结', actual_state: 'HELD', evidence: [], dry_run: false },
  })
  expect(withoutEvidence.status).toBe(422)
  expect(errorCode(withoutEvidence.body)).toBe('CONTAINMENT_VERIFIED_REQUIRES_EVIDENCE')
  expect((await holdState(qa.token, actionId)).status).toBe('PENDING')

  const attested = await call('POST', path, {
    token: qa.token,
    body: fallbackBody(evidenceId, '源系统断网，现场已贴封条并拍照留存', 'HELD'),
  })
  const body = must(attested, 200, 'manual fallback')
  expect(body.status).toBe('VERIFIED')
  expect(body.previous_status).toBe('PENDING')

  const verified = await holdState(qa.token, actionId)
  expect(verified.status).toBe('VERIFIED')
  expect(verified.verificationKind).toBe('MANUAL_FALLBACK')

  const audit = await listAuditEntries(qa.token)
  expect(
    audit.some((item) => item.action === 'CONTAINMENT_MANUAL_FALLBACK'),
    '人工兜底必须留痕',
  ).toBe(true)

  await loginAs(page)
  await openEvent(page, title)
  await expect(page.getByText('现场兜底核实已冻结')).toBeVisible()
  await expect(page.getByText('源系统报告已冻结')).toHaveCount(0)
})

test('人工兜底：已核实的冻结不得被事后改口降级', async () => {
  const qa = await loginApi(QA)
  const { actionId, evidenceId } = await pendingHold(qa.token)
  const path = `/api/v1/containment-actions/${actionId}/manual-fallback`

  const attested = await call('POST', path, {
    token: qa.token,
    body: fallbackBody(evidenceId, '现场已冻结', 'HELD'),
  })
  must(attested, 200, 'manual fallback')

  const downgraded = await call('POST', path, {
    token: qa.token,
    body: fallbackBody(evidenceId, '事后改口', 'NOT_HELD'),
  })
  expect(downgraded.status).toBe(409)
  expect(errorCode(downgraded.body)).toBe('CONTAINMENT_ALREADY_VERIFIED')
  expect((await holdState(qa.token, actionId)).status).toBe('VERIFIED')
})
