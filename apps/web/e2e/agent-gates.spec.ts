import { expect, test } from '@playwright/test'
import {
  AGENT_TOKEN,
  QA,
  call,
  createAgentDraft,
  errorCode,
  findEffectiveDocument,
  listAuditEntries,
  loginApi,
  uniqueRef,
} from './support/api'
import { loginAs, openEvent } from './support/ui'

test('G1 引用闸门、G3 人工签署闸门与安全审计', async ({ page }) => {
  const qa = await loginApi(QA)
  const document = await findEffectiveDocument(qa.token)

  const withoutCitation = await call('POST', '/api/v1/events/drafts', {
    token: AGENT_TOKEN,
    body: {
      title: uniqueRef('E2E 无引用起草'),
      description: '缺少引用的起草必须被拒绝',
      severity: 'MAJOR',
      site_id: 'SITE-A',
      trait_ref: 'food.temperature_excursion',
      trait_payload: {
        product_ref: 'PROD-001',
        lot_ref: 'LOT-2026-0001',
        measured_value: 92,
        limit_min: 80,
        limit_max: 90,
        unit: 'celsius',
        duration_seconds: 180,
        instrument_ref: 'TEMP-01',
      },
      citations: [],
      source_refs: [],
      dry_run: false,
    },
  })
  expect(withoutCitation.status).toBe(422)
  expect(errorCode(withoutCitation.body)).toBe('CITATION_REQUIRED')

  const title = uniqueRef('E2E Agent 起草')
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
  expect(draft.status).toBe('AI_DRAFTED')
  expect(draft.created_by_kind).toBe('AGENT')

  const agentSign = await call('POST', `/api/v1/events/${eventId}/esign`, {
    token: AGENT_TOKEN,
    body: { password: 'irrelevant', signing_meaning: 'CLOSE', dry_run: false },
  })
  expect(agentSign.status).toBe(403)
  expect(errorCode(agentSign.body)).toBe('AGENT_G3_REJECTED')

  const security = (await listAuditEntries(qa.token)).find(
    (entry) => entry.action === 'SECURITY_AGENT_G3_REJECTED' && entry.object_id === eventId,
  )
  expect(security, 'G3 rejection must be security audited').toBeDefined()
  expect(security?.category).toBe('SECURITY')
  expect(security?.actor_kind).toBe('AGENT')

  await loginAs(page)
  await openEvent(page, title)

  await expect(page.locator('.event-workbench').getByText('AI 起草', { exact: true })).toBeVisible()
  await expect(page.getByText('当前身份：人员')).toBeVisible()
  await page.getByRole('button', { name: `查看引用 ${document.id}` }).click()
  await expect(page.getByText('杀菌温度不得低于 72℃。')).toBeVisible()
  await expect(page.locator('.audit-trail')).toContainText('SECURITY_AGENT_G3_REJECTED')

  await page.getByLabel('目标状态').selectOption('OPEN')
  await page.getByLabel('流转原因').fill('人工复核通过')
  await page.getByRole('button', { name: '提交状态流转' }).click()
  await expect(page.getByText('当前状态：已受理')).toBeVisible()

  await page.getByLabel('签署密码').fill(QA.password)
  await page.getByRole('button', { name: '确认签署审阅' }).click()
  await expect(page.locator('.audit-trail')).toContainText('SIGNATURE_RECORDED')
})
