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
import {
  activeCapaSection, addRecord, closeRecordDrawer, eventRecordDrawer,
  loginAs, openBusinessPage, openCapaPlan, openEvent,
} from './support/ui'

test('CAPA 判定无效时重新打开并升级', async ({ page }) => {
  test.setTimeout(60_000)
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

  const otherSource = await createSourceRecord({
    sourceSystem: 'LIMS', sourceRecordId: uniqueRef('LIMS-CAPA-FILTER'),
    occurredAt: new Date().toISOString(), payload: inspectionPayload('ABNORMAL', 43),
  })
  const otherTitle = uniqueRef('不关联本 CAPA 的事件')
  const otherEvent = await createEventFromSource({
    sourceRecordId: String(otherSource.id), title: otherTitle, description: '关联过滤对照事件',
  })

  await loginAs(page)
  await openEvent(page, title)
  await expect(page.locator('.capa-section')).toHaveCount(2)

  const capaTitle = uniqueRef('冷链偏离 CAPA')
  const plan = await openCapaPlan(page)
  await plan.getByLabel('CAPA 标题').fill(capaTitle)
  await plan.getByLabel('根因', { exact: true }).fill('转运车保温失效')
  await plan.getByLabel('判定标准').fill('观察窗口内无再次偏离')
  await plan.getByLabel('度量指标').fill('excursion_count')
  await plan.getByLabel('观察窗口开始').fill(isoOffsetDays(-40))
  await plan.getByLabel('观察窗口结束').fill(isoOffsetDays(-10))
  await plan.getByLabel('责任人', { exact: true }).fill(qa.actorId)
  await plan.getByLabel('审核人').fill(director.actorId)
  await plan.getByLabel('到期日').fill(isoOffsetDays(30))
  await plan.getByLabel('根因证据编号 1').fill(sourceId)
  await plan.getByLabel('根因证据版本 1').fill('1')
  const planDraftKey = `qms.draft.v1:${qa.tenantId}:${qa.actorId}:capa:plan:${event.id}:new:v1`
  await plan.getByRole('button', { name: '保存草稿', exact: true }).click()
  await expect.poll(() => page.evaluate((key) => {
    const saved = JSON.parse(localStorage.getItem(key) ?? 'null') as { value?: { title?: string } } | null
    return saved?.value?.title
  }, planDraftKey)).toBe(capaTitle)
  const createdPlan = page.waitForResponse((response) => response.request().method() === 'POST'
    && new URL(response.url()).pathname === '/api/v1/capas')
  await plan.getByRole('button', { name: '提交 CAPA 计划' }).click()
  const response = await createdPlan
  expect(response.status()).toBe(201)
  expect(response.request().postDataJSON().event_id).toBe(String(event.id))
  const createdCapa = await response.json() as { id: string; event_id: string }
  expect(createdCapa.event_id).toBe(String(event.id))
  await expect(plan).toHaveCount(0)
  await expect.poll(() => page.evaluate((key) => localStorage.getItem(key), planDraftKey)).toBeNull()
  const linked = await activeCapaSection(page)
  await expect(linked.locator('.capa-list').getByRole('button', { name: capaTitle, exact: true })).toBeVisible()
  await expect(linked.locator('dialog, .capa-plan-form')).toHaveCount(0)
  await expect(eventRecordDrawer(page)).toBeVisible()

  // A refresh must reload the official global list, not an optimistic local-only record.
  const refreshedPlans = page.waitForResponse((reply) => reply.request().method() === 'GET'
    && new URL(reply.url()).pathname === '/api/v1/capas'
    && !new URL(reply.url()).searchParams.has('event_id'))
  await page.reload()
  const listResponse = await refreshedPlans
  expect(listResponse.status()).toBe(200)
  const globalItems = (await listResponse.json() as { items: Array<{ id: string; event_id: string }> }).items
  expect(globalItems).toEqual(expect.arrayContaining([expect.objectContaining({ id: createdCapa.id, event_id: String(event.id) })]))
  await expect(page.locator('.event-workbench, .workbench-page dialog[open]')).toHaveCount(0)
  const global = await activeCapaSection(page)
  await expect(global.locator('.capa-list').getByRole('button', { name: capaTitle, exact: true })).toBeVisible()
  await expect(global.locator('dialog, .capa-plan-form')).toHaveCount(0)

  const otherPlans = page.waitForResponse((reply) => reply.request().method() === 'GET'
    && new URL(reply.url()).pathname === '/api/v1/capas'
    && new URL(reply.url()).searchParams.get('event_id') === String(otherEvent.id))
  await openEvent(page, otherTitle)
  const otherResponse = await otherPlans
  expect(otherResponse.status()).toBe(200)
  expect((await otherResponse.json() as { items: unknown[] }).items).toEqual([])
  const otherSection = await activeCapaSection(page)
  await expect(otherSection.locator('.capa-list')).toHaveAttribute('aria-busy', 'false')
  await expect(otherSection.locator('.capa-list').getByRole('button', { name: capaTitle, exact: true })).toHaveCount(0)
  await closeRecordDrawer(eventRecordDrawer(page))

  const linkedPlans = page.waitForResponse((reply) => reply.request().method() === 'GET'
    && new URL(reply.url()).pathname === '/api/v1/capas'
    && new URL(reply.url()).searchParams.get('event_id') === String(event.id))
  await openEvent(page, title)
  const linkedResponse = await linkedPlans
  expect(linkedResponse.status()).toBe(200)
  expect((await linkedResponse.json() as { items: Array<{ id: string; event_id: string }> }).items)
    .toEqual([expect.objectContaining({ id: createdCapa.id, event_id: String(event.id) })])
  const capa = await activeCapaSection(page)
  await expect(capa.locator('dialog')).toHaveCount(0)
  await capa.locator('.capa-list').getByRole('button', { name: capaTitle, exact: true }).click()
  const detail = capa.locator('dialog.record-drawer[open]')
  await expect(detail).toBeVisible()
  await expect.poll(() => detail.evaluate((element) => element.matches(':modal'))).toBe(true)

  await detail.getByLabel('有效性结论').selectOption('INEFFECTIVE')
  await expect(detail.getByText('判定无效将重新打开 CAPA')).toBeVisible()
  await detail.getByLabel('审核人').fill(director.actorId)
  await detail.getByLabel('评审时间').fill(new Date().toISOString())
  await detail.getByLabel('指标结果').fill('2 次偏离')
  await detail.getByLabel('有效性证据编号 1').fill(sourceId)
  await detail.getByLabel('有效性证据版本 1').fill('1')
  await detail.getByRole('button', { name: '提交有效性结论' }).click()

  await expect(detail.getByText('CAPA 已重新打开')).toBeVisible()
  await expect(detail.getByText(/已重新打开 \d+ 次/)).toBeVisible()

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
  const recallSection = page.locator('.recall-section')
  await expect(recallSection.getByLabel('召回范围')).toHaveCount(0)
  const createDrawer = await addRecord(recallSection)
  await createDrawer.getByLabel('召回范围').fill(scope)
  const startedAt = new Date().toISOString()
  await createDrawer.getByLabel('启动时间').fill(startedAt)
  const recallDraftKey = `qms.draft.v1:${qa.tenantId}:${qa.actorId}:recalls:create:new:v1`
  await createDrawer.getByRole('button', { name: '保存草稿', exact: true }).click()
  await expect.poll(() => page.evaluate((key) => JSON.parse(localStorage.getItem(key) ?? 'null'), recallDraftKey))
    .toEqual({ value: { recallLevel: 'LEVEL_2', scope, startedAt } })
  await createDrawer.getByRole('button', { name: '创建召回' }).click()
  await expect(createDrawer).toHaveCount(0)
  await expect.poll(() => page.evaluate((key) => localStorage.getItem(key), recallDraftKey)).toBeNull()
  const recordButton = recallSection.locator('.recall-list').getByRole('button', { name: `二级召回 · ${scope}`, exact: true })
  await expect(recordButton).toBeVisible()
  await recordButton.click()
  await expect(recallSection.locator('dialog.record-drawer[open]')).toHaveCount(1)
  await expect(recallSection.getByLabel('受影响数量')).toBeVisible()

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
