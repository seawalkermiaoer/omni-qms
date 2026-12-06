import { expect, type Page } from '@playwright/test'
import { QA, type Credentials } from './api'

export async function loginAs(page: Page, credentials: Credentials = QA): Promise<void> {
  await page.goto('/')
  await page.getByLabel('邮箱', { exact: true }).fill(credentials.email)
  await page.getByLabel('密码', { exact: true }).fill(credentials.password)
  await page.getByRole('button', { name: '登录质量工作台' }).click()
  await expect(page.getByRole('button', { name: '退出登录' })).toBeVisible()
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
  await page.getByRole('button', { name: title, exact: true }).click()
  await expect(page.getByRole('heading', { name: title, level: 2 })).toBeVisible()
}

export async function reloadAndOpen(page: Page, title: string): Promise<void> {
  await page.reload()
  await openEvent(page, title)
}
