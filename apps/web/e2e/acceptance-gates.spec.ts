import { expect, test } from '@playwright/test'
import {
  AGENT_TOKEN,
  DIRECTOR,
  QA,
  SOURCE_TOKEN,
  TENANT_B_QA,
  call,
  errorCode,
  loginApi,
  uniqueRef,
} from './support/api'

/**
 * Final plan section 9: the five real-data acceptance gates.
 *
 * There is no browser surface for the gates, so the human identities act
 * through their own login sessions. The suite is safe to run more than once
 * against the same database: round numbers always continue from the recorded
 * history, defect references are unique per run and a gate that an earlier run
 * already closed is asserted as closed rather than closed twice.
 */

interface Blocker {
  code: string
}

interface Round {
  round: number
  passed: boolean
  blockers: Blocker[]
}

interface Defect {
  defect_ref: string
  severity: string
  resolved: boolean
  waived: boolean
}

interface GateDetail {
  gate: string
  gate_number: number
  closed: boolean
  closed_round: number | null
  latest_round: Round | null
  verdict: { gate: string; round: number; passed: boolean; blockers: Blocker[] }
  rounds: Round[]
  defects: Defect[]
  sign_off: string[]
  required_sign_off: string[]
  last_failed_round: number | null
}

const GATES = [
  'DATA_INGESTION',
  'QUALITY_EXECUTION',
  'BUSINESS_CLOSURE',
  'SECURITY_CONTINUITY',
  'GO_LIVE_SIGNOFF',
]

const SIGN_OFF_ITEMS = [
  'INTENDED_USE',
  'APPLICABLE_REGULATIONS',
  'VALIDATION_SCOPE',
  'OPERATING_SOP',
  'FAILURE_ESCALATION',
  'RETENTION_POLICY',
  'ACCEPTANCE_REPORT',
]

function cleanEvidence() {
  return [{ item: '真实批次全链路', expected: '100%', actual: '100%' }]
}

function blockerCodes(body: { blockers?: Blocker[] }): string[] {
  return (body.blockers ?? []).map((blocker) => blocker.code)
}

async function gateDetail(token: string, gate: string) {
  return call<GateDetail>('GET', `/api/v1/acceptance/gates/${gate}`, { token })
}

async function listGates(token: string) {
  return call<{ items: Array<{ gate: string; closed: boolean }>; production_release_permitted: boolean }>(
    'GET',
    '/api/v1/acceptance/gates',
    { token },
  )
}

async function nextRound(token: string, gate: string): Promise<number> {
  const detail = await gateDetail(token, gate)
  return (detail.body.latest_round?.round ?? 0) + 1
}

async function recordRound(
  token: string,
  gate: string,
  round: number,
  evidence: unknown[],
  defects: unknown[],
) {
  return call<Round>('POST', '/api/v1/acceptance/rounds', {
    token,
    body: {
      gate,
      round,
      version: '1.0.0',
      environment: 'tenant-a pilot',
      sample: 'batch 2026-11-01',
      owner: 'fde-1',
      evidence,
      defects,
      dry_run: false,
    },
  })
}

async function closeGate(token: string, gate: string) {
  return call('POST', `/api/v1/acceptance/gates/${gate}/close`, { token, body: { dry_run: false } })
}

async function signOff(token: string, gate: string, item: string, statement: string) {
  return call('POST', `/api/v1/acceptance/gates/${gate}/sign-off`, {
    token,
    body: { item, statement, dry_run: false },
  })
}

async function resolveDefect(token: string, gate: string, defectRef: string) {
  return call('POST', `/api/v1/acceptance/gates/${gate}/defects/${defectRef}/resolve`, {
    token,
    body: { dry_run: false },
  })
}

async function waiveDefect(
  token: string,
  gate: string,
  defectRef: string,
  reason: string,
  approver: string,
) {
  return call('POST', `/api/v1/acceptance/gates/${gate}/defects/${defectRef}/waive`, {
    token,
    body: { reason, approver, dry_run: false },
  })
}

