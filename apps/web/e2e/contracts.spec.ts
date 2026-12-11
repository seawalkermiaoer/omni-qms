import { expect, test } from '@playwright/test'
import {
  AGENT_TOKEN,
  QA,
  SOURCE_TOKEN,
  TENANT_B_QA,
  call,
  createAgentDraft,
  createSourceRecord,
  errorCode,
  findEffectiveDocument,
  getEvent,
  inspectionPayload,
  loginApi,
  must,
  uniqueRef,
} from './support/api'
import { loginAs, openEvent } from './support/ui'

for (const language of ['zh-CN', 'en'] as const) {
  test(`企业名称为必填，错误企业不能创建会话（${language}）`, async ({ page }) => {
    await page.goto('/')
    await page.getByRole('combobox', { name: /^(语言|Language)$/ }).selectOption(language)
    const companyLabel = language === 'en' ? 'Company name' : '企业名称'
    const company = page.getByLabel(companyLabel, { exact: true })
    const submit = page.getByRole('button', { name: language === 'en' ? 'Sign in to quality workbench' : '登录质量工作台' })
    await expect(company).toHaveValue('')
    await expect(company).toHaveAttribute('autocomplete', 'organization')
    await page.getByLabel(language === 'en' ? 'Email' : '邮箱', { exact: true }).fill(QA.email)
    await page.getByLabel(language === 'en' ? 'Password' : '密码', { exact: true }).fill(QA.password)

    const loginRequests: string[] = []
    page.on('request', (request) => {
      if (new URL(request.url()).pathname === '/api/v1/auth/login') loginRequests.push(request.url())
    })
    for (const blank of ['', '   ']) {
      await company.fill(blank)
      await submit.click()
      await expect(company).toHaveAttribute('aria-invalid', 'true')
      await expect(page.getByRole('alert')).toHaveText(language === 'en' ? 'Enter your company name' : '请输入企业名称')
    }
    expect(loginRequests).toHaveLength(0)

    const wrongCompany = uniqueRef('E2E nonexistent company')
    await company.fill(wrongCompany)
    const rejected = page.waitForResponse((response) => new URL(response.url()).pathname === '/api/v1/auth/login')
    await submit.click()
    const response = await rejected
    expect(response.status()).toBe(401)
    expect(errorCode(await response.json())).toBe('INVALID_CREDENTIALS')
    await expect(page.getByRole('alert')).toContainText(language === 'en'
      ? 'Incorrect company name, email or password' : '企业名称、邮箱或密码不正确')
    await expect(company).toHaveValue(wrongCompany)
    await expect(submit).toBeEnabled()
    expect(await page.evaluate(() => sessionStorage.getItem('qms.session.token') === null)).toBe(true)
    await expect(page.getByRole('button', { name: /^(退出登录|Sign out)$/ })).toHaveCount(0)

    await company.fill(`  ${QA.company_name}  `)
    const accepted = page.waitForResponse((result) => new URL(result.url()).pathname === '/api/v1/auth/login')
    await submit.click()
    const success = await accepted
    expect(success.status()).toBe(200)
    expect(success.request().postDataJSON().company_name).toBe(QA.company_name.trim())
    await expect(page.getByRole('button', { name: /^(退出登录|Sign out)$/ })).toBeVisible()
  })
}

