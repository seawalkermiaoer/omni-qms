import { expect, test, type Page } from '@playwright/test'
import { addRecord, closeRecordDrawer, loginAs, openBusinessPage } from './support/ui'

// Deliberately independent of the application registry: missing, renamed or
// misbound business links must fail acceptance rather than change the oracle.
const businessPages = [
  { path: '/', zh: '工作台', en: 'Workbench' },
  { path: '/events', zh: '质量事件', en: 'Quality events' },
  { path: '/objects/ContainmentAction', zh: '遏制措施', en: 'Containment actions' },
  { path: '/objects/ProblemSolving', zh: '问题解决（CAPA）', en: 'Problem solving (CAPA)' },
  { path: '/recalls', zh: '召回管理', en: 'Recall management' },
  { path: '/objects/ControlledDocument', zh: '受控文件', en: 'Controlled documents' },
  { path: '/objects/TrainingRecord', zh: '培训记录', en: 'Training records' },
  { path: '/objects/ChangeControl', zh: '变更控制', en: 'Change control' },
  { path: '/objects/AuditCase', zh: '审核管理', en: 'Audit management' },
  { path: '/objects/RiskItem', zh: '风险管理', en: 'Risk management' },
  { path: '/objects/InspectionSpec', zh: '检验规范', en: 'Inspection specifications' },
  { path: '/objects/ComplianceParty', zh: '合规相关方', en: 'Compliance parties' },
  { path: '/objects/ProductReference', zh: '产品资料', en: 'Product references' },
  { path: '/objects/LotGenealogy', zh: '批次谱系', en: 'Lot genealogy' },
  { path: '/objects/EvidenceSnapshot', zh: '证据快照', en: 'Evidence snapshots' },
  { path: '/system/audit', zh: '审计验真', en: 'Audit verification' },
  { path: '/system/validation', zh: '验证报告', en: 'Validation reports' },
  { path: '/system/sync', zh: '来源同步', en: 'Source synchronization' },
  { path: '/system/outbox', zh: '指令投递', en: 'Command delivery' },
] as const

const groups = {
  'zh-CN': ['质量业务', '文件与人员', '质量保证', '供应链与追溯', '系统与集成'],
  en: ['Quality operations', 'Documents & people', 'Quality assurance', 'Supply chain & traceability', 'System & integrations'],
}

async function setLanguage(page: Page, language: 'zh-CN' | 'en'): Promise<void> {
  await page.getByRole('combobox', { name: /^(语言|Language)$/ }).selectOption(language)
  await expect(page.locator('html')).toHaveAttribute('lang', language)
}

async function expectNoHorizontalOverflow(page: Page): Promise<void> {
  await expect.poll(() => page.evaluate(() =>
    Math.max(document.documentElement.scrollWidth, document.body.scrollWidth) - window.innerWidth,
  )).toBeLessThanOrEqual(1)
}

async function expectWorkbenchReady(page: Page): Promise<void> {
  await expect(page.locator('.event-list')).toBeAttached()
  await expect(page.locator('.event-list-section')).toBeVisible()
  await expect(page.locator('.workbench-page dialog[open], .event-workbench, .containment-form')).toHaveCount(0)
  await expect(page.locator('.capa-section dialog[open], .capa-plan-form')).toHaveCount(0)
  await expect(page.locator('.workbench-page').getByRole('alert')).toHaveCount(0)
}

