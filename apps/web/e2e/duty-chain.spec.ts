import { expect, test } from '@playwright/test'
import {
  AGENT_TOKEN,
  SOURCE_B_TOKEN,
  call,
  createEventFromSource,
  createSourceRecord,
  errorCode,
  uniqueRef,
} from './support/api'
import { loginAs, openEvent } from './support/ui'

const DUTY_RULES = [
  'RULE_DUTY_MISSED',
  'RULE_DUTY_LATE',
  'RULE_DUTY_PROXY_SIGNED',
  'RULE_DUTY_ISSUE_OPEN',
] as const

test('日周月履职链：OA 真实履职事实暴露漏做、迟做、代签与未关闭问题', async ({ page }) => {
  const run = uniqueRef('E2E 履职')

  const gaps = [
    {
      rule: 'RULE_DUTY_MISSED',
      title: `${run} 每日检查漏做`,
      payload: { duty_type: 'DAILY_CHECK', duty_status: 'MISSED' },
    },
    {
      rule: 'RULE_DUTY_LATE',
      title: `${run} 每周排查迟做`,
      payload: {
        duty_type: 'WEEKLY_INSPECTION',
        duty_status: 'COMPLETED',
        due_at: '2026-12-01T08:00:00Z',
        performed_at: '2026-12-02T09:15:00Z',
      },
    },
    {
      rule: 'RULE_DUTY_PROXY_SIGNED',
      title: `${run} 月度调度代签`,
      payload: {
        duty_type: 'MONTHLY_DISPATCH',
        duty_status: 'COMPLETED',
        performed_by: 'EMP-100',
        signed_by: 'EMP-200',
      },
    },
    {
      rule: 'RULE_DUTY_ISSUE_OPEN',
      title: `${run} 整改问题未关闭`,
      payload: { duty_type: 'DAILY_CHECK', duty_status: 'COMPLETED', issue_status: 'OPEN' },
    },
  ]

  for (const gap of gaps) {
    const fact = await createSourceRecord(
      {
        sourceSystem: 'OA',
        sourceRecordId: uniqueRef('OA-DUTY'),
        occurredAt: new Date().toISOString(),
        unit: 'duty_record',
        payload: gap.payload,
      },
      SOURCE_B_TOKEN,
    )
    const event = await createEventFromSource({
      sourceRecordId: String(fact.id),
      title: gap.title,
      description: 'OA 履职事实触发确定性规则',
      ruleId: gap.rule,
      token: SOURCE_B_TOKEN,
    })
    expect(event.rule_id).toBe(gap.rule)
    expect(event.rule_matched).toBe(true)
    expect(event.origin).toBe('DETERMINISTIC_RULE')
  }

  await loginAs(page)
  for (const gap of gaps) {
    await expect(page.getByRole('button', { name: gap.title, exact: true })).toBeVisible()
  }
  await openEvent(page, gaps[0]?.title ?? '')
})

test('日周月履职链：合规履职不产生问题，智能体不得写入履职结论', async ({ page }) => {
  const run = uniqueRef('E2E 合规履职')

  const compliant = await createSourceRecord(
    {
      sourceSystem: 'OA',
      sourceRecordId: uniqueRef('OA-DUTY-OK'),
      occurredAt: new Date().toISOString(),
      unit: 'duty_record',
      payload: {
        duty_type: 'DAILY_CHECK',
        duty_status: 'COMPLETED',
        performed_by: 'EMP-100',
        signed_by: 'EMP-100',
        due_at: '2026-12-01T08:00:00Z',
        performed_at: '2026-12-01T07:30:00Z',
        issue_status: 'CLOSED',
      },
    },
    SOURCE_B_TOKEN,
  )

  for (const rule of DUTY_RULES) {
    const refused = await call('POST', '/api/v1/events/from-source', {
      token: SOURCE_B_TOKEN,
      body: {
        source_record_id: String(compliant.id),
        rule_id: rule,
        severity: 'MAJOR',
        title: `${run} ${rule}`,
        description: '合规履职不得产生问题',
        dry_run: false,
      },
    })
    expect(refused.status).toBe(422)
    expect(errorCode(refused.body)).toBe('RULE_NOT_MATCHED')
  }

  const missed = await createSourceRecord(
    {
      sourceSystem: 'OA',
      sourceRecordId: uniqueRef('OA-DUTY-AGENT'),
      occurredAt: new Date().toISOString(),
      unit: 'duty_record',
      payload: { duty_type: 'DAILY_CHECK', duty_status: 'MISSED' },
    },
    SOURCE_B_TOKEN,
  )

  const agentAttempt = await call('POST', '/api/v1/events/from-source', {
    token: AGENT_TOKEN,
    body: {
      source_record_id: String(missed.id),
      rule_id: 'RULE_DUTY_MISSED',
      severity: 'MAJOR',
      title: `${run} 智能体写入的履职结论`,
      description: '智能体只能汇总证据',
      dry_run: false,
    },
  })
  expect(agentAttempt.status).toBe(403)

  await loginAs(page)
  await expect(page.getByRole('button', { name: `${run} 智能体写入的履职结论`, exact: true })).toHaveCount(0)
})
