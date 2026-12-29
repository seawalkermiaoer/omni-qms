import { expect, test } from '@playwright/test'
import {
  AGENT_TOKEN,
  DIRECTOR,
  OPERATOR,
  QA,
  SOURCE_TOKEN,
  call,
  errorCode,
  listAuditEntries,
  loginApi,
  must,
  uniqueRef,
  type Session,
} from './support/api'

/**
 * 最终方案第 7.8 节：委托生产双方责任。
 * 主体权限隔离、双方各自确认与各自留存；合同／相关变更后 10 个工作日内向各自所在地县级监管
 * 报告的任务与凭证可追溯；委托方承担召回，合同不能转移法定责任；113 号令当前标签义务
 * 不能等 100 号令生效后才履行。
 */

interface Agreement {
  id: string
  status: string
  contractual_recall_party: string | null
  recall_responsible_party: string
  contractual_recall_claim_honoured: boolean
  both_parties_confirmed: boolean
  label_duty_basis: string | null
  parties_without_report_obligation: string[]
  confirmations: Array<{ party_role: string; retained_copy_ref: string; actor_id: string }>
  evidence: Array<{ party_role: string; evidence_kind: string; duty_basis: string | null }>
  report_obligations: Array<{
    id: string
    party_role: string
    regulator_ref: string
    due_at: string
    status: string
    report_ref: string | null
  }>
}

interface Obligation {
  id: string
  party_role: string
  regulator_ref: string
  due_at: string
  working_days: number
  status: string
  report_ref: string | null
}

function agreementBody(reference: string, principal: Session, contractor: Session): unknown {
  return {
    agreement_ref: reference,
    product_ref: 'PROD-CM-1',
    quality_agreement_ref: 'QA-2026-0001',
    contracted_at: '2026-11-20T08:00:00Z',
    principal: { party_ref: 'ENT-PRINCIPAL-A', actor_id: principal.actorId },
    contractor: { party_ref: 'ENT-CONTRACTOR-B', actor_id: contractor.actorId },
    dry_run: false,
  }
}

async function createAgreement(
  token: string,
  principal: Session,
  contractor: Session,
): Promise<Agreement> {
  return must(
    await call<Agreement>('POST', '/api/v1/contract-manufacturing/agreements', {
      token,
      body: agreementBody(uniqueRef('CM'), principal, contractor),
    }),
    201,
    'register contract manufacturing agreement',
  )
}

async function detail(token: string, id: string): Promise<Agreement> {
  return must(
    await call<Agreement>('GET', `/api/v1/contract-manufacturing/agreements/${id}`, { token }),
    200,
    `read agreement ${id}`,
  )
}

