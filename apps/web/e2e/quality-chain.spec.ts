import { expect, test } from '@playwright/test'
import {
  DIRECTOR,
  QA,
  ackContainment,
  call,
  createEventFromSource,
  createSourceRecord,
  errorCode,
  getEvent,
  inspectionPayload,
  isoOffsetDays,
  listContainmentActions,
  loginApi,
  must,
  sourceEvidenceRef,
  uniqueRef,
} from './support/api'
import {
  activeCapaSection, closeRecordDrawer, eventRecordDrawer,
  loginAs, openCapaPlan, openEvent, reloadAndOpen,
} from './support/ui'

test('质量链全流程：源系统事实 → 围堵核实 → CAPA 有效性 → 授权签署关闭', async ({ page }) => {
  const title = uniqueRef('E2E 质量链')
  const system = 'WMS'
  const qa = await loginApi(QA)
  const director = await loginApi(DIRECTOR)

  const lims = await createSourceRecord({
    sourceSystem: 'LIMS',
    sourceRecordId: uniqueRef('LIMS'),
    occurredAt: new Date().toISOString(),
    payload: inspectionPayload('ABNORMAL', 42),
  })
  const sourceId = String(lims.id)

  const event = await createEventFromSource({
    sourceRecordId: sourceId,
    title,
    description: 'LIMS 异常检验触发确定性规则',
  })
  const eventId = String(event.id)
  expect(event.origin).toBe('DETERMINISTIC_RULE')
  expect(event.status).toBe('OPEN')

  await loginAs(page)
  await openEvent(page, title)

  // 人工发起围堵：下发命令不等于完成冻结
  const eventDrawer = eventRecordDrawer(page)
  await expect(eventDrawer.locator('.containment-form')).toHaveCount(0)
  await eventDrawer.locator('.containment-list').getByRole('button', { name: '新增记录', exact: true }).click()
  const containment = eventDrawer.locator('.containment-form')
  await expect(containment).toBeVisible()
  const containmentDrawer = eventDrawer.locator('.containment-list > dialog[open]')
  await expect.poll(() => containmentDrawer.evaluate((element) => element.matches(':modal'))).toBe(true)
  await expect(eventDrawer.locator('.event-workbench')).toBeVisible()
  await containment.getByLabel('围堵原因').fill('MICROBIOLOGICAL')
  await containment.getByLabel('目标系统').fill(system)
  await containment.getByLabel('目标对象').fill('LOT-2026-0001')
  await containment.getByLabel('目标版本').fill('1')
  await containment.getByLabel('授权依据种类').selectOption('HUMAN_DECISION')
  await containment.getByLabel('授权依据', { exact: true }).fill('QA-DECISION-0001')
  await containment.getByLabel('数量', { exact: true }).fill('100')
  await containment.getByLabel('截止时间').fill(isoOffsetDays(30))
  const containmentDraftKey = `qms.draft.v1:${qa.tenantId}:${qa.actorId}:containment:event:${eventId}:v${event.version}:new`
  await containment.getByRole('button', { name: '保存草稿', exact: true }).click()
  await expect.poll(() => page.evaluate((key) => {
    const saved = JSON.parse(localStorage.getItem(key) ?? 'null') as { value?: { targetRef?: string } } | null
    return saved?.value?.targetRef
  }, containmentDraftKey)).toBe('LOT-2026-0001')
  const createdContainment = page.waitForResponse((response) => response.request().method() === 'POST'
    && new URL(response.url()).pathname === '/api/v1/containment-actions')
  await containment.getByRole('button', { name: '发起围堵' }).click()
  const containmentResponse = await createdContainment
  expect(containmentResponse.status()).toBe(201)
  expect(containmentResponse.request().postDataJSON().event_id).toBe(eventId)
  expect((await containmentResponse.json() as { event_id: string }).event_id).toBe(eventId)
  await expect(containment).toHaveCount(0)
  await expect(eventDrawer.locator('.event-workbench')).toBeVisible()
  await expect.poll(() => page.evaluate((key) => localStorage.getItem(key), containmentDraftKey)).toBeNull()

  await expect(eventDrawer.getByText('LOT_HOLD LOT-2026-0001')).toBeVisible()
  await expect(eventDrawer.getByText('待执行')).toBeVisible()
  await expect(eventDrawer.getByText('尚未回执')).toBeVisible()

  await eventDrawer.getByLabel('签名含义').selectOption('CLOSE')
  await expect(eventDrawer.locator('.closure-blockers')).toContainText('围堵尚未核实实际状态')
  await expect(eventDrawer.getByRole('button', { name: '确认签署并关闭' })).toBeDisabled()

  await eventDrawer.getByLabel('目标状态').selectOption('CONTAINMENT_IN_PROGRESS')
  await eventDrawer.getByLabel('流转原因').fill('已下发冻结指令')
  await eventDrawer.getByRole('button', { name: '提交状态流转' }).click()
  await expect(eventDrawer.getByText('当前状态：围堵中')).toBeVisible()

  // 围堵未核实时不得进入调查
  const guarded = await call('POST', `/api/v1/events/${eventId}/transition`, {
    token: qa.token,
    body: { to_state: 'INVESTIGATION', reason: '提前进入调查', dry_run: false },
  })
  expect(guarded.status).toBe(409)
  expect(errorCode(guarded.body)).toBe('TRANSITION_GUARD_FAILED')

  // 源系统回执并核实实际状态
  const wms = await createSourceRecord({
    sourceSystem: system,
    sourceRecordId: uniqueRef('WMS'),
    occurredAt: new Date().toISOString(),
    payload: { lot_ref: 'LOT-2026-0001', held: true, quantity: 100 },
  })
  const actions = await listContainmentActions(qa.token)
  const action = actions.find((item) => item.event_id === eventId)
  expect(action, 'containment action for this event').toBeDefined()

  const delivered = await call('POST', `/api/v1/outbox/${action?.outbox_message_id}/delivery-attempt`, {
    token: qa.token,
    body: { outcome: 'DELIVERED', detail: 'E2E 模拟连接器已送达；实际状态另由源事实核实', dry_run: false },
  })
  expect(must(delivered, 200, 'record simulated delivery').status).toBe('PUBLISHED')
  expect(action?.status).toBe('PENDING')

  const ack = await ackContainment({
    sourceSystem: system,
    actionId: String(action?.id),
    commandId: String(action?.command_id),
    targetVersion: '1',
    status: 'ACCEPTED',
    actualState: 'HELD',
    evidence: sourceEvidenceRef(String(wms.id)),
  })
  expect(ack.status).toBe(200)
  expect(ack.body.status).toBe('VERIFIED')

  await reloadAndOpen(page, title)
  await expect(eventDrawer.getByText('已核实')).toBeVisible()
  await expect(eventDrawer.getByText('源系统报告已冻结')).toBeVisible()

  await eventDrawer.getByLabel('目标状态').selectOption('INVESTIGATION')
  await eventDrawer.getByLabel('流转原因').fill('围堵已核实')
  await eventDrawer.getByRole('button', { name: '提交状态流转' }).click()
  await expect(eventDrawer.getByText('当前状态：调查中')).toBeVisible()

  // CAPA 计划：判定标准、观察窗口、根因证据、独立审核人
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
  const createdPlan = page.waitForResponse((response) => response.request().method() === 'POST'
    && new URL(response.url()).pathname === '/api/v1/capas')
  await plan.getByRole('button', { name: '提交 CAPA 计划' }).click()
  const response = await createdPlan
  expect(response.status()).toBe(201)
  expect(response.request().postDataJSON().event_id).toBe(eventId)
  expect((await response.json() as { event_id: string }).event_id).toBe(eventId)
  await expect(plan).toHaveCount(0)
  await expect(eventDrawer.locator('.event-workbench')).toBeVisible()
  const capa = await activeCapaSection(page)
  await capa.locator('.capa-list').getByRole('button', { name: capaTitle, exact: true }).click()
  const capaDetail = capa.locator('dialog.record-drawer[open]')
  await expect(capaDetail.getByLabel('有效性结论')).toBeVisible()

  // 有效性评审
  await capaDetail.getByLabel('有效性结论').selectOption('EFFECTIVE')
  await capaDetail.getByLabel('审核人').fill(director.actorId)
  await capaDetail.getByLabel('评审时间').fill(new Date().toISOString())
  await capaDetail.getByLabel('指标结果').fill('0 次偏离')
  await capaDetail.getByLabel('有效性证据编号 1').fill(sourceId)
  await capaDetail.getByLabel('有效性证据版本 1').fill('1')
  await capaDetail.getByRole('button', { name: '提交有效性结论' }).click()
  await expect(capaDetail.getByText('CAPA 判定有效')).toBeVisible()
  await closeRecordDrawer(capaDetail)
  await expect(eventDrawer.locator('.event-workbench')).toBeVisible()
  await expect(eventDrawer).toHaveCount(1)

  await eventDrawer.getByLabel('目标状态').selectOption('CAPA_IN_PROGRESS')
  await eventDrawer.getByLabel('流转原因').fill('CAPA 已开立')
  await eventDrawer.getByRole('button', { name: '提交状态流转' }).click()
  await expect(eventDrawer.getByText('当前状态：CAPA 执行中')).toBeVisible()

  await eventDrawer.getByLabel('目标状态').selectOption('EFFECTIVENESS_REVIEW')
  await eventDrawer.getByLabel('流转原因').fill('进入有效性评审')
  await eventDrawer.getByRole('button', { name: '提交状态流转' }).click()
  await expect(eventDrawer.getByText('当前状态：有效性评审')).toBeVisible()

  // 异常检验未复检前，关闭仍被阻断
  await eventDrawer.getByLabel('签名含义').selectOption('CLOSE')
  await expect(eventDrawer.locator('.closure-blockers')).toContainText('存在不合格检验')
  await expect(eventDrawer.getByRole('button', { name: '确认签署并关闭' })).toBeDisabled()

  const blocked = await call('POST', `/api/v1/events/${eventId}/esign`, {
    token: qa.token,
    body: {
      password: QA.password,
      signing_meaning: 'CLOSE',
      to_state: 'CLOSED',
      dry_run: false,
    },
  })
  expect(blocked.status).toBe(409)
  expect(errorCode(blocked.body)).toBe('CLOSURE_BLOCKED')

  // 复检合格不得覆盖初次不合格：无理由、无审批的复检不解除阻断
  await createSourceRecord({
    sourceSystem: 'LIMS',
    sourceRecordId: uniqueRef('LIMS-RETEST-UNQUALIFIED'),
    occurredAt: new Date().toISOString(),
    payload: inspectionPayload('NORMAL', 1),
    objectId: eventId,
  })
  const stillBlocked = await getEvent(qa.token, eventId)
  expect(
    (stillBlocked.closure_assessment as { blockers: Array<{ code: string }> }).blockers.map(
      (blocker) => blocker.code,
    ),
  ).toContain('ABNORMAL_TEST')

  // 源系统复检（指明初检记录、附复检理由与审批）后解除阻断
  await createSourceRecord({
    sourceSystem: 'LIMS',
    sourceRecordId: uniqueRef('LIMS-RETEST'),
    occurredAt: new Date().toISOString(),
    payload: {
      ...inspectionPayload('NORMAL', 1),
      retest_of: sourceId,
      retest_reason: '复检：培养基污染已排除',
      approved_by: 'QA-LEAD',
    },
    objectId: eventId,
  })

  await reloadAndOpen(page, title)
  await expect(eventDrawer.getByText('无阻断项')).toBeVisible()

  await eventDrawer.getByLabel('签名含义').selectOption('CLOSE')
  await eventDrawer.getByLabel('签署密码').fill(QA.password)
  await eventDrawer.getByRole('button', { name: '确认签署并关闭' }).click()
  await expect(eventDrawer.getByText('当前状态：已关闭')).toBeVisible()

  const closed = await getEvent(qa.token, eventId)
  expect(closed.status).toBe('CLOSED')
  expect(typeof closed.closed_at).toBe('string')

  const final = await call<{ items: Array<Record<string, unknown>> }>('GET', '/api/v1/outbox?limit=500', {
    token: qa.token,
  })
  expect(must(final, 200, 'final outbox').items.find((item) => item.id === action?.outbox_message_id)?.status).toBe('PUBLISHED')
})
