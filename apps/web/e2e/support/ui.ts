import { expect, type Locator, type Page } from '@playwright/test'
import { QA, type Credentials } from './api'

export async function loginAs(page: Page, credentials: Credentials = QA): Promise<void> {
  await page.goto('/')
  const logout = page.getByRole('button', { name: /^(退出登录|Sign out)$/ })
  await expect(page.getByLabel(/^(邮箱|Email)$/, { exact: true }).or(logout)).toBeVisible()
  if (await logout.isVisible()) await logoutFromWorkbench(page)
  await page.getByRole('combobox', { name: /^(语言|Language)$/, exact: true }).selectOption('zh-CN')
  await page.getByLabel('企业名称', { exact: true }).fill(credentials.company_name)
  await page.getByLabel('邮箱', { exact: true }).fill(credentials.email)
  await page.getByLabel('密码', { exact: true }).fill(credentials.password)
  await page.getByRole('button', { name: '登录质量工作台' }).click()
  await expect(page.getByRole('button', { name: '退出登录' })).toBeVisible()
}

export async function logoutFromWorkbench(page: Page): Promise<void> {
  const response = page.waitForResponse(response => response.url().endsWith('/api/v1/auth/logout'))
  await page.getByRole('button', { name: /^(退出登录|Sign out)$/, exact: true }).click()
  expect((await response).status()).toBe(200)
  await expect(page.getByLabel(/^(邮箱|Email)$/, { exact: true })).toBeVisible()
}

/** Use the real business menu on desktop and in the mobile drawer. */
export async function openBusinessPage(page: Page, name: string | RegExp): Promise<void> {
  const toggle = page.getByRole('button', { name: /^(菜单|Menu)$/ })
  if (await toggle.isVisible() && await toggle.getAttribute('aria-expanded') !== 'true') {
    await toggle.click()
  }
  const link = page.getByRole('navigation', { name: /^(业务导航|Business navigation)$/ })
    .getByRole('link', { name, exact: true })
  const href = await link.getAttribute('href')
  await link.click()
  await expect.poll(() => new URL(page.url()).hash).toBe(href)
  if (await toggle.isVisible()) await expect(toggle).toHaveAttribute('aria-expanded', 'false')
}

export async function openEvent(page: Page, title: string): Promise<void> {
  const route = new URL(page.url()).hash
  if (route !== '' && route !== '#/' && route !== '#/events') {
    await openBusinessPage(page, /^(质量事件|Quality events)$/)
  }
  await page.locator('.event-list').getByRole('button', { name: title, exact: true }).click()
  await expect(page.locator('.event-workbench').getByRole('heading', { name: title, level: 2, exact: true })).toBeVisible()
}

/** Open a real create drawer rather than interacting with hidden/absent fields. */
export async function addRecord(section: Locator): Promise<Locator> {
  await section.getByRole('button', { name: /^(新增记录|Add record)$/, exact: true }).click()
  const drawer = section.locator('dialog.record-drawer[open]')
  await expect(drawer).toHaveCount(1)
  await expect(drawer).toBeVisible()
  await expect.poll(() => drawer.evaluate((element) => element.matches(':modal'))).toBe(true)
  return drawer
}

/** Explicitly discard transient edits only when the native drawer requests confirmation. */
export async function closeRecordDrawer(drawer: Locator): Promise<void> {
  await drawer.getByRole('button', { name: /^(关闭抽屉|Close drawer)$/, exact: true }).click()
  const confirmation = drawer.locator('.drawer-close-confirm')
  if (await confirmation.isVisible()) {
    await confirmation.getByRole('button', { name: /^(放弃修改并关闭|Discard changes and close)$/, exact: true }).click()
  }
  await expect(drawer).toHaveCount(0)
}

/** The parent event remains open while containment and CAPA use nested drawers. */
export function eventRecordDrawer(page: Page): Locator {
  return page.locator('.workbench-page > dialog.record-drawer[open]')
    .filter({ has: page.locator('.event-workbench, .containment-form') })
}

/** Prefer the linked list inside the active event; the global sibling is inert. */
export async function activeCapaSection(page: Page): Promise<Locator> {
  const eventDrawer = eventRecordDrawer(page)
  const section = await eventDrawer.count() > 0
    ? eventDrawer.locator('.capa-section') : page.locator('.capa-section')
  await expect(section).toHaveCount(1)
  await expect(section).toBeVisible()
  return section
}

/** Open the real nested native dialog without closing its event or bypassing inertness. */
export async function openCapaPlan(page: Page): Promise<Locator> {
  const section = await activeCapaSection(page)
  const drawer = await addRecord(section)
  const eventDrawer = eventRecordDrawer(page)
  if (await eventDrawer.count() > 0) {
    await expect(eventDrawer).toBeVisible()
    await expect.poll(() => eventDrawer.evaluate((element) => element.matches(':modal'))).toBe(true)
    await expect(eventDrawer.locator('dialog.record-drawer[open]')).toHaveCount(1)
  }
  return drawer
}

export async function reloadAndOpen(page: Page, title: string): Promise<void> {
  await page.reload()
  await openEvent(page, title)
}
