import { expect, test } from '@playwright/test'
import { AGENT_TOKEN, QA, call, errorCode, loginApi, must, uniqueRef } from './support/api'

/**
 * 方案 7.7 与第 8 节：召回的法定时钟由系统提醒和取证，
 * 不得默认免公告，延期必须有监管同意，智能体不得记录法定里程碑。
 */

function hoursAgo(hours: number): string {
  return new Date(Date.now() - hours * 3_600_000).toISOString()
}

function daysAgo(days: number): string {
  return new Date(Date.now() - days * 86_400_000).toISOString()
}

function daysFromNow(days: number): string {
  return new Date(Date.now() + days * 86_400_000).toISOString()
}

interface ClockAssessment {
  level: string
  public_notice_required: boolean
  findings: Array<{ code: string; overdue: boolean }>
}

function assessment(body: unknown): ClockAssessment {
  return (body as { clock_assessment: ClockAssessment }).clock_assessment
}

function codes(body: unknown): string[] {
  return assessment(body).findings.map((finding) => finding.code)
}

async function createRecall(token: string, level: string, startedAt: string): Promise<string> {
  const created = must(
    await call('POST', '/api/v1/recalls', {
      token,
      body: {
        recall_level: level,
        scope: uniqueRef('LOT-2026 召回'),
        started_at: startedAt,
        dry_run: false,
      },
    }),
    201,
    'create recall',
  )
  return String(created.id)
}

async function recordStatutory(
  token: string,
  recallId: string,
  body: Record<string, unknown>,
): Promise<unknown> {
  return must(
    await call('POST', `/api/v1/recalls/${recallId}/statutory`, {
      token,
      body: { ...body, dry_run: false },
    }),
    200,
    'record statutory milestones',
  )
}

test.describe('召回法定时钟', () => {
  test('启动、延期、总结报告与进展报告的时钟按级别计算', async () => {
    const qa = await loginApi(QA)
    const recallId = await createRecall(qa.token, 'LEVEL_1', new Date().toISOString())

    // 一级：自知悉风险起 24 小时内完成启动规定事项
    const late = await recordStatutory(qa.token, recallId, { risk_known_at: hoursAgo(72) })
    expect(codes(late)).toContain('START_OVERDUE')
    expect(assessment(late).level).toBe('LEVEL_1')

    // 延期必须有监管同意
    const unapproved = await recordStatutory(qa.token, recallId, {
      plan_reported_at: daysAgo(40),
      completed_at: daysAgo(1),
      extension_until: daysFromNow(10),
    })
    expect(codes(unapproved)).toContain('EXTENSION_NOT_APPROVED')
    expect(codes(unapproved)).toContain('COMPLETION_OVERDUE')

    const approved = await recordStatutory(qa.token, recallId, {
      extension_regulator_ref: 'REG-2026-0001',
    })
    expect(codes(approved)).not.toContain('EXTENSION_NOT_APPROVED')
    expect(codes(approved)).not.toContain('COMPLETION_OVERDUE')

    // 完成召回后 5 日内提交总结报告
    const summaryOverdue = await recordStatutory(qa.token, recallId, {
      completed_at: daysAgo(20),
    })
    expect(codes(summaryOverdue)).toContain('SUMMARY_REPORT_OVERDUE')

    const summaryFiled = await recordStatutory(qa.token, recallId, {
      summary_reported_at: daysAgo(19),
    })
    expect(codes(summaryFiled)).not.toContain('SUMMARY_REPORT_OVERDUE')
  })

  test('公告例外必须两项事实齐备，且通知失败即失效', async () => {
    const qa = await loginApi(QA)
    const recallId = await createRecall(qa.token, 'LEVEL_2', new Date().toISOString())

    const listed = must(
      await call<{ items: Array<Record<string, unknown>> }>('GET', '/api/v1/recalls', {
        token: qa.token,
      }),
      200,
      'list recalls',
    )
    const fresh = listed.items.find((item) => String(item.id) === recallId)
    expect(fresh, 'the new recall is listed').toBeDefined()
    // 不得默认免公告
    expect(assessment(fresh).public_notice_required).toBe(true)

    const exempt = await recordStatutory(qa.token, recallId, {
      sold_to_consumers: false,
      notification_sufficient: true,
    })
    expect(assessment(exempt).public_notice_required).toBe(false)

    const failed = await recordStatutory(qa.token, recallId, {
      notification_failed_at: new Date().toISOString(),
    })
    expect(codes(failed)).toContain('NOTIFICATION_FAILED')
    expect(assessment(failed).public_notice_required).toBe(true)
  })

  test('一级召回不得免进展报告，智能体不得记录法定里程碑', async () => {
    const qa = await loginApi(QA)
    const recallId = await createRecall(qa.token, 'LEVEL_1', new Date().toISOString())

    const exempt = await recordStatutory(qa.token, recallId, { progress_report_exempt: true })
    expect(codes(exempt)).toContain('PROGRESS_EXEMPTION_NOT_ALLOWED')

    const agent = await call('POST', `/api/v1/recalls/${recallId}/statutory`, {
      token: AGENT_TOKEN,
      body: { completed_at: new Date().toISOString(), dry_run: false },
    })
    expect(agent.status).toBe(403)
    expect(errorCode(agent.body)).toBe('AGENT_G3_REJECTED')
  })
})
