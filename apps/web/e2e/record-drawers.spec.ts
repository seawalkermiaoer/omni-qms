import { expect, test, type Locator, type Page } from '@playwright/test'
import {
  DIRECTOR, QA, TENANT_B_QA, call, createEventFromSource, createSourceRecord,
  getEvent, inspectionPayload, loginApi, must, uniqueRef, type Session,
} from './support/api'
import { addRecord, closeRecordDrawer, loginAs, logoutFromWorkbench, openBusinessPage, openEvent } from './support/ui'

// Independent of the frontend registry: omissions and ownership regressions must fail.
const objectPages = [
  ['QualityEvent', '质量事件', 'Quality events', 'QMS_OWNED'],
  ['ContainmentAction', '遏制措施', 'Containment actions', 'QMS_OWNED'],
  ['ProblemSolving', '问题解决（CAPA）', 'Problem solving (CAPA)', 'QMS_OWNED'],
  ['RecallCase', '召回管理', 'Recall management', 'QMS_OWNED'],
  ['ChangeControl', '变更控制', 'Change control', 'QMS_OWNED'],
  ['ControlledDocument', '受控文件', 'Controlled documents', 'QMS_OWNED'],
  ['TrainingRecord', '培训记录', 'Training records', 'SOURCE_OWNED'],
  ['RiskItem', '风险管理', 'Risk management', 'QMS_OWNED'],
  ['InspectionSpec', '检验规范', 'Inspection specifications', 'QMS_OWNED'],
  ['AuditCase', '审核管理', 'Audit management', 'QMS_OWNED'],
  ['ComplianceParty', '合规相关方', 'Compliance parties', 'SOURCE_OWNED'],
  ['ProductReference', '产品资料', 'Product references', 'SOURCE_OWNED'],
  ['LotGenealogy', '批次谱系', 'Lot genealogy', 'SOURCE_OWNED'],
  ['EvidenceSnapshot', '证据快照', 'Evidence snapshots', 'QMS_OWNED'],
] as const

type Language = 'zh-CN' | 'en'
interface Contract {
  name: string
  ownership: 'QMS_OWNED' | 'SOURCE_OWNED'
  required_fields: string[]
}

async function setLanguage(page: Page, language: Language) {
  await page.getByRole('combobox', { name: /^(语言|Language)$/, exact: true }).selectOption(language)
  await expect(page.locator('html')).toHaveAttribute('lang', language)
}

function draftKey(session: Session, scope: string) {
  return `qms.draft.v1:${session.tenantId}:${session.actorId}:${scope}`
}

async function readDraft(page: Page, key: string): Promise<unknown> {
  return page.evaluate((storageKey) => {
    const value = localStorage.getItem(storageKey)
    return value === null ? null : JSON.parse(value)
  }, key)
}

function watchWrites(page: Page) {
  const writes: string[] = []
  page.on('request', (request) => {
    if (!['GET', 'HEAD', 'OPTIONS'].includes(request.method())) {
      writes.push(`${request.method()} ${new URL(request.url()).pathname}`)
    }
  })
  return writes
}

async function expectListOnly(section: Locator) {
  await expect(section.locator('.object-records')).toBeVisible()
  await expect(section.locator('dialog, form, input, textarea, select, .object-record-detail')).toHaveCount(0)
  await expect(section.getByRole('alert')).toHaveCount(0)
}

