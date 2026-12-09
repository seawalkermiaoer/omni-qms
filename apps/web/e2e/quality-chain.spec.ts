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
import { loginAs, openEvent, reloadAndOpen } from './support/ui'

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
  await page.getByLabel('围堵原因').fill('MICROBIOLOGICAL')
  await page.getByLabel('目标系统').fill(system)
  await page.getByLabel('目标对象').fill('LOT-2026-0001')
  await page.getByLabel('目标版本').fill('1')
  await page.getByLabel('授权依据种类').selectOption('HUMAN_DECISION')
  await page.getByLabel('授权依据', { exact: true }).fill('QA-DECISION-0001')
  await page.getByLabel('数量', { exact: true }).fill('100')
  await page.getByLabel('截止时间').fill(isoOffsetDays(30))
  await page.getByRole('button', { name: '发起围堵' }).click()

  await expect(page.getByText('LOT_HOLD LOT-2026-0001')).toBeVisible()
  await expect(page.getByText('待执行')).toBeVisible()
  await expect(page.getByText('尚未回执')).toBeVisible()

  await page.getByLabel('签名含义').selectOption('CLOSE')
  await expect(page.locator('.closure-blockers')).toContainText('围堵尚未核实实际状态')
  await expect(page.getByRole('button', { name: '确认签署并关闭' })).toBeDisabled()

  await page.getByLabel('目标状态').selectOption('CONTAINMENT_IN_PROGRESS')
  await page.getByLabel('流转原因').fill('已下发冻结指令')
  await page.getByRole('button', { name: '提交状态流转' }).click()
  await expect(page.getByText('当前状态：围堵中')).toBeVisible()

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
  await expect(page.getByText('已核实')).toBeVisible()
  await expect(page.getByText('源系统报告已冻结')).toBeVisible()

  await page.getByLabel('目标状态').selectOption('INVESTIGATION')
  await page.getByLabel('流转原因').fill('围堵已核实')
  await page.getByRole('button', { name: '提交状态流转' }).click()
  await expect(page.getByText('当前状态：调查中')).toBeVisible()

  // CAPA 计划：判定标准、观察窗口、根因证据、独立审核人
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

  await expect(page.getByLabel('有效性结论')).toBeVisible()

  // 有效性评审
  await page.getByLabel('有效性结论').selectOption('EFFECTIVE')
  await page.getByLabel('审核人').fill(director.actorId)
  await page.getByLabel('评审时间').fill(new Date().toISOString())
  await page.getByLabel('指标结果').fill('0 次偏离')
  await page.getByLabel('有效性证据编号 1').fill(sourceId)
  await page.getByLabel('有效性证据版本 1').fill('1')
  await page.getByRole('button', { name: '提交有效性结论' }).click()
  await expect(page.getByText('CAPA 判定有效')).toBeVisible()

  await page.getByLabel('目标状态').selectOption('CAPA_IN_PROGRESS')
  await page.getByLabel('流转原因').fill('CAPA 已开立')
  await page.getByRole('button', { name: '提交状态流转' }).click()
  await expect(page.getByText('当前状态：CAPA 执行中')).toBeVisible()

  await page.getByLabel('目标状态').selectOption('EFFECTIVENESS_REVIEW')
  await page.getByLabel('流转原因').fill('进入有效性评审')
  await page.getByRole('button', { name: '提交状态流转' }).click()
  await expect(page.getByText('当前状态：有效性评审')).toBeVisible()

  // 异常检验未复检前，关闭仍被阻断
  await page.getByLabel('签名含义').selectOption('CLOSE')
  await expect(page.locator('.closure-blockers')).toContainText('存在不合格检验')
  await expect(page.getByRole('button', { name: '确认签署并关闭' })).toBeDisabled()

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
  await expect(page.getByText('无阻断项')).toBeVisible()

  await page.getByLabel('签名含义').selectOption('CLOSE')
  await page.getByLabel('签署密码').fill(QA.password)
  await page.getByRole('button', { name: '确认签署并关闭' }).click()
  await expect(page.getByText('当前状态：已关闭')).toBeVisible()

  const closed = await getEvent(qa.token, eventId)
  expect(closed.status).toBe('CLOSED')
  expect(typeof closed.closed_at).toBe('string')

  const final = await call<{ items: Array<Record<string, unknown>> }>('GET', '/api/v1/outbox?limit=500', {
    token: qa.token,
  })
  expect(must(final, 200, 'final outbox').items.find((item) => item.id === action?.outbox_message_id)?.status).toBe('PUBLISHED')
})
