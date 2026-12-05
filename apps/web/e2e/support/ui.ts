import { expect, type Page } from '@playwright/test'
import { QA, type Credentials } from './api'

export async function loginAs(page: Page, credentials: Credentials = QA): Promise<void> {
  await page.goto('/')
  await page.getByLabel('邮箱', { exact: true }).fill(credentials.email)
  await page.getByLabel('密码', { exact: true }).fill(credentials.password)
  await page.getByRole('button', { name: '登录质量工作台' }).click()
  await expect(page.getByRole('button', { name: '退出登录' })).toBeVisible()
}

export async function openEvent(page: Page, title: string): Promise<void> {
  await page.getByRole('button', { name: title, exact: true }).click()
  await expect(page.getByRole('heading', { name: title, level: 2 })).toBeVisible()
}

export async function reloadAndOpen(page: Page, title: string): Promise<void> {
  await page.reload()
  await openEvent(page, title)
}