test('写入契约：幂等键、If-Match、修改原因与 dry_run', async () => {
  const qa = await loginApi(QA)
  const document = await findEffectiveDocument(qa.token)

  const draft = await createAgentDraft({
    title: uniqueRef('E2E 契约'),
    description: '契约验证用事件',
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
  const version = Number(draft.version)

  const missingKey = await call('POST', '/api/v1/recalls', {
    token: qa.token,
    idempotencyKey: null,
    body: {
      recall_level: 'LEVEL_2',
      scope: uniqueRef('LOT'),
      started_at: new Date().toISOString(),
      dry_run: false,
    },
  })
  expect(missingKey.status).toBe(400)
  expect(errorCode(missingKey.body)).toBe('IDEMPOTENCY_KEY_REQUIRED')

  const noPrecondition = await call('PATCH', `/api/v1/events/${eventId}`, {
    token: qa.token,
    body: {
      changes: { description: '缺少 If-Match 的修订' },
      reason_for_change: '契约验证',
      dry_run: false,
    },
  })
  expect(noPrecondition.status).toBe(428)
  expect(errorCode(noPrecondition.body)).toBe('PRECONDITION_REQUIRED')

  const staleVersion = await call('PATCH', `/api/v1/events/${eventId}`, {
    token: qa.token,
    ifMatch: `"${version + 99}"`,
    body: {
      changes: { description: '版本冲突的修订' },
      reason_for_change: '契约验证',
      dry_run: false,
    },
  })
  expect(staleVersion.status).toBe(409)
  expect(errorCode(staleVersion.body)).toBe('VERSION_CONFLICT')

  const noReason = await call('PATCH', `/api/v1/events/${eventId}`, {
    token: qa.token,
    ifMatch: `"${version}"`,
    body: { changes: { description: '缺少原因的修订' }, reason_for_change: '', dry_run: false },
  })
  expect(noReason.status).toBe(422)
  expect(errorCode(noReason.body)).toBe('REASON_FOR_CHANGE_REQUIRED')

  const revised = await call<{ version: number }>('PATCH', `/api/v1/events/${eventId}`, {
    token: qa.token,
    ifMatch: `"${version}"`,
    body: {
      changes: { description: '补充现场核实结果。' },
      reason_for_change: '现场复核',
      dry_run: false,
    },
  })
  const revisedBody = must(revised, 200, 'revision')
  expect(revisedBody.version).toBeGreaterThan(version)

  const current = await getEvent(qa.token, eventId)
  expect(current.description).toBe('补充现场核实结果。')

  // 同一幂等键 + 同一载荷必须重放，不能产生第二条记录
  const recordId = uniqueRef('LIMS-IDEM')
  const body = {
    source_system: 'LIMS',
    source_record_id: recordId,
    source_version: '1',
    site_id: 'SITE-A',
    occurred_at: new Date().toISOString(),
    unit: 'cfu_per_25g',
    payload: inspectionPayload('NORMAL', 3),
    sync_run_id: uniqueRef('SYNC'),
    object_type: 'QUALITY_EVENT',
    dry_run: false,
  }
  const key = uniqueRef('IDEM')
  const first = await call('POST', '/api/v1/source-records', {
    token: SOURCE_TOKEN,
    idempotencyKey: key,
    body,
  })
  const firstBody = must(first, 201, 'first source record')
  const replay = await call('POST', '/api/v1/source-records', {
    token: SOURCE_TOKEN,
    idempotencyKey: key,
    body,
  })
  const replayBody = must(replay, 201, 'replayed source record')
  expect(replayBody.id).toBe(firstBody.id)

  const conflict = await call('POST', '/api/v1/source-records', {
    token: SOURCE_TOKEN,
    idempotencyKey: key,
    body: { ...body, source_record_id: uniqueRef('LIMS-OTHER') },
  })
  expect(conflict.status).toBe(409)
  expect(errorCode(conflict.body)).toBe('IDEMPOTENCY_KEY_CONFLICT')

  // dry_run 不得落库
  const dryScope = uniqueRef('LOT-DRY')
  const preview = await call('POST', '/api/v1/recalls', {
    token: qa.token,
    body: {
      recall_level: 'LEVEL_2',
      scope: dryScope,
      started_at: new Date().toISOString(),
      dry_run: true,
    },
  })
  const previewBody = must(preview, 200, 'dry run preview')
  expect(previewBody.dry_run).toBe(true)

  const recalls = await call<{ items: Array<Record<string, unknown>> }>('GET', '/api/v1/recalls', {
    token: qa.token,
  })
  const recallItems = must(recalls, 200, 'list recalls').items
  expect(recallItems.some((item) => item.scope === dryScope)).toBe(false)
})

test('身份只能来自服务端会话：请求头不得切换租户，跨租户读取返回 404', async ({ page }) => {
  const qa = await loginApi(QA)
  const tenantB = await loginApi(TENANT_B_QA)
  expect(tenantB.tenantId).not.toBe(qa.tenantId)

  const document = await findEffectiveDocument(qa.token)
  const draft = await createAgentDraft({
    title: uniqueRef('E2E 租户隔离'),
    description: '租户 A 的事件',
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

  const crossTenant = await call('GET', `/api/v1/events/${eventId}`, { token: tenantB.token })
  expect(crossTenant.status).toBe(404)
  expect(errorCode(crossTenant.body)).toBeDefined()

  const forgedHeaders = await call('GET', `/api/v1/events/${eventId}`, {
    token: tenantB.token,
    headers: { 'X-Tenant-Id': qa.tenantId, 'X-Actor-Id': qa.actorId },
  })
  expect(forgedHeaders.status).toBe(400)
  expect(errorCode(forgedHeaders.body)).toBe('CALLER_CONTROLLED_IDENTITY_REJECTED')

  const tenantBEvents = await call<{ items: Array<Record<string, unknown>> }>(
    'GET',
    '/api/v1/events?limit=100',
    { token: tenantB.token },
  )
  const items = must(tenantBEvents, 200, 'tenant B event list').items
  expect(items.some((item) => item.id === eventId)).toBe(false)

  const firstActorResponse = page.waitForResponse((response) => new URL(response.url()).pathname === '/api/v1/auth/me')
  await loginAs(page, { ...QA, company_name: `  ${QA.company_name}  `, email: `  ${QA.email}  ` })
  expect((await (await firstActorResponse).json()).actor.tenant_id).toBe(qa.tenantId)
  await expect(page.locator('.event-list').getByRole('button', { name: String(draft.title), exact: true })).toBeVisible()

  await page.getByRole('button', { name: '退出登录' }).click()
  await expect(page.getByLabel('企业名称', { exact: true })).toHaveValue('')
  expect(await page.evaluate(() => sessionStorage.getItem('qms.session.token') === null)).toBe(true)
  const secondActorResponse = page.waitForResponse((response) => new URL(response.url()).pathname === '/api/v1/auth/me')
  const secondEventsResponse = page.waitForResponse((response) => new URL(response.url()).pathname === '/api/v1/events')
  await loginAs(page, TENANT_B_QA)
  expect((await (await secondActorResponse).json()).actor.tenant_id).toBe(tenantB.tenantId)
  const browserTenantBEvents = await (await secondEventsResponse).json()
  expect(browserTenantBEvents.items.some((item: { id: string }) => item.id === eventId)).toBe(false)
  await expect(page.locator('.event-list')).toBeAttached()
  await expect(page.locator('.event-list').getByRole('button', { name: String(draft.title), exact: true })).toHaveCount(0)
  const browserTenantBToken = await page.evaluate(() => sessionStorage.getItem('qms.session.token'))
  if (!browserTenantBToken) throw new Error('Tenant B browser session was not persisted')
  expect((await call('GET', `/api/v1/events/${eventId}`, { token: browserTenantBToken })).status).toBe(404)

  await page.getByRole('button', { name: '退出登录' }).click()
  await loginAs(page)
  await expect(page.locator('.event-list').getByRole('button', { name: String(draft.title), exact: true })).toBeVisible()
})

test('UI 修订必须填写修改原因且服务端版本随之推进', async ({ page }) => {
  const qa = await loginApi(QA)
  const document = await findEffectiveDocument(qa.token)
  const title = uniqueRef('E2E 修订')
  const draft = await createAgentDraft({
    title,
    description: '原始描述',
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
  const before = Number(draft.version)

  await loginAs(page)
  await openEvent(page, title)

  await page.getByRole('button', { name: '保存修订' }).click()
  await expect(page.getByText('必须填写修改原因')).toBeVisible()

  await page.getByLabel('描述').fill('修订后的描述')
  await page.getByLabel('修改原因').fill('现场复核')
  await page.getByRole('button', { name: '保存修订' }).click()
  await expect(page.getByText('必须填写修改原因')).toBeHidden()

  await expect
    .poll(async () => Number((await getEvent(qa.token, eventId)).version))
    .toBeGreaterThan(before)

  const after = await getEvent(qa.token, eventId)
  expect(after.description).toBe('修订后的描述')
})

test('源系统事实不得由代理写入，源系统令牌不得越界写入或执行人签动作', async () => {
  const asAgent = await call('POST', '/api/v1/source-records', {
    token: AGENT_TOKEN,
    body: {
      source_system: 'LIMS',
      source_record_id: uniqueRef('LIMS-AGENT'),
      source_version: '1',
      site_id: 'SITE-A',
      occurred_at: new Date().toISOString(),
      unit: 'cfu_per_25g',
      payload: inspectionPayload('ABNORMAL', 7),
      sync_run_id: uniqueRef('SYNC'),
      object_type: 'QUALITY_EVENT',
      dry_run: false,
    },
  })
  expect(asAgent.status).toBe(403)
  expect(errorCode(asAgent.body)).toBe('AGENT_NOT_PERMITTED')

  const unbound = await call('POST', '/api/v1/source-records', {
    token: SOURCE_TOKEN,
    body: {
      source_system: 'ERP',
      source_record_id: uniqueRef('ERP-UNBOUND'),
      source_version: '1',
      site_id: 'SITE-A',
      occurred_at: new Date().toISOString(),
      unit: 'kg',
      payload: inspectionPayload('ABNORMAL', 7),
      sync_run_id: uniqueRef('SYNC'),
      object_type: 'QUALITY_EVENT',
      dry_run: false,
    },
  })
  expect(unbound.status).toBe(403)
  expect(errorCode(unbound.body)).toBe('SOURCE_SYSTEM_NOT_ALLOWED')

  const humanAction = await call('POST', '/api/v1/recalls', {
    token: SOURCE_TOKEN,
    body: {
      recall_level: 'LEVEL_2',
      scope: uniqueRef('LOT'),
      started_at: new Date().toISOString(),
      dry_run: false,
    },
  })
  expect(humanAction.status).toBe(403)
  expect(errorCode(humanAction.body)).toBe('SYSTEM_NOT_PERMITTED')

  const created = await createSourceRecord({
    sourceSystem: 'LIMS',
    sourceRecordId: uniqueRef('LIMS-SOURCE'),
    occurredAt: new Date().toISOString(),
    payload: inspectionPayload('ABNORMAL', 7),
  })
  expect(created.source_system).toBe('LIMS')
})