test.describe('委托生产双方责任', () => {
  test('主体权限隔离：Agent、源系统与无闸门人员不能绑定主体，委托方不能代受托方确认', async () => {
    const director = await loginApi(DIRECTOR)
    const qa = await loginApi(QA)
    const operator = await loginApi(OPERATOR)
    const body = agreementBody(uniqueRef('CM'), director, qa)

    const byAgent = await call('POST', '/api/v1/contract-manufacturing/agreements', {
      token: AGENT_TOKEN,
      body,
    })
    expect(byAgent.status).toBe(403)
    expect(errorCode(byAgent.body)).toBe('AGENT_G3_REJECTED')

    const bySource = await call('POST', '/api/v1/contract-manufacturing/agreements', {
      token: SOURCE_TOKEN,
      body,
    })
    expect(bySource.status).toBe(403)
    expect(errorCode(bySource.body)).toBe('SYSTEM_NOT_PERMITTED')

    const byOperator = await call('POST', '/api/v1/contract-manufacturing/agreements', {
      token: operator.token,
      body,
    })
    expect(byOperator.status).toBe(403)
    expect(errorCode(byOperator.body)).toBe('INSUFFICIENT_GATE')

    const agreement = await createAgreement(director.token, director, qa)

    // 委托方只能以自己的角色确认，不能替受托方确认。
    const wrongRole = await call(
      'POST',
      `/api/v1/contract-manufacturing/agreements/${agreement.id}/confirmations`,
      {
        token: director.token,
        body: { party_role: 'CONTRACTOR', retained_copy_ref: 'COPY-B', dry_run: false },
      },
    )
    expect(wrongRole.status).toBe(403)
    expect(errorCode(wrongRole.body)).toBe('PARTY_ROLE_NOT_BOUND')

    const audit = await listAuditEntries(director.token)
    expect(
      audit.some((item) => item.action === 'SECURITY_AGENT_G3_REJECTED'),
      '高风险拒绝必须安全审计',
    ).toBe(true)
  })

  test('双方各自确认并各自留存；合同条款不能转移法定召回责任', async () => {
    const director = await loginApi(DIRECTOR)
    const qa = await loginApi(QA)
    const reference = uniqueRef('CM')
    const created = must(
      await call<Agreement>('POST', '/api/v1/contract-manufacturing/agreements', {
        token: director.token,
        body: {
          ...(agreementBody(reference, director, qa) as Record<string, unknown>),
          contractual_recall_party: 'CONTRACTOR',
        },
      }),
      201,
      'register agreement with a contractual recall clause',
    )
    expect(created.recall_responsible_party).toBe('PRINCIPAL')
    expect(created.contractual_recall_claim_honoured).toBe(false)

    must(
      await call(
        'POST',
        `/api/v1/contract-manufacturing/agreements/${created.id}/confirmations`,
        {
          token: director.token,
          body: { party_role: 'PRINCIPAL', retained_copy_ref: 'COPY-A-1', dry_run: false },
        },
      ),
      201,
      'principal confirms',
    )

    const repeated = await call(
      'POST',
      `/api/v1/contract-manufacturing/agreements/${created.id}/confirmations`,
      {
        token: director.token,
        body: { party_role: 'PRINCIPAL', retained_copy_ref: 'COPY-A-2', dry_run: false },
      },
    )
    expect(repeated.status).toBe(409)
    expect(errorCode(repeated.body)).toBe('PARTY_ALREADY_CONFIRMED')

    const halfway = await detail(director.token, created.id)
    expect(halfway.both_parties_confirmed).toBe(false)
    expect(halfway.status).toBe('DRAFT')

    must(
      await call(
        'POST',
        `/api/v1/contract-manufacturing/agreements/${created.id}/confirmations`,
        {
          token: qa.token,
          body: { party_role: 'CONTRACTOR', retained_copy_ref: 'COPY-B-1', dry_run: false },
        },
      ),
      201,
      'contractor confirms',
    )

    const confirmed = await detail(director.token, created.id)
    expect(confirmed.both_parties_confirmed).toBe(true)
    expect(confirmed.status).toBe('CONFIRMED')
    expect(confirmed.confirmations).toHaveLength(2)
    expect(confirmed.confirmations.map((item) => item.retained_copy_ref).sort()).toEqual([
      'COPY-A-1',
      'COPY-B-1',
    ])

    // 合同写的是受托方召回，法定责任仍然在委托方。
    expect(confirmed.contractual_recall_party).toBe('CONTRACTOR')
    expect(confirmed.recall_responsible_party).toBe('PRINCIPAL')

    const audit = await listAuditEntries(director.token)
    const entry = audit.find(
      (item) =>
        item.action === 'CONTRACT_AGREEMENT_REGISTERED' &&
        String((item.payload as Record<string, unknown>)?.agreement_ref) === reference,
    )
    expect(entry, '合同登记必须留痕').toBeTruthy()
    expect((entry?.payload as Record<string, unknown>)?.statutory_recall_party).toBe('PRINCIPAL')
  })

  test('113 号令当前标签义务不能延后到 100 号令', async () => {
    const director = await loginApi(DIRECTOR)
    const qa = await loginApi(QA)
    const operator = await loginApi(OPERATOR)
    const agreement = await createAgreement(director.token, director, qa)

    const unbound = await call(
      'POST',
      `/api/v1/contract-manufacturing/agreements/${agreement.id}/evidence`,
      {
        token: operator.token,
        body: {
          evidence_kind: 'PARTY_QUALIFICATION',
          ref_id: 'LIC-001',
          version: '1',
          dry_run: false,
        },
      },
    )
    expect(unbound.status).toBe(403)
    expect(errorCode(unbound.body)).toBe('PARTY_NOT_BOUND')

    const deferred = await call(
      'POST',
      `/api/v1/contract-manufacturing/agreements/${agreement.id}/evidence`,
      {
        token: director.token,
        body: {
          evidence_kind: 'LABEL_REVIEW_VERSION',
          ref_id: 'LABEL-001',
          version: '1',
          duty_basis: '100号令',
          dry_run: false,
        },
      },
    )
    expect(deferred.status).toBe(422)
    expect(errorCode(deferred.body)).toBe('LABEL_DUTY_CANNOT_BE_DEFERRED')

    const recorded = must(
      await call<{ party_role: string; duty_basis: string }>(
        'POST',
        `/api/v1/contract-manufacturing/agreements/${agreement.id}/evidence`,
        {
          token: director.token,
          body: {
            evidence_kind: 'LABEL_REVIEW_VERSION',
            ref_id: 'LABEL-001',
            version: '1',
            duty_basis: '113号令',
            dry_run: false,
          },
        },
      ),
      201,
      'record a label review under the duty in force',
    )
    // 证据归属由绑定关系决定，不接受调用方自称。
    expect(recorded.party_role).toBe('PRINCIPAL')

    const after = await detail(director.token, agreement.id)
    expect(after.label_duty_basis).toBe('113号令')
    expect(after.evidence).toHaveLength(1)
  })

  test('变更后 10 个工作日内向各自属地监管报告的任务与凭证可追溯', async () => {
    const director = await loginApi(DIRECTOR)
    const qa = await loginApi(QA)
    const agreement = await createAgreement(director.token, director, qa)

    const principal = must(
      await call<Obligation>(
        'POST',
        `/api/v1/contract-manufacturing/agreements/${agreement.id}/report-obligations`,
        {
          token: director.token,
          body: {
            party_role: 'PRINCIPAL',
            regulator_ref: 'REG-CN-A',
            change_kind: 'CONTRACT_CHANGE',
            change_at: '2026-12-01T08:00:00Z',
            holidays: [],
            dry_run: false,
          },
        },
      ),
      201,
      'principal report task',
    )
    expect(principal.due_at).toBe('2026-12-15T23:59:59Z')
    expect(principal.working_days).toBe(10)
    expect(principal.status).toBe(Date.now() > Date.parse(principal.due_at) ? 'OVERDUE' : 'PENDING')

    must(
      await call<Obligation>(
        'POST',
        `/api/v1/contract-manufacturing/agreements/${agreement.id}/report-obligations`,
        {
          token: director.token,
          body: {
            party_role: 'CONTRACTOR',
            regulator_ref: 'REG-CN-B',
            change_kind: 'CONTRACT_CHANGE',
            change_at: '2026-12-01T08:00:00Z',
            holidays: [],
            dry_run: false,
          },
        },
      ),
      201,
      'contractor report task',
    )

    const covered = await detail(director.token, agreement.id)
    expect(covered.parties_without_report_obligation).toEqual([])
    expect(covered.report_obligations.map((item) => item.regulator_ref).sort()).toEqual([
      'REG-CN-A',
      'REG-CN-B',
    ])

    // 已逾期的报告只能由承担义务的一方提交，且只能提交一次。
    const overdue = must(
      await call<Obligation>(
        'POST',
        `/api/v1/contract-manufacturing/agreements/${agreement.id}/report-obligations`,
        {
          token: director.token,
          body: {
            party_role: 'PRINCIPAL',
            regulator_ref: 'REG-CN-A',
            change_kind: 'QUALITY_AGREEMENT_CHANGE',
            change_at: '2026-01-05T08:00:00Z',
            holidays: [],
            dry_run: false,
          },
        },
      ),
      201,
      'overdue report task',
    )
    expect(overdue.due_at).toBe('2026-01-19T23:59:59Z')
    expect(overdue.status).toBe('OVERDUE')

    const byAgent = await call(
      'POST',
      `/api/v1/contract-manufacturing/report-obligations/${overdue.id}/submit`,
      { token: AGENT_TOKEN, body: { report_ref: 'RPT-AGENT', dry_run: false } },
    )
    expect(byAgent.status).toBe(403)
    expect(errorCode(byAgent.body)).toBe('AGENT_G3_REJECTED')

    const byWrongParty = await call(
      'POST',
      `/api/v1/contract-manufacturing/report-obligations/${overdue.id}/submit`,
      { token: qa.token, body: { report_ref: 'RPT-WRONG', dry_run: false } },
    )
    expect(byWrongParty.status).toBe(403)
    expect(errorCode(byWrongParty.body)).toBe('PARTY_ROLE_NOT_BOUND')

    const filed = must(
      await call<Obligation>(
        'POST',
        `/api/v1/contract-manufacturing/report-obligations/${overdue.id}/submit`,
        { token: director.token, body: { report_ref: 'RPT-2026-0001', dry_run: false } },
      ),
      200,
      'file the regulatory report',
    )
    expect(filed.status).toBe('REPORTED')
    expect(filed.report_ref).toBe('RPT-2026-0001')

    const again = await call(
      'POST',
      `/api/v1/contract-manufacturing/report-obligations/${overdue.id}/submit`,
      { token: director.token, body: { report_ref: 'RPT-2026-0002', dry_run: false } },
    )
    expect(again.status).toBe(409)
    expect(errorCode(again.body)).toBe('REGULATORY_REPORT_ALREADY_SUBMITTED')

    const listed = must(
      await call<{ items: Obligation[] }>(
        'GET',
        '/api/v1/contract-manufacturing/report-obligations?limit=100',
        { token: director.token },
      ),
      200,
      'list report obligations',
    )
    const traceable = listed.items.find((item) => item.id === overdue.id)
    expect(traceable, '报告任务与凭证必须可追溯').toBeTruthy()
    expect(traceable?.status).toBe('REPORTED')
    expect(traceable?.report_ref).toBe('RPT-2026-0001')
  })
})
