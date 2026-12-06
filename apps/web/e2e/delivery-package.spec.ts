import { expect, test } from '@playwright/test'
import { DIRECTOR, QA, SOURCE_B_TOKEN, call, listAuditEntries, loginApi, must, uniqueRef } from './support/api'

/**
 * 最终方案第 3 节第 12 项：交付源映射、测试证据、对账报告、运行SOP、告警责任人与数据出口。
 *
 * 交付包必须如实反映租户实际持有的东西：没有映射的源系统、没人解释的差额、
 * 没有证据的验收门、没批准的运行SOP、没人可告警的断流，都必须成为阻断项，
 * 而不是被悄悄省略。持续同步与控制回执是付费价值，不是一次性导入。
 */

interface Blocker {
  code: string
  deliverable: string
  message: string
  source_system?: string
  sync_run_id?: string
  gate?: string
  status?: string
}

interface Deliverable {
  deliverable: string
  present: boolean
}

interface DeliveryPackage {
  complete: boolean
  deliverables: Deliverable[]
  blockers: Blocker[]
  source_mapping: Array<Record<string, unknown>>
  test_evidence: Array<Record<string, unknown>>
  reconciliation_report: Array<Record<string, unknown>>
  run_sop: { approved: boolean; statement: string | null }
  alert_owners: Array<Record<string, unknown>>
  data_exit: { object_types: string[]; human_only: boolean; audited: boolean }
}

const GATES = [
  'DATA_INGESTION',
  'QUALITY_EXECUTION',
  'BUSINESS_CLOSURE',
  'SECURITY_CONTINUITY',
  'GO_LIVE_SIGNOFF',
]

const RECORD_QUANTITY = 480

async function deliveryPackage(token: string): Promise<DeliveryPackage> {
  return must<DeliveryPackage>(await call<DeliveryPackage>('GET', '/api/v1/delivery/package', { token }), 200, '交付包')
}

function blockersFor(body: DeliveryPackage, sourceSystem: string): Blocker[] {
  return body.blockers.filter((blocker) => blocker.source_system === sourceSystem)
}

function present(body: DeliveryPackage, deliverable: string): boolean {
  const found = body.deliverables.find((item) => item.deliverable === deliverable)
  if (found === undefined) throw new Error(`交付包没有列出 ${deliverable}`)
  return found.present
}

interface RunWindow {
  start: string
  end: string
  occurredAt: string
}

// A reconciled run moves the source checkpoint to the end of its window, and a
// run that starts after the checkpoint is refused as a gap. Both projects share
// one database, so each run of a source system takes the day right after the
// runs the tenant already holds.
async function nextWindow(token: string, system: string): Promise<RunWindow> {
  const held = (await deliveryPackage(token)).reconciliation_report.filter(
    (entry) => entry.source_system === system,
  ).length
  const day = Date.UTC(2026, 11, 1 + held)
  return {
    start: new Date(day).toISOString(),
    end: new Date(day + 86_400_000).toISOString(),
    occurredAt: new Date(day + 8 * 3_600_000).toISOString(),
  }
}

