import { expect, test, type Page } from '@playwright/test'
import { loginAs, openBusinessPage } from './support/ui'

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
  'zh-CN': ['工作台', '质量业务', '文件与人员', '质量保证', '供应链与追溯', '系统与集成'],
  en: ['Workbench', 'Quality operations', 'Documents & people', 'Quality assurance', 'Supply chain & traceability', 'System & integrations'],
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
  // A fresh acceptance database may have no events; do not fabricate facts.
  await expect(page.locator('.event-workbench').or(
    page.getByText(/^(暂无质量事件|No quality events)$/),
  )).toBeVisible()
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
            name: language === 'en' ? `Record list: ${label}` : `${label}列表`, exact: true,
          })).toBeAttached()
          await expect(section.getByText(/^(正在加载记录…|Loading records…|正在加载记录详情…|Loading record details…)$/)).toHaveCount(0)
          await expect(section.getByRole('alert')).toHaveCount(0)
          await expect(section.locator('.object-types')).toHaveCount(0)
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
        }
        await expectNoHorizontalOverflow(page)
      })
    }
    expect(writes, 'Menu navigation must not create business records or run verification').toEqual([])
  })
}

test('14 类对象均可直达：质量事件和召回记录也绑定到指定契约', async ({ page }) => {
  await loginAs(page)
  // The other twelve object types are covered through the business menu above.
  for (const [type, label] of [['QualityEvent', '质量事件'], ['RecallCase', '召回管理']] as const) {
    await page.goto(`/#/objects/${type}`)
    await expect(page.getByRole('heading', { level: 1 })).toHaveText(label)
    const section = page.locator('.objects-section')
    await expect(section.getByRole('heading', { level: 2 })).toHaveText(label)
    await expect(section.getByRole('navigation', { name: `${label}列表`, exact: true })).toBeAttached()
    await expect(section.locator('.object-types')).toHaveCount(0)
  }
})

test('切换语言保留未提交对象输入，刷新后保留语言与直达路由', async ({ page }) => {
  await loginAs(page)
  await openBusinessPage(page, '变更控制')
  const title = '仅用于验证输入保留的未提交标题'
  await page.getByLabel('标题', { exact: true }).fill(title)
  await page.getByLabel('变更类型', { exact: true }).fill('PROCESS')

  const writes: string[] = []
  page.on('request', (request) => {
    if (!['GET', 'HEAD', 'OPTIONS'].includes(request.method())) writes.push(request.url())
  })
  await setLanguage(page, 'en')
  await expect(page).toHaveURL(/#\/objects\/ChangeControl$/)
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Change control')
  await expect(page.getByLabel('Title', { exact: true })).toHaveValue(title)
  await expect(page.getByLabel('Change type', { exact: true })).toHaveValue('PROCESS')
  await expect(page.getByRole('button', { name: 'Create record', exact: true })).toBeVisible()
  await expect(page).toHaveTitle('OMNI-QMS Quality Workbench')

  await setLanguage(page, 'zh-CN')
  await expect(page.getByLabel('标题', { exact: true })).toHaveValue(title)
  await expect(page.getByLabel('变更类型', { exact: true })).toHaveValue('PROCESS')
  await setLanguage(page, 'en')
  await page.reload()
  await expect(page.locator('html')).toHaveAttribute('lang', 'en')
  await expect(page.getByRole('combobox', { name: 'Language', exact: true })).toHaveValue('en')
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Change control')
  await expect(page).toHaveURL(/#\/objects\/ChangeControl$/)
  await expect(page.getByLabel('Title', { exact: true })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Sign out', exact: true })).toBeVisible()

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
