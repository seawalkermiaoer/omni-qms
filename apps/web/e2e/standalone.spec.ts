import { expect, test } from '@playwright/test'
import { call, DIRECTOR, loginApi, must, QA, uniqueRef } from './support/api'
import { loginAs, logoutFromWorkbench, openBusinessPage } from './support/ui'

test('企业品牌保存后改变顶部、首页、浏览器标题，退出后不泄漏租户品牌', async ({ page }) => {
  const admin = await loginApi(DIRECTOR)
  const original = must(await call('GET', '/api/v1/admin/branding', { token: admin.token }), 200, 'load branding')
  const name = uniqueRef('Synthetic Group')
  try {
    await loginAs(page, DIRECTOR)
    await openBusinessPage(page, '企业设置')
    await page.getByRole('tabpanel').getByLabel('显示名称', { exact: true }).fill(name)
    await page.getByRole('tabpanel').getByLabel('简称', { exact: true }).fill('SG')
    await page.getByRole('tabpanel').getByLabel('副标题', { exact: true }).fill('Synthetic quality evidence')
    await page.getByRole('tabpanel').getByRole('button', { name: '保存', exact: true }).click()
    await expect(page.getByRole('status')).toHaveText('设置已保存。')
    await expect(page.locator('header .brand')).toContainText('SG')
    await expect(page).toHaveTitle(new RegExp(name))
    await openBusinessPage(page, '工作台')
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(`${name} · 工作台`)
    const logout = page.waitForResponse(response => response.url().endsWith('/api/v1/auth/logout'))
    await page.getByRole('button', { name: '退出登录' }).click()
    expect((await logout).status()).toBe(200)
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('OMNI-QMS 质量工作台')
    await expect(page.getByLabel('邮箱', { exact: true })).toBeVisible()
    await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(1)
  } finally {
    must(await call('PUT', '/api/v1/admin/branding', { token: admin.token, body: original }), 200, 'restore branding')
  }
})

test('管理后台维护工厂、预建用户、手工身份绑定并支持双语', async ({ page }) => {
  const admin = await loginApi(DIRECTOR)
  const code = uniqueRef('PLANT')
  const name = uniqueRef('Synthetic Factory')
  const email = `${uniqueRef('user')}@example.test`
  let siteId = ''
  let actorId = ''
  try {
    await loginAs(page, DIRECTOR)
    await openBusinessPage(page, '企业设置')
    await page.getByRole('tab', { name: '工厂管理' }).click()
    await page.getByRole('tabpanel').getByLabel('工厂代码', { exact: true }).fill(code)
    await page.getByRole('tabpanel').getByLabel('工厂名称', { exact: true }).first().fill(name)
    await page.getByRole('button', { name: '创建工厂', exact: true }).click()
    await expect(page.getByRole('status')).toHaveText('设置已保存。')
    const sites = must(await call<{ items: Array<{ id: string; code: string }> }>('GET', '/api/v1/admin/sites', { token: admin.token }), 200, 'list sites')
    siteId = sites.items.find(site => site.code === code)!.id
    await page.getByLabel('工厂', { exact: true }).selectOption(code)
    const eventsRequest = page.waitForRequest(request => request.url().includes('/api/v1/events?limit=100&site_id='))
    await openBusinessPage(page, '工作台')
    expect((await eventsRequest).url()).toContain(`site_id=${encodeURIComponent(code)}`)
    await openBusinessPage(page, '企业设置')
    await page.getByRole('tab', { name: '用户与绑定' }).click()
    await page.locator('details').filter({ has: page.getByText('预建用户', { exact: true }) }).first().locator('summary').click()
    const create = page.locator('details').filter({ has: page.getByRole('button', { name: '预建用户', exact: true }) })
    await create.getByLabel('显示名称', { exact: true }).fill('Synthetic user')
    await create.getByLabel('企业邮箱', { exact: true }).fill(email)
    await create.getByLabel('登录密码（可留空）', { exact: true }).fill('SyntheticLogin123!')
    await create.getByLabel('角色代码', { exact: true }).fill('QA')
    await create.getByLabel('可见工厂代码', { exact: true }).fill(code)
    await create.getByRole('button', { name: '预建用户', exact: true }).click()
    await expect(page.getByRole('status')).toHaveText('设置已保存。')
    const users = must(await call<{ items: Array<{ id: string; email: string }> }>('GET', '/api/v1/admin/actors', { token: admin.token }), 200, 'list users')
    actorId = users.items.find(user => user.email === email)!.id
    const card = page.locator('details').filter({ has: page.locator('summary').filter({ hasText: email }) })
    await card.locator('summary').click()
    await card.getByRole('combobox', { name: '身份平台', exact: true }).selectOption('FEISHU')
    await card.getByLabel('外部用户唯一标识', { exact: true }).fill('synthetic-external-subject')
    await card.getByRole('button', { name: '绑定身份', exact: true }).click()
    await expect(page.getByRole('status')).toHaveText('设置已保存。')
    await card.locator('summary').click()
    await expect(card).toContainText('synthetic-external-subject')
    page.once('dialog', dialog => dialog.accept())
    await card.getByRole('button', { name: '解除绑定', exact: true }).click()
    await expect(page.getByRole('status')).toHaveText('设置已保存。')
    await page.getByRole('tab', { name: '企业单点登录' }).click()
    const provider = page.locator('form').filter({ has: page.getByRole('heading', { name: '飞书 / Lark', exact: true }) })
    await provider.getByLabel('应用 ID', { exact: true }).fill('synthetic-acceptance-app')
    await provider.getByLabel('应用密钥', { exact: true }).fill('synthetic-acceptance-secret')
    await provider.getByRole('combobox', { name: '飞书 / Lark 区域', exact: true }).selectOption('https://open.larksuite.com')
    const saveProvider = page.waitForResponse(response => response.url().endsWith('/api/v1/admin/sso/providers/FEISHU') && response.request().method() === 'PUT')
    await provider.getByRole('button', { name: '保存', exact: true }).click()
    expect((await saveProvider).status()).toBe(200)
    await expect(page.getByRole('status')).toHaveText('设置已保存。')
    await expect(provider.getByLabel('应用密钥', { exact: true })).toHaveValue('')
    const keepSecret = page.waitForResponse(response => response.url().endsWith('/api/v1/admin/sso/providers/FEISHU') && response.request().method() === 'PUT')
    await provider.getByRole('button', { name: '保存', exact: true }).click()
    const retained = await keepSecret
    expect(retained.status()).toBe(200)
    expect(retained.request().postDataJSON()).not.toHaveProperty('client_secret')
    await expect(provider.getByLabel('应用密钥', { exact: true })).toHaveValue('')
    await expect(page.getByLabel('回调地址').nth(1)).toHaveValue(/\/auth\/sso\/feishu\/callback$/)
    await page.getByLabel('语言', { exact: true }).selectOption('en')
    await expect(page.getByRole('tab', { name: 'Enterprise SSO', exact: true })).toHaveAttribute('aria-selected', 'true')
    await expect(page.getByRole('combobox', { name: 'Feishu / Lark region', exact: true })).toHaveValue('https://open.larksuite.com')
    await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth)).toBeLessThanOrEqual(1)
  } finally {
    if (siteId) must(await call('PATCH', `/api/v1/admin/sites/${siteId}`, { token: admin.token, body: { status: 'INACTIVE' } }), 200, 'retire test site')
    if (actorId) must(await call('PATCH', `/api/v1/admin/actors/${actorId}`, { token: admin.token, body: { active: false } }), 200, 'disable test user')
  }
})

