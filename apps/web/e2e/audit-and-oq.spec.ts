import { expect, test } from '@playwright/test'
import { QA, call, loginApi, must } from './support/api'
import { loginAs } from './support/ui'

test('审计哈希链验真与 Auto-OQ 报告在界面可见，且声明其证据边界', async ({ page }) => {
  const qa = await loginApi(QA)

  const verify = await call('GET', '/api/v1/audit/verify', { token: qa.token })
  const verifyBody = must(verify, 200, 'audit verify')
  expect(verifyBody.valid).toBe(true)
  expect(Number(verifyBody.checked)).toBeGreaterThan(0)
  expect(typeof verifyBody.limitation).toBe('string')

  const autoOq = await call<{ checks: Array<Record<string, unknown>>; disclaimer: string }>(
    'GET',
    '/api/v1/auto-oq/run',
    { token: qa.token },
  )
  const report = must(autoOq, 200, 'auto-oq')
  expect(report.checks.length).toBeGreaterThan(0)
  expect(report.disclaimer).toContain('Auto-OQ')

  await loginAs(page)

  await page.getByRole('button', { name: 'SM3 哈希链一键验真' }).click()
  await expect(page.getByText('哈希链完整')).toBeVisible()
  await expect(page.locator('.audit-limitation')).toContainText(String(verifyBody.limitation))

  await page.getByRole('button', { name: '运行 Auto-OQ 验证报告' }).click()
  await expect(page.locator('.auto-oq-disclaimer')).toContainText('Auto-OQ')
  await expect(page.locator('.auto-oq-cases li')).toHaveCount(report.checks.length)
})