test.describe('交付包', () => {
  test('未映射的源系统、未解释的差额与无责任人的告警必须阻断交付', async () => {
    const qa = await loginApi(QA)
    // HR is a source system the source-B identity may write for, and no spec
    // ever maps it, so it stays the unmapped system across both projects.
    const system = 'HR'
    const runId = uniqueRef('RUN')
    const window = await nextWindow(qa.token, system)

    must(
      await call('POST', '/api/v1/source-records', {
        token: SOURCE_B_TOKEN,
        body: {
          source_system: system,
          source_record_id: uniqueRef('REC'),
          source_version: '1',
          site_id: 'SITE-A',
          occurred_at: window.occurredAt,
          unit: 'kg',
          quantity: RECORD_QUANTITY,
          payload: { sample_id: 'SAMPLE-1', result_value: 480 },
          sync_run_id: runId,
          object_type: 'QUALITY_EVENT',
          dry_run: false,
        },
      }),
      201,
      '写入源记录',
    )
    // 声明两条、实收一条：差额必须由具名责任人解释。
    must(
      await call('POST', '/api/v1/sync-runs', {
        token: SOURCE_B_TOKEN,
        body: {
          source_system: system,
          sync_run_id: runId,
          declared_record_count: 2,
          declared_quantity: RECORD_QUANTITY,
          unit: 'kg',
          window_start: window.start,
          window_end: window.end,
          dry_run: false,
        },
      }),
      201,
      '声明同步批次',
    )

    const body = await deliveryPackage(qa.token)
    expect(body.deliverables.map((item) => item.deliverable).sort()).toEqual(
      ['ALERT_OWNERS', 'DATA_EXIT', 'RECONCILIATION_REPORT', 'RUN_SOP', 'SOURCE_MAPPING', 'TEST_EVIDENCE'].sort(),
    )

    const codes = blockersFor(body, system).map((blocker) => blocker.code)
    expect(codes).toContain('DELIVERY_SOURCE_MAPPING_MISSING')
    expect(codes).toContain('DELIVERY_RECONCILIATION_UNEXPLAINED')
    expect(codes).toContain('DELIVERY_ALERT_OWNER_MISSING')
    expect(body.source_mapping.some((entry) => entry.source_system === system)).toBe(false)

    const run = body.reconciliation_report.find((entry) => entry.sync_run_id === runId)
    expect(run, '对账报告必须列出该批次').toBeTruthy()
    expect(run?.difference).toBe(1)
    expect(run?.reconciled).toBe(false)

    // 数据出口始终可用，且只允许人工、必须留痕。
    expect(present(body, 'DATA_EXIT')).toBe(true)
    expect(body.data_exit.human_only).toBe(true)
    expect(body.data_exit.audited).toBe(true)
    expect(body.data_exit.object_types).toContain('ATTACHMENT')

    const audit = await listAuditEntries(qa.token)
    expect(audit.some((entry) => entry.action === 'DELIVERY_PACKAGE_ISSUED')).toBe(true)
  })

  test('补齐映射、契约与具名解释后，该源系统不再阻断交付', async () => {
    const qa = await loginApi(QA)
    // DMS is written by the source-B identity and used by no other spec, so
    // this test owns every run it ever declares.
    const system = 'DMS'
    const runId = uniqueRef('RUN')
    const window = await nextWindow(qa.token, system)

    must(
      await call('POST', '/api/v1/source-records', {
        token: SOURCE_B_TOKEN,
        body: {
          source_system: system,
          source_record_id: uniqueRef('REC'),
          source_version: '1',
          site_id: 'SITE-A',
          occurred_at: window.occurredAt,
          unit: 'kg',
          quantity: RECORD_QUANTITY,
          payload: { sample_id: 'SAMPLE-1', result_value: 480 },
          sync_run_id: runId,
          object_type: 'QUALITY_EVENT',
          dry_run: false,
        },
      }),
      201,
      '写入源记录',
    )
    must(
      await call('POST', '/api/v1/sync-runs', {
        token: SOURCE_B_TOKEN,
        body: {
          source_system: system,
          sync_run_id: runId,
          declared_record_count: 2,
          declared_quantity: RECORD_QUANTITY,
          unit: 'kg',
          window_start: window.start,
          window_end: window.end,
          dry_run: false,
        },
      }),
      201,
      '声明同步批次',
    )

    must(
      await call('PUT', `/api/v1/source-responsibilities/${system}`, {
        token: qa.token,
        body: {
          dataset: 'batch genealogy',
          master_system: system,
          business_owner: 'qa-owner@example.test',
          interface_owner: 'interface-owner@example.test',
          access_scope: 'read batch records for SITE-A',
          quality_purpose: 'release decisions and recall evidence',
          retention_requirement: 'keep 3 years after shelf life',
          risk_level: 'HIGH',
          dry_run: false,
        },
      }),
      200,
      '登记源系统责任人',
    )
    must(
      await call('PUT', `/api/v1/source-contracts/${system}`, {
        token: qa.token,
        body: {
          dataset: 'batch genealogy',
          risk_level: 'HIGH',
          required_fields: [
            { path: 'sample_id', kind: 'TEXT' },
            { path: 'result_value', kind: 'NUMBER' },
          ],
          mapped_fields: ['sample_id', 'result_value'],
          denominator: 'DECLARED_RECORDS',
          minimum_completeness_bps: 9000,
          max_age_seconds: 86400,
          history_from: '2026-01-01T00:00:00Z',
          dry_run: false,
        },
      }),
      200,
      '约定数据契约',
    )

    // 差额未解释前，告警必须能叫出责任人。
    const before = await deliveryPackage(qa.token)
    const owners = before.alert_owners.filter((entry) => entry.source_system === system)
    expect(owners, '告警必须指向具名责任人').toHaveLength(1)
    const [owner] = owners
    expect(owner?.business_owner).toBe('qa-owner@example.test')
    expect(owner?.interface_owner).toBe('interface-owner@example.test')
    expect(blockersFor(before, system).map((blocker) => blocker.code)).toContain(
      'DELIVERY_RECONCILIATION_UNEXPLAINED',
    )

    const run = before.reconciliation_report.find((entry) => entry.sync_run_id === runId)
    const runPk = run?.id as string
    expect(runPk, '对账报告必须带批次主键').toBeTruthy()
    must(
      await call('POST', `/api/v1/sync-runs/${runPk}/explanations`, {
        token: qa.token,
        body: {
          dimension: 'RECORD_COUNT',
          difference: 1,
          reason: '源系统在窗口内撤回了该记录',
          named_owner: 'interface-owner@example.test',
        },
      }),
      201,
      '记录具名解释',
    )

    const after = await deliveryPackage(qa.token)
    expect(blockersFor(after, system)).toEqual([])
    const mapping = after.source_mapping.find((entry) => entry.source_system === system)
    expect(mapping, '源映射必须列出该系统').toBeTruthy()
    expect(mapping?.business_owner).toBe('qa-owner@example.test')
    expect(mapping?.interface_owner).toBe('interface-owner@example.test')
    expect(mapping?.denominator).toBe('DECLARED_RECORDS')
    expect(after.reconciliation_report.find((entry) => entry.sync_run_id === runId)?.reconciled).toBe(true)
  })

  test('五道验收门都有证据且运行SOP获批后，测试证据与SOP不再阻断', async () => {
    const qa = await loginApi(QA)
    const director = await loginApi(DIRECTOR)

    // An open high risk defect blocks the test evidence whatever else is in
    // place, so this test starts from a tenant whose gaps are all closed.
    for (const gate of GATES) {
      const detail = await call<{ defects: Array<{ defect_ref: string; resolved: boolean }> }>(
        'GET',
        `/api/v1/acceptance/gates/${gate}`,
        { token: qa.token },
      )
      for (const defect of must(detail, 200, `读取 ${gate} 缺口`).defects) {
        if (defect.resolved) continue
        const resolved = await call(
          'POST',
          `/api/v1/acceptance/gates/${gate}/defects/${defect.defect_ref}/resolve`,
          { token: qa.token, body: { dry_run: false } },
        )
        expect(resolved.status).toBe(200)
      }
    }

    // 每一道门都补一轮可复验的证据；轮次号取大值以免与其它验收用例冲突。
    for (const [index, gate] of GATES.entries()) {
      const round = 900 + index
      const recorded = await call('POST', '/api/v1/acceptance/rounds', {
        token: qa.token,
        body: {
          gate,
          round,
          version: '1.0.0',
          environment: 'tenant-a pilot',
          sample: 'batch 2026-11-01',
          owner: 'fde-1',
          evidence: [{ item: '真实批次全链路', expected: '100%', actual: '100%' }],
          defects: [],
          dry_run: false,
        },
      })
      expect([201, 409]).toContain(recorded.status)
    }

    const signed = await call('POST', '/api/v1/acceptance/gates/GO_LIVE_SIGNOFF/sign-off', {
      token: director.token,
      body: { item: 'OPERATING_SOP', statement: '运行SOP已由客户授权负责人批准', dry_run: false },
    })
    expect([201, 409]).toContain(signed.status)

    const body = await deliveryPackage(qa.token)
    const codes = body.blockers.map((blocker) => blocker.code)
    expect(codes).not.toContain('DELIVERY_TEST_EVIDENCE_MISSING')
    expect(codes).not.toContain('DELIVERY_RUN_SOP_NOT_APPROVED')
    expect(present(body, 'TEST_EVIDENCE')).toBe(true)
    expect(present(body, 'RUN_SOP')).toBe(true)
    expect(body.run_sop.approved).toBe(true)
    // Another spec may have signed the operating SOP first, so only the fact
    // that a named approval exists is asserted here.
    expect(body.run_sop.statement).toBeTruthy()
    for (const gate of GATES) {
      expect(body.test_evidence.some((round) => round.gate === gate), `${gate} 必须有证据`).toBe(true)
    }
  })
})
