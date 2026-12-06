import { expect, test } from '@playwright/test'
import {
  DIRECTOR,
  QA,
  call,
  createEventFromSource,
  createSourceRecord,
  errorCode,
  inspectionPayload,
  isoOffsetDays,
  loginApi,
  must,
  uniqueRef,
} from './support/api'
import { loginAs, openBusinessPage, openEvent } from './support/ui'

test('CAPA 判定无效时重新打开并升级', async ({ page }) => {
  const qa = await loginApi(QA)
  const director = await loginApi(DIRECTOR)

  const lims = await createSourceRecord({
    sourceSystem: 'LIMS',
    sourceRecordId: uniqueRef('LIMS'),
    occurredAt: new Date().toISOString(),
    payload: inspectionPayload('ABNORMAL', 42),
  })
  const sourceId = String(lims.id)
  const title = uniqueRef('E2E CAPA 重开')
  const event = await createEventFromSource({
    sourceRecordId: sourceId,
    title,
    description: 'CAPA 有效性验证',
  })

  await loginAs(page)
  await openEvent(page, title)

  await page.getByLabel('CAPA 标题').fill(uniqueRef('冷链偏离 CAPA'))
  await page.getByLabel('根因', { exact: true }).fill('转运车保温失效')
  await page.getByLabel('判定标准').fill('观察窗口内无再次偏离')
  await page.getByLabel('度量指标').fill('excursion_count')
  await page.getByLabel('观察窗口开始').fill(isoOffsetDays(-40))
  await page.getByLabel('观察窗口结束').fill(isoOffsetDays(-10))
  await page.getByLabel('责任人', { exact: true }).fill(qa.actorId)
  await page.getByLabel('审核人').fill(director.actorId)
  await page.getByLabel('到期日').fill(isoOffsetDays(30))
  await page.getByLabel('根因证据编号 1').fill(sourceId)
  await page.getByLabel('根因证据版本 1').fill('1')
  await page.getByRole('button', { name: '提交 CAPA 计划' }).click()

  await page.getByLabel('有效性结论').selectOption('INEFFECTIVE')
  await expect(page.getByText('判定无效将重新打开 CAPA')).toBeVisible()
  await page.getByLabel('审核人').fill(director.actorId)
  await page.getByLabel('评审时间').fill(new Date().toISOString())
  await page.getByLabel('指标结果').fill('2 次偏离')
  await page.getByLabel('有效性证据编号 1').fill(sourceId)
  await page.getByLabel('有效性证据版本 1').fill('1')
  await page.getByRole('button', { name: '提交有效性结论' }).click()

  await expect(page.getByText('CAPA 已重新打开')).toBeVisible()
  await expect(page.getByText(/已重新打开 \d+ 次/)).toBeVisible()

  // 审核人必须独立于责任人：服务端同样拒绝
  const created = await call<{ id: string }>('POST', '/api/v1/capas', {
    token: qa.token,
    body: {
      event_id: String(event.id),
      title: uniqueRef('CAPA 独立性'),
      root_cause: '根因',
      root_cause_evidence: [{ ref_type: 'SOURCE_RECORD_VERSION', ref_id: sourceId, version: '1' }],
      criteria: '标准',
      metric: 'metric',
      observation_window_start: isoOffsetDays(-40),
      observation_window_end: isoOffsetDays(-10),
      owner_actor_id: qa.actorId,
      reviewer_actor_id: qa.actorId,
      due_date: isoOffsetDays(30),
      dry_run: false,
    },
  })
  expect(created.status).toBe(422)
  expect(errorCode(created.body)).toBe('CAPA_PLAN_INVALID')
})

test('召回数量必须平衡，差异必须有具名说明', async ({ page }) => {
  const qa = await loginApi(QA)

  await loginAs(page)
  await openBusinessPage(page, '召回管理')
  const scope = uniqueRef('LOT-2026 召回')
  await page.getByLabel('召回范围').fill(scope)
  await page.getByLabel('启动时间').fill(new Date().toISOString())
  await page.getByRole('button', { name: '创建召回' }).click()
  await expect(page.getByRole('button', { name: `二级召回 · ${scope}` })).toBeVisible()

  // 不平衡且无具名说明：前端先拦截
  await page.getByLabel('受影响数量').fill('260')
  await page.getByLabel('批号 1', { exact: true }).fill('LOT-A')
  await page.getByLabel('数量 1', { exact: true }).fill('100')
  await page.getByRole('button', { name: '新增批号' }).click()
  await page.getByLabel('批号 2', { exact: true }).fill('LOT-B')
  await page.getByLabel('数量 2', { exact: true }).fill('50')
  await page.getByLabel('去向 2', { exact: true }).selectOption('DISPOSED')
  await page.getByRole('button', { name: '提交数量核对' }).click()
  await expect(page.getByText('差异必须给出具名说明')).toBeVisible()

  // 服务端同样拒绝没有具名说明的不平衡提交
  const recalls = await call<{ items: Array<Record<string, unknown>> }>('GET', '/api/v1/recalls', {
    token: qa.token,
  })
  const recall = must(recalls, 200, 'list recalls').items.find((item) => item.scope === scope)
  expect(recall, 'created recall').toBeDefined()

  const unbalanced = await call('POST', `/api/v1/recalls/${String(recall?.id)}/quantities`, {
    token: qa.token,
    body: {
      as_of: new Date().toISOString(),
      affected_quantity: 260,
      unit: 'kg',
      allocations: [
        { lot_ref: 'LOT-A', quantity: 100, unit: 'kg', category: 'INVENTORY_HELD' },
        { lot_ref: 'LOT-B', quantity: 50, unit: 'kg', category: 'DISPOSED' },
      ],
      explanations: [],
      dry_run: false,
    },
  })
  expect(unbalanced.status).toBeGreaterThanOrEqual(400)
  expect(errorCode(unbalanced.body)).toBe('RECALL_BALANCE_NOT_MET')

  // 补齐数量后平衡，服务端复核通过
  await page.getByRole('button', { name: '新增批号' }).click()
  await page.getByLabel('批号 3', { exact: true }).fill('LOT-C')
  await page.getByLabel('数量 3', { exact: true }).fill('110')
  await page.getByLabel('去向 3', { exact: true }).selectOption('UNRECOVERED')
  await page.getByRole('button', { name: '提交数量核对' }).click()

  await expect(page.getByText('后端核对：已平衡')).toBeVisible()
})