for (const language of ['zh-CN', 'en'] as const) {
  test(`分组菜单的全部业务链接与绑定页面（${language}）`, async ({ page }) => {
    test.setTimeout(60_000)
    await loginAs(page)
    await setLanguage(page, language)
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(language === 'en' ? 'Workbench' : '工作台')

    const writes: string[] = []
    page.on('request', (request) => {
      if (!['GET', 'HEAD', 'OPTIONS'].includes(request.method())) writes.push(request.url())
    })
    const headings = page.locator('#business-navigation .navigation-heading')
    await expect(headings).toHaveCount(groups[language].length)
    for (const [index, label] of groups[language].entries()) {
      await expect(headings.nth(index)).toContainText(label)
    }
    await expect(page.locator('#business-navigation a')).toHaveCount(businessPages.length)

    for (const destination of businessPages) {
      const label = language === 'en' ? destination.en : destination.zh
      await test.step(`${label} → ${destination.path}`, async () => {
        await openBusinessPage(page, label)
        await expect.poll(() => new URL(page.url()).hash).toBe(`#${destination.path}`)
        await expect(page.getByRole('heading', { level: 1 })).toHaveText(label)
        await expect(page.locator('#business-navigation a[aria-current="page"]')).toHaveCount(1)
        await expect(page.locator('#business-navigation a[aria-current="page"]')).toHaveAttribute('href', `#${destination.path}`)

        if (destination.path.startsWith('/objects/')) {
          const section = page.locator('.objects-section')
          await expect(section.getByRole('heading', { level: 2 })).toHaveText(label)
          await expect(section.getByRole('navigation', {
            name: language === 'en' ? `Record list: ${label}` : `${label}列表`, exact: true, includeHidden: true,
          })).toBeAttached()
          await expect(section.getByText(/^(正在加载记录…|Loading records…|正在加载记录详情…|Loading record details…)$/)).toHaveCount(0)
          await expect(section.getByRole('alert')).toHaveCount(0)
          await expect(section.locator('.object-types')).toHaveCount(0)
          await expect(section.locator('dialog[open], .object-create, .object-record-detail')).toHaveCount(0)
        } else if (destination.path === '/' || destination.path === '/events') {
          await expectWorkbenchReady(page)
          await expect(page.locator('.capa-section')).toBeVisible()
          // The default workbench must not silently mount the moved operations.
          await expect(page.locator('.recall-section, .source-freshness, .outbox-section, .audit-verify-panel, .auto-oq-panel')).toHaveCount(0)
        } else {
          const sections: Record<string, { selector: string; zh: string; en: string }> = {
            '/recalls': { selector: '.recall-section', zh: '召回协调与数量平衡', en: 'Recall coordination and quantity balance' },
            '/system/audit': { selector: '.audit-verify-panel', zh: '审计哈希链', en: 'Audit hash chain' },
            '/system/validation': { selector: '.auto-oq-panel', zh: 'Auto-OQ 验证报告', en: 'Auto-OQ verification report' },
            '/system/sync': { selector: '.source-freshness', zh: '源系统同步与证据新鲜度', en: 'Source synchronization and evidence freshness' },
            '/system/outbox': { selector: '.outbox-section', zh: '未送达指令', en: 'Undelivered commands' },
          }
          const section = sections[destination.path]
          if (section === undefined) throw new Error(`Missing route assertion: ${destination.path}`)
          await expect(page.locator(section.selector).getByRole('heading', {
            name: language === 'en' ? section.en : section.zh, exact: true,
          })).toBeVisible()
          await expect(page.locator('.event-list')).toHaveCount(0)
          if (destination.path === '/recalls' || destination.path === '/system/outbox') {
            await expect(page.locator(section.selector).locator('dialog, input, select, textarea')).toHaveCount(0)
          }
        }
        await expectNoHorizontalOverflow(page)
      })
    }
    expect(writes, 'Menu navigation must not create business records or run verification').toEqual([])
  })
}

test('业务分组可折叠、记住偏好，且不影响其他分组', async ({ page }) => {
  await loginAs(page)
  const toggle = page.getByRole('button', { name: /^(菜单|Menu)$/ })
  const openMenuIfMobile = async () => {
    if (await toggle.isVisible() && await toggle.getAttribute('aria-expanded') !== 'true') await toggle.click()
  }
  await openMenuIfMobile()
  const heading = page.getByRole('button', { name: '文件与人员', exact: true })
  await expect(heading).toHaveAttribute('aria-expanded', 'true')
  await heading.click()
  await expect(heading).toHaveAttribute('aria-expanded', 'false')
  await expect(page.getByRole('link', { name: '受控文件', exact: true })).toBeHidden()
  await expect(page.getByRole('link', { name: '培训记录', exact: true })).toBeHidden()
  await expect(page.getByRole('link', { name: '质量事件', exact: true })).toBeVisible()
  await expectNoHorizontalOverflow(page)
  await page.reload()
  await expect(page.getByRole('button', { name: '退出登录' })).toBeVisible()
  await openMenuIfMobile()
  await expect(heading).toHaveAttribute('aria-expanded', 'false')
  await expect(page.getByRole('link', { name: '受控文件', exact: true })).toBeHidden()
  await heading.click()
  await expect(heading).toHaveAttribute('aria-expanded', 'true')
  await expect(page.getByRole('link', { name: '受控文件', exact: true })).toBeVisible()
})