for (const language of ['zh-CN', 'en'] as const) {
  test(`14 个对象默认列表：QMS 所有对象按新增打开，来源主账禁止新增（${language}）`, async ({ page }) => {
    test.setTimeout(120_000)
    const qa = await loginApi(QA)
    // createObjectsApi.listContracts uses this verified route, not /object-contracts.
    const contracts = must(await call<{ items: Contract[] }>('GET', '/api/v1/objects', {
      token: qa.token,
    }), 200, 'list object contracts').items
    expect(contracts.map((contract) => contract.name).sort()).toEqual(objectPages.map(([type]) => type).sort())
    await loginAs(page)
    await setLanguage(page, language)
    const writes = watchWrites(page)
    const detailReads: string[] = []
    page.on('request', (request) => {
      if (request.method() === 'GET' && /\/api\/v1\/objects\/[^/]+\/records\/[^/]+$/.test(new URL(request.url()).pathname)) {
        detailReads.push(request.url())
      }
    })
    for (const [type, zh, en, ownership] of objectPages) {
      await test.step(type, async () => {
        const contract = contracts.find((item) => item.name === type)
        expect(contract?.ownership, type).toBe(ownership)
        if (!contract) throw new Error(`Missing contract ${type}`)
        await page.goto(`/#/objects/${type}`)
        const section = page.locator('.objects-section')
        const label = language === 'en' ? en : zh
        await expect(section.getByRole('heading', { level: 2, name: label, exact: true })).toBeVisible()
        await expect(section.getByRole('navigation', {
          name: language === 'en' ? `Record list: ${label}` : `${label}列表`, exact: true,
        })).toBeVisible()
        await expect(section.getByText(/^(正在加载记录…|Loading records…)$/)).toHaveCount(0)
        await expectListOnly(section)
        const add = section.getByRole('button', { name: language === 'en' ? 'Add record' : '新增记录', exact: true })
        if (ownership === 'SOURCE_OWNED') {
          await expect(add).toHaveCount(0)
          await expect(section.getByRole('button', { name: /^(创建记录|Create record)$/, exact: true })).toHaveCount(0)
          await expect(section.locator('.object-source-note')).toContainText(language === 'en'
            ? 'Source-owned records: only the source system can write' : '来源系统主账：只能由来源系统写入')
        } else {
          await expect(add).toBeVisible()
          const drawer = await addRecord(section)
          await expect(drawer).toHaveAttribute('aria-modal', 'true')
          await expect(drawer).toHaveAccessibleName(new RegExp(label.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')))
          const fields = contract.required_fields.filter((field) => field !== 'status')
          expect(fields.length, `${type} must expose its contract fields`).toBeGreaterThan(0)
          await expect(drawer.locator('.object-create input')).toHaveCount(fields.length)
          for (const field of fields) {
            await expect(drawer.locator(`#object-field-${field}`)).toBeVisible()
            await expect(drawer.locator(`#object-field-${field}`)).toHaveValue('')
            await expect(drawer.locator(`#object-field-${field}`)).toHaveAttribute('required', '')
          }
          await expect(drawer.getByRole('button', { name: language === 'en' ? 'Save draft' : '保存草稿', exact: true })).toBeVisible()
          await expect(drawer.getByRole('button', { name: language === 'en' ? 'Create record' : '创建记录', exact: true })).toBeVisible()
          await closeRecordDrawer(drawer)
          await expect(add).toBeFocused()
          await expectListOnly(section)
        }
      })
    }
    expect(detailReads, 'A default list must not fetch or select a record automatically').toEqual([])
    expect(writes, 'Browsing contracts and empty create drawers must not submit business records').toEqual([])
  })
}

test('本机创建草稿按对象隔离，刷新恢复，创建成功清理并返回列表', async ({ page }) => {
  const qa = await loginApi(QA)
  const title = uniqueRef('抽屉变更草稿')
  const riskTitle = uniqueRef('隔离风险草稿')
  const changeKey = draftKey(qa, 'objects:ChangeControl:create')
  const riskKey = draftKey(qa, 'objects:RiskItem:create')
  await loginAs(page)
  await openBusinessPage(page, '变更控制')
  const section = page.locator('.objects-section')
  const writes = watchWrites(page)
  let drawer = await addRecord(section)
  await drawer.getByLabel('标题', { exact: true }).fill(title)
  await drawer.getByLabel('变更类型', { exact: true }).fill('PROCESS')
  await drawer.getByRole('button', { name: '保存草稿', exact: true }).click()
  await expect(drawer.getByRole('status')).toContainText('草稿已保存到本机')
  await expect.poll(() => readDraft(page, changeKey)).toEqual({ value: { title, change_type: 'PROCESS' } })
  await closeRecordDrawer(drawer)
  await expect(section.getByText('已存草稿', { exact: true })).toBeVisible()

  await openBusinessPage(page, '风险管理')
  await expect(section.getByText('已存草稿', { exact: true })).toHaveCount(0)
  drawer = await addRecord(section)
  await expect(drawer.getByLabel('标题', { exact: true })).toHaveValue('')
  await drawer.getByLabel('标题', { exact: true }).fill(riskTitle)
  await drawer.getByLabel('类别', { exact: true }).fill('PROCESS')
  await drawer.getByLabel('严重程度', { exact: true }).fill('MAJOR')
  await drawer.getByRole('button', { name: '保存草稿', exact: true }).click()
  await expect.poll(() => readDraft(page, riskKey)).toEqual({ value: { title: riskTitle, category: 'PROCESS', severity: 'MAJOR' } })
  await closeRecordDrawer(drawer)
  await expect.poll(() => readDraft(page, changeKey)).toEqual({ value: { title, change_type: 'PROCESS' } })

  await openBusinessPage(page, '变更控制')
  await page.reload()
  await expectListOnly(section)
  await expect(section.getByText('已存草稿', { exact: true })).toBeVisible()
  await setLanguage(page, 'en')
  drawer = await addRecord(section)
  await expect(drawer.getByRole('status')).toContainText('Local draft restored')
  await expect(drawer.getByLabel('Title', { exact: true })).toHaveValue(title)
  await expect(drawer.getByLabel('Change type', { exact: true })).toHaveValue('PROCESS')
  expect(writes, 'Saving, restoring and switching object drafts must not submit business records').toEqual([])

  const responsePromise = page.waitForResponse((response) => response.request().method() === 'POST'
    && new URL(response.url()).pathname === '/api/v1/objects/ChangeControl/records')
  await drawer.getByRole('button', { name: 'Create record', exact: true }).click()
  const response = await responsePromise
  expect(response.status()).toBe(201)
  const created = await response.json() as { id: string; status: string; version: number; payload: Record<string, unknown> }
  expect(created.payload.title).toBe(title)
  expect(created.status).toBe('DRAFT')
  expect(created.version).toBe(1)
  await expectListOnly(section)
  await expect.poll(() => readDraft(page, changeKey)).toBeNull()
  await expect(section.getByText('Saved draft', { exact: true })).toHaveCount(0)
  await expect.poll(() => readDraft(page, riskKey)).toEqual({ value: { title: riskTitle, category: 'PROCESS', severity: 'MAJOR' } })
  const record = section.locator('.object-records').getByRole('button', { name: title, exact: true })
  await expect(record).toHaveCount(1)
  expect(writes).toEqual(['POST /api/v1/objects/ChangeControl/records'])
  const listed = must(await call<{ items: Array<{ id: string; payload: { title?: string } }> }>('GET',
    '/api/v1/objects/ChangeControl/records?limit=200', { token: qa.token }), 200, 'list created change').items
  expect(listed.filter((item) => item.payload.title === title).map((item) => item.id)).toEqual([created.id])

  await record.click()
  const detail = section.locator('dialog.record-drawer[open]')
  await expect(detail.locator('.object-record-status')).toHaveText('Status Draft · Version 1')
  await expect(detail.locator('.object-record-payload')).toContainText(title)
  const editKey = draftKey(qa, `objects:ChangeControl:${created.id}:v1:edit`)
  await detail.getByLabel('Reason for change', { exact: true }).fill('review local edit draft')
  await detail.getByRole('button', { name: 'Advanced JSON editor', exact: true }).click()
  await detail.getByLabel('Additional fields (JSON)', { exact: true }).fill('{"review_note":"draft retained"}')
  await detail.locator('.object-actions').getByRole('button', { name: 'Save draft', exact: true }).click()
  const editValue = { reason: 'review local edit draft', patchText: '{"review_note":"draft retained"}' }
  await expect.poll(() => readDraft(page, editKey)).toEqual({ value: editValue })
  await closeRecordDrawer(detail)
  await expect(record).toBeFocused()
  await page.reload()
  await expectListOnly(section)
  await record.click()
  await expect(detail.getByLabel('Reason for change', { exact: true })).toHaveValue(editValue.reason)
  await detail.getByRole('button', { name: 'Advanced JSON editor', exact: true }).click()
  await expect(detail.getByLabel('Additional fields (JSON)', { exact: true })).toHaveValue(editValue.patchText)
  await detail.getByRole('button', { name: 'Move to Under review', exact: true }).click()
  await expect(detail.locator('.object-record-status')).toHaveText('Status Under review · Version 2')
  await expect.poll(() => readDraft(page, editKey)).toBeNull()
  await expect(detail.getByLabel('Reason for change', { exact: true })).toHaveValue('')
  await expect(detail.locator('.object-record-payload')).toContainText('"review_note": "draft retained"')
  await closeRecordDrawer(detail)
  drawer = await addRecord(section)
  await expect(drawer.getByLabel('Title', { exact: true })).toHaveValue('')
  await expect(drawer.getByLabel('Change type', { exact: true })).toHaveValue('')
  await closeRecordDrawer(drawer)
})

for (const language of ['zh-CN', 'en'] as const) {
  test(`393px 原生抽屉：宽度、焦点圈定、Escape 和未保存关闭确认（${language}）`, async ({ page }) => {
    await page.setViewportSize({ width: 393, height: 851 })
    await loginAs(page)
    await setLanguage(page, language)
    await openBusinessPage(page, language === 'en' ? 'Change control' : '变更控制')
    const section = page.locator('.objects-section')
    const writes = watchWrites(page)
    const add = section.getByRole('button', { name: language === 'en' ? 'Add record' : '新增记录', exact: true })
    await add.focus()
    await add.press('Enter')
    let drawer = section.locator('dialog.record-drawer[open]')
    await expect(drawer).toBeVisible()
    await expect.poll(() => drawer.evaluate((element) => {
      const bounds = element.getBoundingClientRect()
      return bounds.left >= -1 && bounds.right <= innerWidth + 1 && bounds.width <= innerWidth + 1
    })).toBe(true)
    await expect.poll(() => page.evaluate(() => Math.max(document.documentElement.scrollWidth,
      document.body.scrollWidth) - innerWidth)).toBeLessThanOrEqual(1)
    await expect.poll(() => drawer.evaluate((element) => element.scrollWidth - element.clientWidth)).toBeLessThanOrEqual(1)
    await expect(page.locator('body')).toHaveCSS('overflow', 'hidden')
    for (const key of ['Tab', 'Tab', 'Tab', 'Tab', 'Tab', 'Tab', 'Shift+Tab', 'Shift+Tab']) {
      await page.keyboard.press(key)
      await expect.poll(() => drawer.evaluate((element) => element.contains(document.activeElement))).toBe(true)
    }
    await page.keyboard.press('Escape')
    await expect(drawer).toHaveCount(0)
    await expect(add).toBeFocused()

    drawer = await addRecord(section)
    const titleInput = drawer.getByLabel(language === 'en' ? 'Title' : '标题', { exact: true })
    await titleInput.fill('未保存关闭确认')
    await titleInput.press('Escape')
    const confirmation = drawer.locator('.drawer-close-confirm')
    await expect(confirmation).toHaveAttribute('role', 'alert')
    await expect(confirmation).toContainText(language === 'en' ? 'You have unsaved changes' : '有未保存的修改')
    await expect(drawer).toBeVisible()
    await expect(titleInput).toHaveValue('未保存关闭确认')
    await confirmation.getByRole('button', { name: language === 'en' ? 'Keep editing' : '继续编辑', exact: true }).click()
    await expect(confirmation).toHaveCount(0)
    await expect(titleInput).toHaveValue('未保存关闭确认')
    await drawer.getByRole('button', { name: language === 'en' ? 'Close drawer' : '关闭抽屉', exact: true }).click()
    await expect(confirmation).toBeVisible()
    await confirmation.getByRole('button', { name: language === 'en' ? 'Discard changes and close' : '放弃修改并关闭', exact: true }).click()
    await expect(drawer).toHaveCount(0)
    await expect(add).toBeFocused()
    await expect(section.getByText(language === 'en' ? 'Saved draft' : '已存草稿', { exact: true })).toHaveCount(0)

    drawer = await addRecord(section)
    await drawer.getByLabel(language === 'en' ? 'Title' : '标题', { exact: true }).fill('已存本机可关闭')
    await drawer.getByRole('button', { name: language === 'en' ? 'Save draft' : '保存草稿', exact: true }).click()
    await expect(drawer.getByRole('status')).toContainText(language === 'en' ? 'Draft saved on this device' : '草稿已保存到本机')
    await page.keyboard.press('Escape')
    await expect(drawer).toHaveCount(0)
    await expect(add).toBeFocused()
    await expect(section.getByText(language === 'en' ? 'Saved draft' : '已存草稿', { exact: true })).toBeVisible()
    await expect.poll(() => page.locator('body').evaluate((element) => getComputedStyle(element).overflow)).not.toBe('hidden')
    expect(writes, 'Keyboard, discard and local save must not create or mutate business records').toEqual([])
  })
}

for (const language of ['zh-CN', 'en'] as const) {
  test(`主事件列表新增：不完整草稿关闭与刷新恢复，真实规则创建后返回列表（${language}）`, async ({ page }) => {
    const qa = await loginApi(QA)
    const source = await createSourceRecord({
      sourceSystem: 'LIMS', sourceRecordId: uniqueRef('LIMS-EVENT-CREATE-DRAWER'),
      occurredAt: new Date().toISOString(), payload: inspectionPayload('ABNORMAL', 42),
    })
    const title = uniqueRef('主事件新增草稿')
    const sourceId = String(source.id)
    const description = '引用 LIMS 初检事实，不覆盖源系统主账'
    const key = draftKey(qa, 'events:from-source:new')
    const savedValue = { sourceRecordId: sourceId, ruleId: '', title, severity: 'MAJOR', description }
    const labels = language === 'en' ? {
      source: 'Source record ID (UUID)', rule: 'Deterministic rule ID', title: 'Event title',
      severity: 'Severity', description: 'Description', save: 'Save draft', submit: 'Create event',
      restored: 'Local draft restored', saved: 'Draft saved on this device',
      missingRule: 'A registered deterministic rule ID is required',
    } : {
      source: '源记录 ID（UUID）', rule: '确定性规则 ID', title: '事件标题',
      severity: '严重度', description: '描述', save: '保存草稿', submit: '创建事件',
      restored: '已恢复本机草稿', saved: '草稿已保存到本机', missingRule: '必须填写注册的确定性规则 ID',
    }
    await loginAs(page)
    await setLanguage(page, language)
    await openBusinessPage(page, language === 'en' ? 'Quality events' : '质量事件')
    const section = page.locator('.event-list-section')
    const records = section.locator('.event-list')
    await expect(records).toBeVisible()
    await expect(page.locator('.workbench-page dialog, .event-workbench, .event-create-form')).toHaveCount(0)
    const writes = watchWrites(page)
    const detailReads: string[] = []
    page.on('request', (request) => {
      if (request.method() === 'GET' && /\/api\/v1\/events\/[^/]+$/.test(new URL(request.url()).pathname)) {
        detailReads.push(request.url())
      }
    })
    // The toolbar belongs to the main event list, not the generic QualityEvent object page.
    const add = section.locator('.record-list-toolbar').getByRole('button', { name: /^(新增记录|Add record)$/, exact: true })
    await add.click()
    let drawer = page.locator('.workbench-page > dialog.record-drawer[open]')
    await expect(drawer).toHaveCount(1)
    await expect(drawer).toBeVisible()
    await expect.poll(() => drawer.evaluate((element) => element.matches(':modal'))).toBe(true)
    await drawer.getByLabel(labels.source, { exact: true }).fill(sourceId)
    await drawer.getByLabel(labels.title, { exact: true }).fill(title)
    await drawer.getByLabel(labels.description, { exact: true }).fill(description)
    await expect(drawer.getByLabel(labels.rule, { exact: true })).toHaveValue('')
    await drawer.getByRole('button', { name: labels.save, exact: true }).click()
    await expect(drawer.getByRole('status')).toContainText(labels.saved)
    await expect.poll(() => readDraft(page, key)).toEqual({ value: savedValue })
    await drawer.getByRole('button', { name: labels.submit, exact: true }).click()
    await expect(drawer.getByRole('alert')).toContainText(labels.missingRule)
    expect(writes, 'An incomplete local draft must not submit an event').toEqual([])
    await closeRecordDrawer(drawer)
    await expect(add).toBeFocused()
    await expect(records.getByRole('button', { name: title, exact: true })).toHaveCount(0)

    await add.click()
    await expect(drawer.getByRole('status')).toContainText(labels.restored)
    await expect(drawer.getByLabel(labels.source, { exact: true })).toHaveValue(sourceId)
    await expect(drawer.getByLabel(labels.title, { exact: true })).toHaveValue(title)
    await expect(drawer.getByLabel(labels.rule, { exact: true })).toHaveValue('')
    await closeRecordDrawer(drawer)
    await page.reload()
    await expect(page.locator('.workbench-page dialog, .event-workbench, .event-create-form')).toHaveCount(0)
    await expect.poll(() => readDraft(page, key)).toEqual({ value: savedValue })
    await add.click()
    drawer = page.locator('.workbench-page > dialog.record-drawer[open]')
    await expect(drawer.getByRole('status')).toContainText(labels.restored)
    for (const [label, value] of [[labels.source, sourceId], [labels.rule, ''], [labels.title, title],
      [labels.severity, 'MAJOR'], [labels.description, description]]) {
      if (!label || value === undefined) throw new Error('Missing event field assertion')
      await expect(drawer.getByLabel(label, { exact: true })).toHaveValue(value)
    }
    expect(writes, 'Saving, closing and restoring a draft must not mutate business records').toEqual([])
    await drawer.getByLabel(labels.rule, { exact: true }).fill('RULE_INSPECTION_ABNORMAL')
    const responsePromise = page.waitForResponse((response) => response.request().method() === 'POST'
      && new URL(response.url()).pathname === '/api/v1/events/from-source')
    await drawer.getByRole('button', { name: labels.submit, exact: true }).click()
    const response = await responsePromise
    expect(response.status()).toBe(201)
    expect(response.request().postDataJSON()).toEqual({
      source_record_id: sourceId, rule_id: 'RULE_INSPECTION_ABNORMAL', title,
      severity: 'MAJOR', description, dry_run: false,
    })
    const created = await response.json() as { id: string; title: string; origin: string; status: string }
    expect(created).toMatchObject({ title, origin: 'DETERMINISTIC_RULE', status: 'OPEN' })
    await expect(drawer).toHaveCount(0)
    await expect(page.locator('.event-workbench, .event-create-form, .workbench-page dialog')).toHaveCount(0)
    await expect.poll(() => readDraft(page, key)).toBeNull()
    const record = records.getByRole('button', { name: title, exact: true })
    await expect(record).toHaveCount(1)
    await expect(record).toBeVisible()
    await expect(records.locator('[aria-current="true"]')).toHaveCount(0)
    expect(writes).toEqual(['POST /api/v1/events/from-source'])
    expect(detailReads, 'Creating an event must not automatically select or fetch its detail').toEqual([])
    const listed = must(await call<{ items: Array<{ id: string; title: string }> }>('GET',
      '/api/v1/events?limit=100', { token: qa.token }), 200, 'list newly created event').items
    expect(listed.filter((item) => item.title === title).map((item) => item.id)).toEqual([created.id])
    const official = await getEvent(qa.token, created.id)
    expect(official).toMatchObject({ title, description, origin: 'DETERMINISTIC_RULE', status: 'OPEN' })
    expect(official.source_refs).toEqual(expect.arrayContaining([expect.objectContaining({
      ref_type: 'SOURCE_RECORD_VERSION', ref_id: sourceId, version: '1',
    })]))
    await add.click()
    await expect(drawer.getByLabel(labels.title, { exact: true })).toHaveValue('')
    await expect(drawer.getByLabel(labels.source, { exact: true })).toHaveValue('')
    await expect(drawer.getByLabel(labels.rule, { exact: true })).toHaveValue('')
    await closeRecordDrawer(drawer)
  })
}

test('事件列表不自动打开详情，编辑草稿刷新恢复且成功修订清理', async ({ page }) => {
  const qa = await loginApi(QA)
  const title = uniqueRef('事件抽屉草稿')
  const source = await createSourceRecord({
    sourceSystem: 'LIMS', sourceRecordId: uniqueRef('LIMS-DRAWER'),
    occurredAt: new Date().toISOString(), payload: inspectionPayload('ABNORMAL', 42),
  })
  const event = await createEventFromSource({ sourceRecordId: String(source.id), title, description: '原始描述' })
  const key = draftKey(qa, `event:${event.id}:v${event.version}:edit`)
  await loginAs(page)
  await expect(page.locator('.event-list').getByRole('button', { name: title, exact: true })).toBeVisible()
  await expect(page.locator('.workbench-page dialog, .event-workbench, .containment-form, .capa-plan-form')).toHaveCount(0)
  const writes = watchWrites(page)
  await openEvent(page, title)
  const workbench = page.locator('dialog[open] .event-workbench')
  await workbench.getByLabel('描述', { exact: true }).fill('草稿中的修订描述')
  await workbench.getByLabel('修改原因', { exact: true }).fill('现场核对后修订')
  await workbench.getByRole('button', { name: '保存草稿', exact: true }).click()
  await expect.poll(() => readDraft(page, key)).toEqual({ value: {
    description: '草稿中的修订描述', reasonForChange: '现场核对后修订',
  } })
  await page.reload()
  await expect(page.locator('.workbench-page dialog, .event-workbench')).toHaveCount(0)
  expect((await getEvent(qa.token, String(event.id))).description).toBe('原始描述')
  await openEvent(page, title)
  await expect(workbench.getByLabel('描述', { exact: true })).toHaveValue('草稿中的修订描述')
  await expect(workbench.getByLabel('修改原因', { exact: true })).toHaveValue('现场核对后修订')
  expect(writes, 'Local event edits must not revise or transition the official record').toEqual([])
  await workbench.getByRole('button', { name: '保存修订', exact: true }).click()
  await expect.poll(async () => (await getEvent(qa.token, String(event.id))).version).toBe(Number(event.version) + 1)
  expect((await getEvent(qa.token, String(event.id))).description).toBe('草稿中的修订描述')
  await expect.poll(() => readDraft(page, key)).toBeNull()
  expect(writes).toEqual([`PATCH /api/v1/events/${event.id}`])
  await closeRecordDrawer(page.locator('dialog.record-drawer[open]').filter({ has: page.locator('.event-workbench') }))
  await expect(page.locator('.event-list').getByRole('button', { name: title, exact: true })).toBeFocused()
})

for (const language of ['zh-CN', 'en'] as const) {
  test(`签名含义草稿不保存密码，真实签署保留其他编辑并锁定提交（${language}）`, async ({ page }) => {
    const qa = await loginApi(QA)
    const title = uniqueRef('签署与编辑独立草稿')
    const source = await createSourceRecord({
      sourceSystem: 'LIMS', sourceRecordId: uniqueRef('LIMS-SIGNATURE-DRAWER'),
      occurredAt: new Date().toISOString(), payload: inspectionPayload('ABNORMAL', 42),
    })
    const event = await createEventFromSource({ sourceRecordId: String(source.id), title, description: '原始正式描述' })
    const key = draftKey(qa, `event:${event.id}:signature`)
    const editKey = draftKey(qa, `event:${event.id}:v${event.version}:edit`)
    const labels = language === 'en' ? {
      meaning: 'Signing meaning', password: 'Signing password', save: 'Save draft',
      description: 'Description', reason: 'Reason for change', transition: 'Transition reason',
      sign: 'Confirm review signature', revision: 'Save revision', close: 'Close drawer',
      keep: 'Keep editing', unsaved: 'You have unsaved changes',
    } : {
      meaning: '签名含义', password: '签署密码', save: '保存草稿',
      description: '描述', reason: '修改原因', transition: '流转原因',
      sign: '确认签署审阅', revision: '保存修订', close: '关闭抽屉',
      keep: '继续编辑', unsaved: '有未保存的修改',
    }
    await loginAs(page)
    await setLanguage(page, language)
    await openBusinessPage(page, language === 'en' ? 'Quality events' : '质量事件')
    await expect(page.locator('.event-list')).toBeVisible()
    await expect(page.locator('.workbench-page dialog')).toHaveCount(0)
    await page.screenshot({ path: test.info().outputPath('list-default.png'), fullPage: true })
    await openEvent(page, title)
    const drawer = page.locator('dialog.record-drawer[open]').filter({ has: page.locator('.event-workbench') })
    const signature = drawer.locator('.signature-panel')
    const editor = drawer.locator('.event-workbench')
    const writes = watchWrites(page)
    await signature.getByLabel(labels.meaning, { exact: true }).selectOption('CLOSE')
    await signature.getByLabel(labels.password, { exact: true }).fill(QA.password)
    await signature.getByRole('button', { name: labels.save, exact: true }).click()
    await expect.poll(() => readDraft(page, key)).toEqual({ value: { signingMeaning: 'CLOSE' } })
    expect(await page.evaluate((password) => Object.values(localStorage).some((value) => String(value).includes(password)), QA.password)).toBe(false)
    await closeRecordDrawer(drawer)
    await page.reload()
    await openEvent(page, title)
    await expect(signature.getByLabel(labels.meaning, { exact: true })).toHaveValue('CLOSE')
    await expect(signature.getByLabel(labels.password, { exact: true })).toHaveValue('')
    expect(writes, 'Saving a signing meaning must not sign or change a record').toEqual([])
    await signature.getByLabel(labels.meaning, { exact: true }).selectOption('REVIEW')
    await signature.getByRole('button', { name: labels.save, exact: true }).click()
    await editor.getByLabel(labels.description, { exact: true }).fill('已存调查草稿')
    await editor.getByRole('button', { name: labels.save, exact: true }).click()
    await editor.getByLabel(labels.description, { exact: true }).fill('已存调查草稿加未存补充')
    await editor.getByLabel(labels.reason, { exact: true }).fill('现场复核')
    await signature.getByLabel(labels.password, { exact: true }).fill(QA.password)
    let entered!: () => void
    let release!: () => void
    const signing = new Promise<void>((resolve) => { entered = resolve })
    const allowed = new Promise<void>((resolve) => { release = resolve })
    const signPath = `/api/v1/events/${event.id}/esign`
    await page.route(`**${signPath}`, async (route) => {
      entered()
      await allowed
      await route.continue()
    })
    const response = page.waitForResponse((result) => new URL(result.url()).pathname === signPath && result.request().method() === 'POST')
    await signature.getByRole('button', { name: labels.sign, exact: true }).click()
    await signing
    try {
      await expect(editor.getByLabel(labels.description, { exact: true })).toBeDisabled()
      await expect(editor.getByRole('button', { name: labels.revision, exact: true })).toBeDisabled()
      await expect(drawer.getByLabel(labels.transition, { exact: true })).toBeDisabled()
      await expect(signature.getByLabel(labels.password, { exact: true })).toBeDisabled()
      await expect(drawer.getByRole('button', { name: labels.close, exact: true })).toBeDisabled()
    } finally { release() }
    const signResponse = await response
    expect(signResponse.status()).toBe(200)
    const receipt = await signResponse.json() as {
      signature: { id: string; object_version: number; signer_kind: string; signing_meaning: string; record_digest: string }
      event: { version: number }
    }
    expect(receipt.signature).toMatchObject({ object_version: Number(event.version), signer_kind: 'HUMAN', signing_meaning: 'REVIEW' })
    expect(receipt.signature.id).toBeTruthy()
    expect(receipt.signature.record_digest).toMatch(/^[0-9a-f]{64}$/)
    expect(Number(receipt.event.version)).toBe(Number(event.version))
    await expect(signature.getByLabel(labels.password, { exact: true })).toHaveValue('')
    await expect(editor.getByLabel(labels.description, { exact: true })).toHaveValue('已存调查草稿加未存补充')
    await expect(editor.getByLabel(labels.reason, { exact: true })).toHaveValue('现场复核')
    const signed = await getEvent(qa.token, String(event.id))
    expect(signed.description).toBe('原始正式描述')
    expect(Number(signed.version)).toBe(Number(event.version))
    const nextKey = draftKey(qa, `event:${event.id}:v${signed.version}:edit`)
    await expect.poll(() => readDraft(page, nextKey)).toEqual({ value: { description: '已存调查草稿', reasonForChange: '' } })
    await expect.poll(() => readDraft(page, key)).toBeNull()
    await expect.poll(() => readDraft(page, editKey)).toEqual({ value: { description: '已存调查草稿', reasonForChange: '' } })
    await drawer.getByRole('button', { name: labels.close, exact: true }).click()
    await expect(drawer.getByRole('alert')).toContainText(labels.unsaved)
    await drawer.getByRole('button', { name: labels.keep, exact: true }).click()
    await page.screenshot({ path: test.info().outputPath('record-drawer.png'), fullPage: true })
    await editor.getByRole('button', { name: labels.save, exact: true }).click()
    await closeRecordDrawer(drawer)
    await page.reload()
    await openEvent(page, title)
    await expect(editor.getByLabel(labels.description, { exact: true })).toHaveValue('已存调查草稿加未存补充')
    await expect(editor.getByLabel(labels.reason, { exact: true })).toHaveValue('现场复核')
    await editor.getByRole('button', { name: labels.revision, exact: true }).click()
    await expect(editor.getByLabel(labels.reason, { exact: true })).toHaveValue('')
    await expect.poll(() => readDraft(page, nextKey)).toBeNull()
    const revised = await getEvent(qa.token, String(event.id))
    expect(revised.description).toBe('已存调查草稿加未存补充')
    expect(Number(revised.version)).toBe(Number(event.version) + 1)
    expect(await readDraft(page, draftKey(qa, `event:${event.id}:v${revised.version}:edit`))).toBeNull()
    expect(writes).toEqual([`POST ${signPath}`, `PATCH /api/v1/events/${event.id}`])
    await closeRecordDrawer(drawer)
  })
}

test('本机草稿按租户与人员隔离，退出后原人员可恢复', async ({ page }) => {
  const qa = await loginApi(QA)
  const director = await loginApi(DIRECTOR)
  const tenantB = await loginApi(TENANT_B_QA)
  const scope = 'objects:ChangeControl:create'
  const qaTitle = uniqueRef('QA 私有本机草稿')
  await loginAs(page)
  await openBusinessPage(page, '变更控制')
  const section = page.locator('.objects-section')
  let drawer = await addRecord(section)
  await drawer.getByLabel('标题', { exact: true }).fill(qaTitle)
  await drawer.getByRole('button', { name: '保存草稿', exact: true }).click()
  await closeRecordDrawer(drawer)
  await expect.poll(() => readDraft(page, draftKey(qa, scope))).toEqual({ value: { title: qaTitle } })
  for (const [credentials, session] of [[DIRECTOR, director], [TENANT_B_QA, tenantB]] as const) {
    await logoutFromWorkbench(page)
    await loginAs(page, credentials)
    await openBusinessPage(page, '变更控制')
    await expect(section.getByText('已存草稿', { exact: true })).toHaveCount(0)
    drawer = await addRecord(section)
    await expect(drawer.getByLabel('标题', { exact: true })).toHaveValue('')
    const ownTitle = uniqueRef('独立人员草稿')
    await drawer.getByLabel('标题', { exact: true }).fill(ownTitle)
    await drawer.getByRole('button', { name: '保存草稿', exact: true }).click()
    await closeRecordDrawer(drawer)
    await expect.poll(() => readDraft(page, draftKey(session, scope))).toEqual({ value: { title: ownTitle } })
    await expect.poll(() => readDraft(page, draftKey(qa, scope))).toEqual({ value: { title: qaTitle } })
  }
  await logoutFromWorkbench(page)
  await loginAs(page)
  await openBusinessPage(page, '变更控制')
  drawer = await addRecord(section)
  await expect(drawer.getByLabel('标题', { exact: true })).toHaveValue(qaTitle)
  await expect(drawer.getByRole('status')).toContainText('已恢复本机草稿')
  await closeRecordDrawer(drawer)
})