test.describe('五道真实数据验收门', () => {
  test('失败不得静默标绿，复验后才关闭', async () => {
    const qa = await loginApi(QA)
    const gate = 'BUSINESS_CLOSURE'
    const defectRef = uniqueRef('D')

    const first = await recordRound(
      qa.token,
      gate,
      await nextRound(qa.token, gate),
      cleanEvidence(),
      [{ id: defectRef, severity: 'MEDIUM', description: 'CAPA 有效性复核缺证据', owner: 'qa-owner-1' }],
    )
    expect(first.status).toBe(201)
    expect(first.body.passed).toBe(false)
    expect(blockerCodes(first.body)).toContain('ACCEPTANCE_DEFECT_OPEN')

    const refused = await closeGate(qa.token, gate)
    expect(refused.status).toBe(409)
    expect(errorCode(refused.body)).toBe('ACCEPTANCE_GATE_NOT_PASSED')

    // Resolving the gap is not a re-verification.
    const resolved = await resolveDefect(qa.token, gate, defectRef)
    expect(resolved.status).toBe(200)

    const afterResolve = await gateDetail(qa.token, gate)
    expect(afterResolve.body.verdict.passed).toBe(false)
    expect(blockerCodes(afterResolve.body.verdict)).toContain('ACCEPTANCE_REVERIFICATION_REQUIRED')

    const second = await recordRound(
      qa.token,
      gate,
      await nextRound(qa.token, gate),
      cleanEvidence(),
      [],
    )
    expect(second.status).toBe(201)
    expect(second.body.passed).toBe(true)

    const closed = await closeGate(qa.token, gate)
    if (closed.status === 409) {
      expect(errorCode(closed.body)).toBe('ACCEPTANCE_GATE_ALREADY_CLOSED')
    } else {
      expect(closed.status).toBe(200)
    }

    const detail = await gateDetail(qa.token, gate)
    expect(detail.body.closed).toBe(true)
  })

  test('预期与实际的差异必须逐项解释并有责任人', async () => {
    const qa = await loginApi(QA)
    const gate = 'QUALITY_EXECUTION'

    const unexplained = await recordRound(
      qa.token,
      gate,
      await nextRound(qa.token, gate),
      [{ item: '记录数与业务数量', expected: '1200', actual: '1187' }],
      [],
    )
    expect(unexplained.status).toBe(201)
    expect(unexplained.body.passed).toBe(false)
    expect(blockerCodes(unexplained.body)).toContain('ACCEPTANCE_DIFFERENCE_UNEXPLAINED')

    const explained = await recordRound(
      qa.token,
      gate,
      await nextRound(qa.token, gate),
      [
        {
          item: '记录数与业务数量',
          expected: '1200',
          actual: '1187',
          explanation: '13 条来自尚未同步的二号仓',
          owner: 'source-owner-1',
        },
      ],
      [],
    )
    expect(explained.status).toBe(201)
    expect(explained.body.passed).toBe(true)
  })

  test('高风险缺口不得通过商业豁免消失', async () => {
    const qa = await loginApi(QA)
    const director = await loginApi(DIRECTOR)
    const gate = 'SECURITY_CONTINUITY'
    const highRef = uniqueRef('D-HIGH')
    const lowRef = uniqueRef('D-LOW')

    const round = await recordRound(
      qa.token,
      gate,
      await nextRound(qa.token, gate),
      cleanEvidence(),
      [
        { id: highRef, severity: 'HIGH', description: '跨租户导出未隔离', owner: 'platform-1' },
        { id: lowRef, severity: 'LOW', description: '报表缺页脚', owner: 'platform-2' },
      ],
    )
    expect(round.status).toBe(201)
    expect(round.body.passed).toBe(false)

    const refused = await waiveDefect(director.token, gate, highRef, '客户接受', 'commercial-1')
    expect(refused.status).toBe(422)
    expect(errorCode(refused.body)).toBe('ACCEPTANCE_HIGH_RISK_NOT_WAIVABLE')

    const waived = await waiveDefect(director.token, gate, lowRef, '客户接受', 'commercial-1')
    expect(waived.status).toBe(200)
    expect((waived.body as { waived: boolean }).waived).toBe(true)

    // The high risk gap is still open, so even a later round may not close the gate.
    const later = await recordRound(qa.token, gate, await nextRound(qa.token, gate), cleanEvidence(), [])
    expect(later.status).toBe(201)
    expect(later.body.passed).toBe(false)
    expect(blockerCodes(later.body)).toContain('ACCEPTANCE_HIGH_RISK_DEFECT_OPEN')

    const refusedClose = await closeGate(director.token, gate)
    expect(refusedClose.status).toBe(409)
    expect(errorCode(refusedClose.body)).toBe('ACCEPTANCE_GATE_NOT_PASSED')
  })

  test('上线签认需要七项批准，技术证据不能替代', async () => {
    const qa = await loginApi(QA)
    const director = await loginApi(DIRECTOR)
    const gate = 'GO_LIVE_SIGNOFF'

    const before = await gateDetail(qa.token, gate)
    const fullyApproved = before.body.sign_off.length === 7

    const technical = [
      { item: 'A 数据接入', expected: '通过', actual: '通过' },
      { item: 'B 质量执行', expected: '通过', actual: '通过' },
      { item: 'C 业务闭环', expected: '通过', actual: '通过' },
      { item: 'D 安全连续性', expected: '通过', actual: '通过' },
    ]

    const round = await recordRound(qa.token, gate, await nextRound(qa.token, gate), technical, [])
    expect(round.status).toBe(201)
    expect(round.body.passed).toBe(fullyApproved)

    if (!fullyApproved) {
      expect(blockerCodes(round.body)).toEqual(Array(7).fill('ACCEPTANCE_SIGNOFF_MISSING'))

      const refused = await closeGate(director.token, gate)
      expect(refused.status).toBe(409)

      for (const item of SIGN_OFF_ITEMS) {
        const approved = await signOff(director.token, gate, item, '客户授权负责人批准')
        expect([201, 409]).toContain(approved.status)
      }

      const reverified = await recordRound(
        qa.token,
        gate,
        await nextRound(qa.token, gate),
        technical,
        [],
      )
      expect(reverified.status).toBe(201)
      expect(reverified.body.passed).toBe(true)
    }

    const detail = await gateDetail(qa.token, gate)
    expect(detail.body.sign_off.length).toBe(7)
    expect(detail.body.required_sign_off.length).toBe(7)
  })

  test('Agent 与源系统不得签认或关闭验收门', async () => {
    const qa = await loginApi(QA)

    const agentRound = await recordRound(AGENT_TOKEN, 'DATA_INGESTION', 999, cleanEvidence(), [])
    expect(agentRound.status).toBe(403)
    expect(errorCode(agentRound.body)).toBe('AGENT_NOT_PERMITTED')

    const agentSignOff = await signOff(AGENT_TOKEN, 'GO_LIVE_SIGNOFF', 'INTENDED_USE', '批准')
    expect(agentSignOff.status).toBe(403)
    expect(errorCode(agentSignOff.body)).toBe('AGENT_G3_REJECTED')

    const agentClose = await closeGate(AGENT_TOKEN, 'DATA_INGESTION')
    expect(agentClose.status).toBe(403)
    expect(errorCode(agentClose.body)).toBe('AGENT_G3_REJECTED')

    const sourceClose = await closeGate(SOURCE_TOKEN, 'DATA_INGESTION')
    expect(sourceClose.status).toBe(403)
    expect(errorCode(sourceClose.body)).toBe('SYSTEM_NOT_PERMITTED')

    const audit = await call<{ items: Array<{ action: string }> }>('GET', '/api/v1/audit?limit=500', {
      token: qa.token,
    })
    expect(audit.status).toBe(200)
    expect(audit.body.items.some((item) => item.action === 'SECURITY_AGENT_G3_REJECTED')).toBe(true)
  })

  test('无分母与观察期不得宣称提升比例', async () => {
    const qa = await loginApi(QA)
    const metricName = uniqueRef('来源完整率')

    const unmeasured = await call<{
      improvement_claim_permitted: boolean
      claim_blocker: string | null
      claim: { delta: number } | null
    }>('POST', '/api/v1/acceptance/baselines', {
      token: qa.token,
      body: {
        metric_name: metricName,
        numerator: 950,
        denominator: null,
        observation_days: null,
        baseline_rate: null,
        dry_run: false,
      },
    })
    expect([200, 201]).toContain(unmeasured.status)
    expect(unmeasured.body.improvement_claim_permitted).toBe(false)
    expect(unmeasured.body.claim_blocker).toBe('DENOMINATOR_MISSING')
    expect(unmeasured.body.claim).toBeNull()

    const measured = await call<{
      improvement_claim_permitted: boolean
      claim_blocker: string | null
      claim: { current_rate: number; delta: number } | null
    }>('POST', '/api/v1/acceptance/baselines', {
      token: qa.token,
      body: {
        metric_name: metricName,
        numerator: 950,
        denominator: 1000,
        observation_days: 30,
        baseline_rate: 0.9,
        dry_run: false,
      },
    })
    expect([200, 201]).toContain(measured.status)
    expect(measured.body.improvement_claim_permitted).toBe(true)
    expect(measured.body.claim_blocker).toBeNull()
    expect(Math.abs((measured.body.claim?.delta ?? 0) - 0.05)).toBeLessThan(1e-9)

    const listed = await call<{ items: Array<{ metric_name: string }> }>(
      'GET',
      '/api/v1/acceptance/baselines',
      { token: qa.token },
    )
    expect(listed.status).toBe(200)
    expect(listed.body.items.some((item) => item.metric_name === metricName)).toBe(true)
  })

  test('另一租户看不到也改不了本租户的验收门', async () => {
    const qa = await loginApi(QA)
    const other = await loginApi(TENANT_B_QA)
    const gate = 'DATA_INGESTION'
    const defectRef = uniqueRef('D')

    const round = await recordRound(
      qa.token,
      gate,
      await nextRound(qa.token, gate),
      cleanEvidence(),
      [{ id: defectRef, severity: 'MEDIUM', description: '同步延迟', owner: 'source-owner-1' }],
    )
    expect(round.status).toBe(201)

    const theirs = await gateDetail(other.token, gate)
    expect(theirs.status).toBe(200)
    expect(theirs.body.defects.some((defect) => defect.defect_ref === defectRef)).toBe(false)

    const refused = await resolveDefect(other.token, gate, defectRef)
    expect(refused.status).toBe(404)
    expect(errorCode(refused.body)).toBe('ACCEPTANCE_DEFECT_NOT_FOUND')

    const mine = await gateDetail(qa.token, gate)
    expect(mine.body.defects.some((defect) => defect.defect_ref === defectRef)).toBe(true)
  })

  test('五道门全部关闭前不得进入生产放行', async () => {
    const qa = await loginApi(QA)
    const director = await loginApi(DIRECTOR)

    const before = await listGates(qa.token)
    expect(before.status).toBe(200)
    expect(before.body.items.length).toBe(5)
    expect(before.body.production_release_permitted).toBe(
      before.body.items.every((item) => item.closed),
    )

    for (const gate of GATES) {
      const detail = await gateDetail(qa.token, gate)
      if (detail.body.closed) continue

      for (const defect of detail.body.defects) {
        if (!defect.resolved) {
          const resolved = await resolveDefect(qa.token, gate, defect.defect_ref)
          expect(resolved.status).toBe(200)
        }
      }

      const round = await recordRound(qa.token, gate, await nextRound(qa.token, gate), cleanEvidence(), [])
      expect(round.status).toBe(201)
      expect(round.body.passed).toBe(true)

      const closed = await closeGate(director.token, gate)
      expect(closed.status).toBe(200)
    }

    const after = await listGates(qa.token)
    expect(after.status).toBe(200)
    expect(after.body.items.every((item) => item.closed)).toBe(true)
    expect(after.body.production_release_permitted).toBe(true)
  })
})