test('暖白青绿主题的小字和菜单保持足够对比度', async ({ page }, testInfo) => {
  await loginAs(page)
  await openBusinessPage(page, '变更控制')
  await setLanguage(page, 'en')
  const menu = page.getByRole('button', { name: 'Menu', exact: true })
  if (await menu.isVisible()) await menu.click()
  await page.mouse.move(0, 0)
  const measureContrasts = () => page.evaluate(() => {
    const luminance = (color: string) => {
      const channels = color.match(/[\d.]+/g)!.slice(0, 3).map(Number)
        .map((channel) => channel / 255)
        .map((channel) => channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4)
      return channels[0]! * 0.2126 + channels[1]! * 0.7152 + channels[2]! * 0.0722
    }
    return ([
      ['.eyebrow', 'body'],
      ['.navigation-heading > span:first-child', '#business-navigation'],
      ['.brand strong', '.workbench-header'],
      ['.navigation-group a.active', '.navigation-group a.active'],
    ] as const).map(([foreground, background]) => {
      const text = getComputedStyle(document.querySelector(foreground)!).color
      const surface = getComputedStyle(document.querySelector(background)!).backgroundColor
      const a = luminance(text)
      const b = luminance(surface)
      return { foreground, text, surface, ratio: (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05) }
    })
  })
  await expect.poll(async () => (await measureContrasts()).every(c => c.ratio >= 4.5)).toBe(true)
  for (const contrast of await measureContrasts()) {
    expect(contrast.ratio, JSON.stringify(contrast)).toBeGreaterThanOrEqual(4.5)
  }
  await expectNoHorizontalOverflow(page)
  await page.screenshot({ path: testInfo.outputPath('theme-contrast.png') })
})

test('窗口高度缩小时折叠菜单提示重新回到屏幕内', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  await loginAs(page)
  await page.getByRole('button', { name: '收起侧栏', exact: true }).click()
  const link = page.getByRole('link', { name: '指令投递', exact: true })
  await link.focus()
  const label = link.locator('.navigation-label')
  await expect(label).toBeVisible()
  await page.setViewportSize({ width: 1280, height: 500 })
  await expect.poll(() => label.evaluate((element) => {
    const bounds = element.getBoundingClientRect()
    return bounds.top >= 7 && bounds.bottom <= innerHeight - 7
  })).toBe(true)
})

test('14 类对象均可直达：质量事件和召回记录也绑定到指定契约', async ({ page }) => {
  await loginAs(page)
  // The other twelve object types are covered through the business menu above.
  for (const [type, label] of [['QualityEvent', '质量事件'], ['RecallCase', '召回管理']] as const) {
    await page.goto(`/#/objects/${type}`)
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(label)
    const section = page.locator('.objects-section')
    await expect(section.getByRole('heading', { level: 2 })).toHaveText(label)
    await expect(section.getByRole('navigation', { name: `${label}列表`, exact: true, includeHidden: true })).toBeAttached()
    await expect(section.locator('.object-types')).toHaveCount(0)
  }
})