test('独立签名口令校验、设置与轮换使用真实服务', async ({ page }) => {
  const admin = await loginApi(DIRECTOR)
  const email = `${uniqueRef('signer')}@example.test`
  const user = must(await call<{ id: string }>('POST', '/api/v1/admin/actors', { token: admin.token,
    body: { display_name: 'Synthetic standalone signing verifier', email, password: 'SyntheticLogin123!', max_gate: 'G3', roles: ['QUALITY_DIRECTOR'] } }), 201, 'provision signer')
  try {
    await loginAs(page, { ...QA, email, password: 'SyntheticLogin123!' })
    await expect(page.locator('.actor-name')).toHaveText('Synthetic standalone signing verifier')
    const account = await page.locator('.header-user-pill').evaluate(pill => {
      const label = pill.querySelector('.actor-name')!.getBoundingClientRect()
      const bounds = pill.getBoundingClientRect()
      return { top: label.top, bottom: label.bottom, containerTop: bounds.top, containerBottom: bounds.bottom }
    })
    expect(account.top).toBeGreaterThanOrEqual(account.containerTop)
    expect(account.bottom).toBeLessThanOrEqual(account.containerBottom)
    await page.getByRole('button', { name: '签名口令', exact: true }).click()
    const dialog = page.getByRole('dialog', { name: '签名口令', exact: true })
    await expect(dialog).toBeVisible()
    await dialog.getByLabel('当前登录密码').fill('SyntheticLogin123!')
    await dialog.getByLabel('新签名口令（至少 8 位）').fill('SyntheticSign123!')
    await dialog.getByLabel('确认新签名口令').fill('Mismatch123!')
    await dialog.getByRole('button', { name: '保存', exact: true }).click()
    await expect(dialog.getByRole('alert')).toHaveText('请填写至少 8 位且两次一致的口令。')
    await dialog.getByLabel('确认新签名口令').fill('SyntheticSign123!')
    await dialog.getByRole('button', { name: '保存', exact: true }).click()
    await expect(dialog.getByRole('status')).toHaveText('设置已保存。')
    await dialog.getByRole('button', { name: '关闭', exact: true }).click()
    await page.getByRole('button', { name: '签名口令', exact: true }).click()
    await dialog.getByLabel('当前签名口令').fill('SyntheticSign123!')
    await dialog.getByLabel('新签名口令（至少 8 位）').fill('SyntheticNewSign123!')
    await dialog.getByLabel('确认新签名口令').fill('SyntheticNewSign123!')
    await dialog.getByRole('button', { name: '保存', exact: true }).click()
    await expect(dialog.getByRole('status')).toHaveText('设置已保存。')
  } finally {
    must(await call('PATCH', `/api/v1/admin/actors/${user.id}`, { token: admin.token, body: { active: false } }), 200, 'disable test signer')
  }
})

test('普通用户不能进入企业设置且无效 SSO 请求不创建会话', async ({ page }) => {
  await loginAs(page)
  await page.goto('/#/system/settings')
  await expect(page.getByRole('alert')).toHaveText('仅集团管理员可访问企业设置。')
  await expect(page.locator('#business-navigation a[href="#/system/settings"]')).toHaveCount(0)
  await logoutFromWorkbench(page)
  await page.goto('/#/sso-callback?error=SSO_STATE_INVALID&ticket=synthetic-ticket')
  await expect(page.getByRole('alert')).toHaveText('登录请求已失效，请重新登录。')
  await expect(page).toHaveURL(/#\/sso-callback$/)
  await expect(page.getByRole('button', { name: '退出登录' })).toHaveCount(0)
})
