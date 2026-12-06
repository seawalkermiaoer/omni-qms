import { expect, test } from '@playwright/test'
import {
  AGENT_TOKEN,
  QA,
  call,
  createObjectRecord,
  errorCode,
  getObjectRecord,
  isoOffsetDays,
  listAuditEntries,
  loginApi,
  must,
  uniqueRef,
} from './support/api'

/**
 * 最终方案第 8 节：保存策略按记录类别、产品、主体和适用法规版本化，多规则必须全部满足；
 * 法律保全或调查未结不得自动删除；到期处置必须审批并留痕，且不得删除证据本身。
 */

interface Evaluation {
  facts: Record<string, unknown>
  decision: {
    retain_until: string | null
    disposable: boolean
    blockers: Array<{ code: string; message: string }>
    applied_rules: Array<{ regulation_ref: string; version: number; retain_until: string }>
  }
  holds: Array<Record<string, unknown>>
  disposals: Array<Record<string, unknown>>
}

async function registerRule(token: string, category: string): Promise<void> {
  must(
    await call('POST', '/api/v1/retention/rules', {
      token,
      body: {
        record_category: category,
        regulation_ref: 'S3-50-51',
        version: 1,
        months_after_shelf_life: 6,
        dry_run: false,
      },
    }),
    201,
    `register retention rule for ${category}`,
  )
}

async function createRetentionRecord(
  token: string,
  category: string,
  shelfLifeEnd: string,
): Promise<string> {
  const record = await createObjectRecord(token, 'RiskItem', {
    title: `保存期限验收记录 ${category}`,
    category: 'QUALITY',
    severity: 'MEDIUM',
    record_category: category,
    product_ref: 'PROD-001',
    shelf_life_end: shelfLifeEnd,
  })
  return record.id
}

async function evaluateRecord(token: string, recordId: string): Promise<Evaluation> {
  return must(
    await call<Evaluation>('GET', `/api/v1/retention/objects/OBJECT_RECORD/${recordId}`, { token }),
    200,
    `evaluate retention of ${recordId}`,
  )
}

function blockerCodes(evaluation: Evaluation): string[] {
  return evaluation.decision.blockers.map((blocker) => blocker.code)
}

test.describe('保存期限、法律保全与处置审批', () => {
  test('保存期未届满时处置被拒绝，且事实取自记录本身', async () => {
    const qa = await loginApi(QA)
    const category = uniqueRef('INCOMING_INSPECTION')
    await registerRule(qa.token, category)

    const recordId = await createRetentionRecord(qa.token, category, isoOffsetDays(3650))

    const evaluation = await evaluateRecord(qa.token, recordId)
    expect(evaluation.facts.record_category).toBe(category)
    expect(evaluation.decision.disposable).toBe(false)
    expect(blockerCodes(evaluation)).toEqual(['RETENTION_NOT_ELAPSED'])

    // 调用方不能通过请求体缩短保存期。
    const blocked = await call('POST', '/api/v1/retention/disposals', {
      token: qa.token,
      body: {
        object_type: 'OBJECT_RECORD',
        object_id: recordId,
        reason: '试图提前处置',
        record_category: 'NO_SUCH_CATEGORY',
        shelf_life_end: isoOffsetDays(-3650),
        dry_run: false,
      },
    })
    expect(blocked.status).toBe(409)
    expect(errorCode(blocked.body)).toBe('RETENTION_DISPOSAL_BLOCKED')
  })

  test('法律保全阻断处置；解除后人工批准处置并留痕，记录与证据不被删除', async () => {
    const qa = await loginApi(QA)
    const category = uniqueRef('RECALL_RECORD')
    await registerRule(qa.token, category)

    const recordId = await createRetentionRecord(qa.token, category, isoOffsetDays(-3650))

    const elapsed = await evaluateRecord(qa.token, recordId)
    expect(elapsed.decision.disposable).toBe(true)
    expect(elapsed.decision.blockers).toEqual([])

    const hold = must(
      await call<{ id: string }>('POST', '/api/v1/retention/holds', {
        token: qa.token,
        body: {
          object_type: 'OBJECT_RECORD',
          object_id: recordId,
          hold_kind: 'LEGAL_HOLD',
          reason: '监管调查未结',
          dry_run: false,
        },
      }),
      201,
      'place legal hold',
    )

    const held = await evaluateRecord(qa.token, recordId)
    expect(held.decision.disposable).toBe(false)
    expect(blockerCodes(held)).toEqual(['RETENTION_LEGAL_HOLD'])
    expect(held.holds).toHaveLength(1)

    const refused = await call('POST', '/api/v1/retention/disposals', {
      token: qa.token,
      body: {
        object_type: 'OBJECT_RECORD',
        object_id: recordId,
        reason: '保全期间处置',
        dry_run: false,
      },
    })
    expect(refused.status).toBe(409)
    expect(errorCode(refused.body)).toBe('RETENTION_DISPOSAL_BLOCKED')

    must(
      await call('POST', `/api/v1/retention/holds/${hold.id}/release`, {
        token: qa.token,
        body: { reason: '调查结案，解除保全', dry_run: false },
      }),
      200,
      'release legal hold',
    )

    const approved = must(
      await call<{ retain_until: string; applied_rules: Array<{ regulation_ref: string }> }>(
        'POST',
        '/api/v1/retention/disposals',
        {
          token: qa.token,
          body: {
            object_type: 'OBJECT_RECORD',
            object_id: recordId,
            reason: '保存期届满，批准处置',
            dry_run: false,
          },
        },
      ),
      201,
      'approve disposal',
    )
    expect(approved.applied_rules[0]?.regulation_ref).toBe('S3-50-51')

    // 处置只是审批留痕，记录本身仍然存在。
    const record = await getObjectRecord(qa.token, 'RiskItem', recordId)
    expect(record.id).toBe(recordId)

    const audit = await listAuditEntries(qa.token)
    const entry = audit.find(
      (item) =>
        item.action === 'RETENTION_DISPOSAL_APPROVED' &&
        String((item.payload as Record<string, unknown>)?.object_id) === recordId,
    )
    expect(entry, '处置审批必须留痕').toBeTruthy()
    expect(entry?.actor_kind).toBe('HUMAN')
  })

  test('Agent 与源系统身份永远不能配置保存策略或批准处置', async () => {
    const qa = await loginApi(QA)
    const category = uniqueRef('BATCH_RECORD')
    const recordId = await createRetentionRecord(qa.token, category, isoOffsetDays(-3650))

    const configured = await call('POST', '/api/v1/retention/rules', {
      token: AGENT_TOKEN,
      body: {
        record_category: category,
        regulation_ref: 'P1-162',
        version: 1,
        minimum_years: 1,
        dry_run: false,
      },
    })
    expect(configured.status).toBe(403)
    expect(errorCode(configured.body)).toBe('AGENT_G3_REJECTED')

    const approved = await call('POST', '/api/v1/retention/disposals', {
      token: AGENT_TOKEN,
      body: {
        object_type: 'OBJECT_RECORD',
        object_id: recordId,
        reason: 'Agent 批准处置',
        dry_run: false,
      },
    })
    expect(approved.status).toBe(403)
    expect(errorCode(approved.body)).toBe('AGENT_G3_REJECTED')

    const audit = await listAuditEntries(qa.token)
    expect(
      audit.some((item) => item.action === 'SECURITY_AGENT_G3_REJECTED'),
      '高风险拒绝必须安全审计',
    ).toBe(true)
  })
})
