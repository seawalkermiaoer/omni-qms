import { expect, test } from '@playwright/test'
import {
  AGENT_TOKEN,
  QA,
  call,
  createAgentDraft,
  errorCode,
  findEffectiveDocument,
  getEvent,
  isoOffsetDays,
  listAuditEntries,
  loginApi,
  must,
  uniqueRef,
} from './support/api'
import { loginAs, openEvent } from './support/ui'

/**
 * Act-As 委托验收。
 *
 * 委托是服务端授权：Agent 只能引用一个已存在的授权编号，身份仍然来自它自己的
 * 服务令牌。人工授予与撤销由验收进程用 QA 会话发起（等同管理员命令行），
 * Agent 动作走 API，人工复核走界面。
 */
test('Act-As 委托：服务端授权、范围限制、撤销与审计', async ({ page }) => {
  const qa = await loginApi(QA)
  const document = await findEffectiveDocument(qa.token)
  const agentIdentity = must<{ actor: { id: string; kind: string } }>(
    await call('GET', '/api/v1/auth/me', { token: AGENT_TOKEN }),
    200,
    'agent identity',
  )
  const agentActorId = agentIdentity.actor.id
  expect(agentIdentity.actor.kind).toBe('AGENT')

  const title = uniqueRef('E2E Act-As 委托')
  const draft = await createAgentDraft({
    title,
    description: 'Agent 起草，等待人工复核',
    citations: [
      {
        ref_type: 'CONTROLLED_DOCUMENT',
        ref_id: document.id,
        version: document.version,
        quote: '杀菌温度不得低于 72℃。',
      },
    ],
  })
  const eventId = String(draft.id)

  // 人工在界面上受理草稿，记录进入可修订状态。
  await loginAs(page)
  await openEvent(page, title)
  await page.getByLabel('目标状态').selectOption('OPEN')
  await page.getByLabel('流转原因').fill('人工复核通过')
  await page.getByRole('button', { name: '提交状态流转' }).click()
  await expect(page.getByText('当前状态：已受理')).toBeVisible()

  const opened = await getEvent(qa.token, eventId)
  const version = Number(opened.version)

  const revise = (delegationId: string | undefined, expectedVersion: number) =>
    call('PATCH', `/api/v1/events/${eventId}`, {
      token: AGENT_TOKEN,
      ifMatch: `"${expectedVersion}"`,
      headers: delegationId === undefined ? {} : { 'X-Act-As-Delegation': delegationId },
      body: {
        changes: { severity: 'CRITICAL' },
        reason_for_change: '在 Act-As 委托范围内升级严重度',
        dry_run: false,
      },
    })

  // 没有委托时 Agent 仍然被拒绝。
  const refused = await revise(undefined, version)
  expect(refused.status).toBe(403)
  expect(errorCode(refused.body)).toBe('AGENT_NOT_PERMITTED')

  // 人工授予一个受限委托。
  const granted = must<{ id: string; revoked_at: string | null }>(
    await call('POST', '/api/v1/delegations', {
      token: qa.token,
      body: {
        delegate_actor_id: agentActorId,
        actions: ['WRITE_RECORD'],
        object_types: ['QUALITY_EVENT'],
        expires_at: isoOffsetDays(1),
        reason: '验收：允许起草 Agent 在本事件上修订记录',
        dry_run: false,
      },
    }),
    201,
    'grant delegation',
  )
  const delegationId = granted.id
  expect(granted.revoked_at).toBeNull()

  // 委托范围内 Agent 可以修订。
  const allowed = await revise(delegationId, version)
  expect(allowed.status).toBe(200)
  const revisedVersion = Number((allowed.body as { version: unknown }).version)
  expect(revisedVersion).toBe(version + 1)

  // 委托永远不会打开 G3 签署。
  const sign = await call('POST', `/api/v1/events/${eventId}/esign`, {
    token: AGENT_TOKEN,
    headers: { 'X-Act-As-Delegation': delegationId },
    body: { password: 'irrelevant', signing_meaning: 'CLOSE', dry_run: false },
  })
  expect(sign.status).toBe(403)
  expect(errorCode(sign.body)).toBe('AGENT_G3_REJECTED')

  // 委托的授予与使用都进入审计链。
  const audit = await listAuditEntries(qa.token)
  const created = audit.find((entry) => entry.action === 'DELEGATION_CREATED')
  expect(created, '委托授予必须被审计').toBeDefined()
  expect(created?.actor_kind).toBe('HUMAN')

  const used = audit.find(
    (entry) => entry.action === 'ACT_AS_DELEGATION_USED' && entry.object_id === eventId,
  )
  expect(used, '委托使用必须被审计').toBeDefined()
  expect(used?.actor_kind).toBe('AGENT')
  const usedPayload = used?.payload as Record<string, unknown>
  expect(usedPayload.delegation_id).toBe(delegationId)
  expect(usedPayload.delegator_actor_id).toBe(qa.actorId)
  expect(usedPayload.action).toBe('WRITE_RECORD')
  expect(usedPayload.object_type).toBe('QUALITY_EVENT')

  // 撤销后委托立即失效。
  const revoked = await call('POST', `/api/v1/delegations/${delegationId}/revoke`, {
    token: qa.token,
    body: { reason: '验收结束，撤销委托', dry_run: false },
  })
  expect(revoked.status).toBe(200)

  const afterRevoke = await revise(delegationId, revisedVersion)
  expect(afterRevoke.status).toBe(403)
  expect(errorCode(afterRevoke.body)).toBe('DELEGATION_REVOKED')

  // 界面上的审计轨迹同时可见委托使用与拒绝记录。
  await page.reload()
  await openEvent(page, title)
  await expect(page.locator('.audit-trail')).toContainText('ACT_AS_DELEGATION_USED')
  await expect(page.locator('.audit-trail')).toContainText('SECURITY_DELEGATION_REJECTED')
})