test('切换语言保留未提交对象草稿，刷新回列表并保留语言与直达路由', async ({ page }) => {
  await loginAs(page)
  await openBusinessPage(page, '变更控制')
  const section = page.locator('.objects-section')
  const title = '仅用于验证输入保留的未提交标题'
  const drawer = await addRecord(section)
  await drawer.getByLabel('标题', { exact: true }).fill(title)
  await drawer.getByLabel('变更类型', { exact: true }).fill('PROCESS')

  const writes: string[] = []
  page.on('request', (request) => {
    if (!['GET', 'HEAD', 'OPTIONS'].includes(request.method())) writes.push(request.url())
  })
  await drawer.getByRole('button', { name: '保存草稿', exact: true }).click()
  await expect(drawer.getByRole('status')).toContainText('草稿已保存到本机')
  await closeRecordDrawer(drawer)
  for (const language of ['en', 'zh-CN', 'en'] as const) {
    await setLanguage(page, language)
    await expect(page).toHaveURL(/#\/objects\/ChangeControl$/)
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(language === 'en' ? 'Change control' : '变更控制')
    const reopened = await addRecord(section)
    await expect(reopened.getByLabel(language === 'en' ? 'Title' : '标题', { exact: true })).toHaveValue(title)
    await expect(reopened.getByLabel(language === 'en' ? 'Change type' : '变更类型', { exact: true })).toHaveValue('PROCESS')
    await expect(reopened.getByRole('button', { name: language === 'en' ? 'Create record' : '创建记录', exact: true })).toBeVisible()
    await closeRecordDrawer(reopened)
  }
  await expect(page).toHaveTitle('OMNI-QMS Quality Workbench')
  await page.reload()
  await expect(page.locator('html')).toHaveAttribute('lang', 'en')
  await expect(page.getByRole('combobox', { name: 'Language', exact: true })).toHaveValue('en')
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Change control')
  await expect(page).toHaveURL(/#\/objects\/ChangeControl$/)
  await expect(section.locator('dialog[open], .object-create')).toHaveCount(0)
  await expect(section.getByText('Saved draft', { exact: true })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Sign out', exact: true })).toBeVisible()
  const restored = await addRecord(section)
  await expect(restored.getByLabel('Title', { exact: true })).toHaveValue(title)
  await expect(restored.getByLabel('Change type', { exact: true })).toHaveValue('PROCESS')
  await closeRecordDrawer(restored)

  await setLanguage(page, 'zh-CN')
  await page.reload()
  await expect(page.locator('html')).toHaveAttribute('lang', 'zh-CN')
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('变更控制')
  await expect(page).toHaveTitle('OMNI-QMS 质量工作台')
  expect(writes, 'Switching locale and restoring a session must not submit the draft').toEqual([])
})

test('未知路由与未知对象安全显示不存在，不回退到其他对象', async ({ page }) => {
  await loginAs(page)
  const objectRequests: string[] = []
  page.on('request', (request) => {
    if (/\/api\/v1\/objects\//.test(request.url())) objectRequests.push(request.url())
  })
  for (const path of ['/does-not-exist', '/objects/UnknownObject']) {
    await page.goto(`/#${path}`)
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('页面不存在')
    await expect(page.getByText('请通过左侧菜单选择业务页面。', { exact: true })).toBeVisible()
    await expect(page.locator('.objects-section, .event-list')).toHaveCount(0)
    await page.getByRole('link', { name: '返回工作台', exact: true }).click()
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('工作台')
    await expectWorkbenchReady(page)
  }
  expect(objectRequests, 'An unknown object must not fetch an arbitrary contract or record').toEqual([])
})

test('393px 菜单选择后关闭，Escape 关闭并恢复焦点，中英文无横向溢出', async ({ page }) => {
  await page.setViewportSize({ width: 393, height: 851 })
  await loginAs(page)
  for (const language of ['zh-CN', 'en'] as const) {
    await setLanguage(page, language)
    const menu = page.getByRole('button', { name: language === 'en' ? 'Menu' : '菜单', exact: true })
    const navigation = page.getByRole('navigation', { name: language === 'en' ? 'Business navigation' : '业务导航', exact: true })
    await expect(menu).toBeVisible()
    await expect(menu).toHaveAttribute('aria-expanded', 'false')
    await expect(navigation).toBeHidden()
    await menu.click()
    await expect(menu).toHaveAttribute('aria-expanded', 'true')
    await expect(navigation).toBeVisible()
    await expectNoHorizontalOverflow(page)
    const workbench = navigation.getByRole('link', { name: language === 'en' ? 'Workbench' : '工作台', exact: true })
    await workbench.focus()
    await workbench.press('Escape')
    await expect(menu).toHaveAttribute('aria-expanded', 'false')
    await expect(navigation).toBeHidden()
    await expect(menu).toBeFocused()

    await openBusinessPage(page, language === 'en' ? 'Controlled documents' : '受控文件')
    await expect(navigation).toBeHidden()
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(language === 'en' ? 'Controlled documents' : '受控文件')
    await expect(page.locator('.objects-section .object-contract-description')).toBeVisible()
    await expectNoHorizontalOverflow(page)
  }
})

// Force desktop geometry in both projects; retain the mobile project's input emulation.
test('桌面键盘折叠侧栏：图标导航、提示消除和独立滚动', async ({ page }, testInfo) => {
  test.setTimeout(60_000)
  await page.setViewportSize({ width: 1280, height: 900 })
  await loginAs(page)
  await setLanguage(page, 'zh-CN')
  await expectWorkbenchReady(page)
  const sidebar = page.locator('#business-navigation')
  const navigation = sidebar.getByRole('navigation', { name: '业务导航', exact: true })
  const toggle = sidebar.getByRole('button', { name: /^(收起侧栏|展开侧栏)$/ })
  const main = page.locator('#main-content')
  await expect(toggle).toHaveAccessibleName('收起侧栏')
  await expect(toggle).toHaveAttribute('aria-expanded', 'true')
  await expect.poll(() => sidebar.evaluate((element) => element.getBoundingClientRect().width)).toBeCloseTo(248, 0)
  const expandedMainWidth = await main.evaluate((element) => element.getBoundingClientRect().width)

  await toggle.focus()
  await toggle.press('Enter')
  await expect(toggle).toBeFocused()
  await expect(toggle).toHaveAccessibleName('展开侧栏')
  await expect(toggle).toHaveAttribute('aria-expanded', 'false')
  await expect.poll(() => sidebar.evaluate((element) => element.getBoundingClientRect().width)).toBeCloseTo(76, 0)
  await expect.poll(async () => (await main.evaluate((element) => element.getBoundingClientRect().width)) - expandedMainWidth).toBeCloseTo(172, 0)
  await expect(navigation.getByRole('link')).toHaveCount(19)
  for (const destination of businessPages) {
    const link = navigation.getByRole('link', { name: destination.zh, exact: true })
    await expect(link).toHaveAccessibleName(destination.zh)
    await expect(link).toHaveAttribute('href', `#${destination.path}`)
    await expect(link).toBeVisible()
    await expect(link.locator('svg')).toHaveCount(1)
    await expect(link.locator('svg')).toBeVisible()
    await expect(link.locator('svg')).toHaveAttribute('aria-hidden', 'true')
    await expect(link.locator('.navigation-label')).toBeHidden()
  }
  const workbench = navigation.getByRole('link', { name: '工作台', exact: true })
  const label = workbench.locator('.navigation-label')
  await expect(workbench).toHaveAttribute('aria-current', 'page')
  // The visible text is a fixed label, not an element with role="tooltip".
  await workbench.hover()
  await expect(label).toBeVisible()
  await expect(label).toHaveText('工作台')
  await expect(label).toHaveCSS('position', 'fixed')
  await expect(label).toBeInViewport()
  await page.keyboard.press('Escape')
  await expect(label).toBeHidden()
  await expect(toggle).toBeFocused()
  await page.mouse.move(1100, 120)
  await toggle.press('Tab')
  await expect(workbench).toBeFocused()
  await expect(label).toBeVisible()
  await workbench.press('Escape')
  await expect(label).toBeHidden()
  await expect(workbench).toBeFocused()
  const heading = page.getByRole('heading', { level: 1 })
  await heading.focus()
  await page.mouse.move(1100, 120)
  await workbench.hover()
  await expect(label).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(label).toBeHidden()
  await expect(heading).toBeFocused()
  await heading.evaluate((element) => element.blur())
  await page.mouse.move(1100, 120)
  await workbench.hover()
  await expect(label).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(label).toBeHidden()

  for (const path of ['/events', '/objects/ChangeControl', '/', '/system/outbox']) {
    const destination = businessPages.find((item) => item.path === path)!
    await openBusinessPage(page, destination.zh)
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(destination.zh)
    await expect(navigation.locator('a[aria-current="page"]')).toHaveCount(1)
    await expect(navigation.getByRole('link', { name: destination.zh, exact: true })).toHaveAttribute('aria-current', 'page')
    await expect(toggle).toHaveAttribute('aria-expanded', 'false')
  }
  await navigation.evaluate((element) => { element.scrollTop = 0 })
  const lastLink = navigation.getByRole('link', { name: '指令投递', exact: true })
  await lastLink.focus()
  await expect(lastLink).toBeInViewport()
  await expect(lastLink.locator('.navigation-label')).toBeVisible()
  await expect(lastLink.locator('.navigation-label')).toBeInViewport()
  await lastLink.press('Escape')
  await expect(lastLink.locator('.navigation-label')).toBeHidden()
  await heading.focus()
  await navigation.evaluate((element) => { element.scrollTop = 0 })
  const toolbarTop = await toggle.evaluate((element) => element.getBoundingClientRect().top)
  const documentScroll = await page.evaluate(() => window.scrollY)
  await navigation.evaluate((element) => { element.scrollTop = element.scrollHeight })
  await expect.poll(() => navigation.evaluate((element) => element.scrollTop)).toBeGreaterThan(0)
  await expect.poll(() => navigation.evaluate((element) => element.scrollHeight - element.clientHeight - element.scrollTop)).toBeLessThanOrEqual(1)
  await expect(navigation.getByRole('link', { name: '指令投递', exact: true })).toBeInViewport()
  await expect(toggle).toBeVisible()
  await expect(toggle).toBeInViewport()
  await expect.poll(() => toggle.evaluate((element) => element.getBoundingClientRect().top)).toBeCloseTo(toolbarTop, 0)
  expect(await page.evaluate(() => window.scrollY)).toBe(documentScroll)
  await expectNoHorizontalOverflow(page)
  await page.screenshot({ path: testInfo.outputPath('sidebar-collapsed-desktop.png') })
})

test('折叠侧栏切换语言与展开不丢草稿，刷新保留侧栏偏好和路由', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 900 })
  await loginAs(page)
  await setLanguage(page, 'zh-CN')
  const writes: string[] = []
  page.on('request', (request) => {
    if (!['GET', 'HEAD', 'OPTIONS'].includes(request.method())) {
      writes.push(`${request.method()} ${new URL(request.url()).pathname}`)
    }
  })
  await page.getByRole('button', { name: '收起侧栏', exact: true }).click()
  await expect(page.getByRole('button', { name: '展开侧栏', exact: true })).toHaveAttribute('aria-expanded', 'false')
  await openBusinessPage(page, '变更控制')
  const title = '折叠侧栏验收专用未提交标题'
  const section = page.locator('.objects-section')
  const drawer = await addRecord(section)
  await drawer.getByLabel('标题', { exact: true }).fill(title)
  await drawer.getByLabel('变更类型', { exact: true }).fill('PROCESS')
  await drawer.getByRole('button', { name: '保存草稿', exact: true }).click()
  await closeRecordDrawer(drawer)

  for (const language of ['en', 'zh-CN', 'en'] as const) {
    await setLanguage(page, language)
    const titleInput = section.getByLabel(language === 'en' ? 'Title' : '标题', { exact: true })
    const typeInput = section.getByLabel(language === 'en' ? 'Change type' : '变更类型', { exact: true })
    const expand = page.getByRole('button', { name: language === 'en' ? 'Expand sidebar' : '展开侧栏', exact: true })
    const collapse = page.getByRole('button', { name: language === 'en' ? 'Collapse sidebar' : '收起侧栏', exact: true })
    await expect(page).toHaveURL(/#\/objects\/ChangeControl$/)
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(language === 'en' ? 'Change control' : '变更控制')
    await expect(expand).toHaveAttribute('aria-expanded', 'false')
    let reopened = await addRecord(section)
    await expect(titleInput).toHaveValue(title)
    await expect(typeInput).toHaveValue('PROCESS')
    await closeRecordDrawer(reopened)
    await expand.click()
    await expect(collapse).toHaveAttribute('aria-expanded', 'true')
    reopened = await addRecord(section)
    await expect(titleInput).toHaveValue(title)
    await expect(typeInput).toHaveValue('PROCESS')
    await closeRecordDrawer(reopened)
    await collapse.click()
    await expect(expand).toHaveAttribute('aria-expanded', 'false')
    reopened = await addRecord(section)
    await expect(titleInput).toHaveValue(title)
    await expect(typeInput).toHaveValue('PROCESS')
    await closeRecordDrawer(reopened)
  }
  await expect.poll(() => page.evaluate(() => localStorage.getItem('qms.navigation.collapsed'))).toBe('true')
  // Navigation preference, locale, route and the explicitly saved local draft persist; no record is submitted.
  await page.reload()
  await expect(page.locator('html')).toHaveAttribute('lang', 'en')
  await expect(page.getByRole('combobox', { name: 'Language', exact: true })).toHaveValue('en')
  await expect(page).toHaveURL(/#\/objects\/ChangeControl$/)
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Change control')
  await expect(page.getByRole('button', { name: 'Expand sidebar', exact: true })).toHaveAttribute('aria-expanded', 'false')
  await expect.poll(() => page.locator('#business-navigation').evaluate((element) => element.getBoundingClientRect().width)).toBeCloseTo(76, 0)
  await expect(page.locator('#business-navigation').getByRole('link', { name: 'Change control', exact: true })).toHaveAttribute('aria-current', 'page')
  await expect(section.locator('dialog[open], .object-create')).toHaveCount(0)
  await expect(section.getByText('Saved draft', { exact: true })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Sign out', exact: true })).toBeVisible()
  const restored = await addRecord(section)
  await expect(restored.getByLabel('Title', { exact: true })).toHaveValue(title)
  await expect(restored.getByLabel('Change type', { exact: true })).toHaveValue('PROCESS')
  await closeRecordDrawer(restored)
  await expect.poll(() => page.evaluate(() => localStorage.getItem('qms.navigation.collapsed'))).toBe('true')
  await expectNoHorizontalOverflow(page)
  expect(writes, 'Sidebar, locale and reload interactions must not submit business writes').toEqual([])
})

test('折叠桌面切到393px：移动菜单文字完整且不改变桌面偏好', async ({ page }, testInfo) => {
  test.setTimeout(60_000)
  await page.setViewportSize({ width: 1280, height: 900 })
  await loginAs(page)
  await setLanguage(page, 'zh-CN')
  await page.getByRole('button', { name: '收起侧栏', exact: true }).click()
  const sidebar = page.locator('#business-navigation')
  await expect.poll(() => sidebar.evaluate((element) => element.getBoundingClientRect().width)).toBeCloseTo(76, 0)
  await expect.poll(() => page.evaluate(() => localStorage.getItem('qms.navigation.collapsed'))).toBe('true')
  await page.setViewportSize({ width: 393, height: 851 })

  for (const language of ['zh-CN', 'en'] as const) {
    await setLanguage(page, language)
    const menu = page.getByRole('button', { name: language === 'en' ? 'Menu' : '菜单', exact: true })
    const navigation = page.getByRole('navigation', { name: language === 'en' ? 'Business navigation' : '业务导航', exact: true })
    await expect(menu).toBeVisible()
    await expect(menu).toHaveAttribute('aria-expanded', 'false')
    await expect(sidebar).toBeHidden()
    await expect(navigation).toBeHidden()
    await expectNoHorizontalOverflow(page)
    await menu.click()
    await expect(menu).toHaveAttribute('aria-expanded', 'true')
    await expect(sidebar).toBeVisible()
    await expect(navigation).toBeVisible()
    await expect(sidebar.locator('.sidebar-toggle')).toBeHidden()
    await expect(navigation.getByRole('link')).toHaveCount(19)
    for (const destination of businessPages) {
      const name = language === 'en' ? destination.en : destination.zh
      const link = navigation.getByRole('link', { name, exact: true })
      await expect(link).toHaveAccessibleName(name)
      await expect(link.locator('.navigation-label')).toBeVisible()
      await expect(link.locator('.navigation-label')).toHaveText(name)
      await expect(link.locator('.navigation-label')).toHaveCSS('position', 'static')
    }
    await expectNoHorizontalOverflow(page)
    const workbench = navigation.getByRole('link', { name: language === 'en' ? 'Workbench' : '工作台', exact: true })
    await workbench.focus()
    await workbench.press('Escape')
    await expect(navigation).toBeHidden()
    await expect(menu).toHaveAttribute('aria-expanded', 'false')
    await expect(menu).toBeFocused()
    await expect.poll(() => page.evaluate(() => localStorage.getItem('qms.navigation.collapsed'))).toBe('true')
    await menu.click()
    const currentLink = navigation.locator('a[aria-current="page"]')
    await currentLink.focus()
    await currentLink.press('Enter')
    await expect(sidebar).toBeHidden()
    await expect(page.getByRole('heading', { level: 1 })).toBeFocused()
    await menu.click()
    await expect(navigation).toBeVisible()
    if (language === 'en') {
      await page.screenshot({ path: testInfo.outputPath('sidebar-mobile-expanded.png') })
    }
    const destination = language === 'en' ? 'Change control' : '变更控制'
    await openBusinessPage(page, destination)
    await expect(page).toHaveURL(/#\/objects\/ChangeControl$/)
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(destination)
    await expect(menu).toHaveAttribute('aria-expanded', 'false')
    await expect(sidebar).toBeHidden()
    await expectNoHorizontalOverflow(page)
    await expect.poll(() => page.evaluate(() => localStorage.getItem('qms.navigation.collapsed'))).toBe('true')
  }
  await page.setViewportSize({ width: 1280, height: 900 })
  await expect(page.getByRole('button', { name: 'Menu', exact: true })).toBeHidden()
  await expect(sidebar).toBeVisible()
  await expect(page.getByRole('button', { name: 'Expand sidebar', exact: true })).toHaveAttribute('aria-expanded', 'false')
  await expect.poll(() => sidebar.evaluate((element) => element.getBoundingClientRect().width)).toBeCloseTo(76, 0)
  await expect.poll(() => page.evaluate(() => localStorage.getItem('qms.navigation.collapsed'))).toBe('true')
  await expect(sidebar.getByRole('link', { name: 'Change control', exact: true })).toHaveAttribute('aria-current', 'page')
  await expect(sidebar.locator('.navigation-label:visible')).toHaveCount(0)
  await expectNoHorizontalOverflow(page)
})

test('双倍文字下顶部栏不遮挡侧栏，多行菜单提示不越过屏幕边缘', async ({ page }, testInfo) => {
  test.setTimeout(60_000)
  await page.setViewportSize({ width: 1280, height: 900 })
  await loginAs(page)
  await openBusinessPage(page, '变更控制')
  await page.locator('.objects-section').getByRole('button', { name: '新增记录', exact: true }).waitFor()
  await page.addStyleTag({ content: 'html { font-size: 32px !important; }' })
  const sidebar = page.locator('#business-navigation')
  const toggle = sidebar.locator('.sidebar-toggle')

  for (const width of [1280, 768]) {
    await page.setViewportSize({ width, height: 900 })
    for (const language of ['zh-CN', 'en'] as const) {
      await setLanguage(page, language)
      for (const collapsed of [false, true]) {
        if ((await toggle.getAttribute('aria-expanded') === 'false') !== collapsed) await toggle.click()
        await page.evaluate(() => window.scrollTo(0, 600))
        await expect.poll(() => page.evaluate(() => {
          const header = document.querySelector('.workbench-header')!.getBoundingClientRect()
          const sidebar = document.querySelector('#business-navigation')!.getBoundingClientRect()
          const toggle = document.querySelector('.sidebar-toggle')!
          const control = toggle.getBoundingClientRect()
          return sidebar.top >= header.bottom - 1 && sidebar.bottom <= innerHeight + 1 &&
            toggle.contains(document.elementFromPoint(control.x + control.width / 2, control.y + control.height / 2))
        })).toBe(true)
        await expectNoHorizontalOverflow(page)
        if (!collapsed) continue
        for (const name of language === 'en' ? ['Workbench', 'Command delivery'] : ['工作台', '指令投递']) {
          const link = sidebar.getByRole('link', { name, exact: true })
          await link.focus()
          const label = link.locator('.navigation-label')
          await expect(label).toBeVisible()
          await expect.poll(() => label.evaluate((element) => {
            const bounds = element.getBoundingClientRect()
            return bounds.top >= 7 && bounds.bottom <= innerHeight - 7
          })).toBe(true)
        }
      }
    }
  }
  await page.screenshot({ path: testInfo.outputPath('sidebar-double-text.png') })
})
