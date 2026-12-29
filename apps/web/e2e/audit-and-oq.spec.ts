import { expect, test } from '@playwright/test'
import { QA, call, loginApi, must } from './support/api'
import { loginAs, openBusinessPage } from './support/ui'

test('审计哈希链验真与 Auto-OQ 报告在界面可见，且声明其证据边界', async ({ page }) => {
  const qa = await loginApi(QA)

  const verify = await call('GET', '/api/v1/audit/verify', { token: qa.token })
  const verifyBody = must(verify, 200, 'audit verify')
  expect(verifyBody.valid).toBe(true)
  expect(Number(verifyBody.checked)).toBeGreaterThan(0)
  expect(typeof verifyBody.limitation).toBe('string')

  const autoOq = await call<{
    checks: Array<Record<string, unknown>>
    disclaimer: string
    golden_loop: Array<Record<string, unknown>>
  }>('GET', '/api/v1/auto-oq/run', { token: qa.token })
  const report = must(autoOq, 200, 'auto-oq')
  expect(report.checks.length).toBeGreaterThan(0)
  expect(report.disclaimer).toContain('Auto-OQ')

  await loginAs(page)
  await openBusinessPage(page, '审计验真')

  await page.getByRole('button', { name: 'SM3 哈希链一键验真' }).click()
  await expect(page.getByText('哈希链完整')).toBeVisible()
  await expect(page.locator('.audit-limitation')).toContainText(String(verifyBody.limitation))

  await openBusinessPage(page, '验证报告')
  await page.getByRole('button', { name: '运行 Auto-OQ 验证报告' }).click()
  await expect(page.locator('.auto-oq-disclaimer')).toContainText('Auto-OQ')
  await expect(page.locator('.auto-oq-cases li')).toHaveCount(report.checks.length)
  await expect(page.locator('.auto-oq-golden-loop li')).toHaveCount(report.golden_loop.length)
  await expect(page.locator('.auto-oq-golden-note')).toContainText('does not substitute')
})

test('技术黄金闭环 A—F 全部报告证据，且声明不替代客户真实数据验收', async () => {
  const qa = await loginApi(QA)

  const autoOq = await call<{
    golden_loop: Array<{
      step: string
      name: string
      self_test: string
      measurements: Record<string, unknown>
      result: string
    }>
    golden_loop_passed: number
    golden_loop_total: number
    golden_loop_note: string
    substitutes_for_customer_acceptance: boolean
  }>('GET', '/api/v1/auto-oq/run', { token: qa.token })
  const report = must(autoOq, 200, 'auto-oq golden loop')

  expect(report.golden_loop.map((step) => step.step)).toEqual(['A', 'B', 'C', 'D', 'E', 'F'])
  for (const step of report.golden_loop) {
    expect(step.name.length).toBeGreaterThan(0)
    expect(step.self_test.length).toBeGreaterThan(0)
    expect(Object.keys(step.measurements).length).toBeGreaterThan(0)
    expect(step.result, `step ${step.step}: ${JSON.stringify(step.measurements)}`).toBe('PASS')
  }
  expect(report.golden_loop_total).toBe(6)
  expect(report.golden_loop_passed).toBe(6)

  // 技术证据不能替代第五道上线签认门。
  expect(report.substitutes_for_customer_acceptance).toBe(false)
  expect(report.golden_loop_note.toLowerCase()).toContain('does not substitute')
  expect(report.golden_loop_note.toLowerCase()).toContain('section 9')
})
