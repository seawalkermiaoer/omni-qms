import { expect, test } from '@playwright/test'
import {
  AGENT_TOKEN,
  QA,
  contractReadiness,
  createEventFromSource,
  createSourceRecord,
  declareSyncRun,
  errorCode,
  getEvent,
  listAuditEntries,
  listSourceContracts,
  listSourceFreshness,
  loginApi,
  must,
  setSourceContract,
  setSourceResponsibility,
  shiftHours,
  sourceCheckpoint,
  uniqueRef,
} from './support/api'

const FIRST_WINDOW_START = '2026-01-01T00:00:00Z'
const RECORD_QUANTITY = 480

// The contract is agreed for MES: no other acceptance spec links an MES record
// to an event, so a contract gap here cannot leak a blocker into their closures.
// Every declared window continues from the MES checkpoint, so this spec never
// opens a gap for the specs that run after it.
const SYSTEM = 'MES'

const CONTRACT = {
  dataset: 'microbiological inspection results',
  riskLevel: 'HIGH' as const,
  requiredFields: [
    { path: 'sample_id', kind: 'TEXT' as const },
    { path: 'result_value', kind: 'NUMBER' as const },
    { path: 'tested_at', kind: 'TIMESTAMP' as const },
  ],
  mappedFields: ['sample_id', 'result_value', 'tested_at', 'method'],
  denominator: 'DECLARED_RECORDS' as const,
  minimumCompletenessBps: 9000,
  maxAgeSeconds: 86_400,
  historyFrom: '2025-01-01T00:00:00Z',
}

const MATRIX = {
  dataset: 'microbiological inspection results',
  masterSystem: 'MES',
  businessOwner: 'qa-mes-owner@example.test',
  interfaceOwner: 'mes-data-owner@example.test',
  accessScope: 'read inspection results for SITE-A',
  qualityPurpose: 'release decisions and CAPA evidence',
  retentionRequirement: 'keep 3 years after the batch shelf life',
  riskLevel: 'HIGH' as const,
}

function gapCodes(readiness: Record<string, unknown>): string[] {
  const gaps = readiness.gaps as Array<{ code: string }>
  return gaps.map((gap) => gap.code)
}

function blockerCodes(event: Record<string, unknown>): string[] {
  const assessment = event.closure_assessment as { blockers: Array<{ code: string }> }
  return assessment.blockers.map((blocker) => blocker.code)
}

test('源数据契约只能由人工约定，智能体不得约定', async () => {
  const qa = await loginApi(QA)

  const agent = await setSourceContract(SYSTEM, CONTRACT, AGENT_TOKEN)
  expect(agent.status).toBe(403)
  expect(errorCode(agent.body)).toBe('CONTRACT_HUMAN_ONLY')

  const registered = must(
    await setSourceContract(SYSTEM, CONTRACT, qa.token),
    200,
    'agree data contract',
  )
  expect(registered.denominator).toBe('DECLARED_RECORDS')
  expect(registered.minimum_completeness_bps).toBe(9000)
  expect(registered.risk_level).toBe('HIGH')

  const listed = must(await listSourceContracts(qa.token), 200, 'list contracts')
  expect(listed.items.length).toBeGreaterThanOrEqual(1)

  const audit = await listAuditEntries(qa.token)
  expect(audit.some((entry) => entry.action === 'SOURCE_CONTRACT_SET')).toBe(true)
  expect(audit.some((entry) => entry.action === 'SECURITY_CONTRACT_REJECTED')).toBe(true)
})

test('字段异常、映射不明与失败样本必须被诊断出来，完整率按约定分母计算', async () => {
  const qa = await loginApi(QA)
  const syncRunId = uniqueRef('SYNC-CONTRACT')
  const windowStart = (await sourceCheckpoint(qa.token, SYSTEM)) ?? FIRST_WINDOW_START
  const windowEnd = shiftHours(windowStart, 24)

  must(await setSourceContract(SYSTEM, CONTRACT, qa.token), 200, 'agree data contract')

  await createSourceRecord({
    sourceSystem: SYSTEM,
    sourceRecordId: uniqueRef('REC-OK'),
    occurredAt: shiftHours(windowStart, 8),
    payload: {
      sample_id: 'S-1',
      result_value: 12,
      tested_at: shiftHours(windowStart, 8),
      method: 'ISO 6579',
    },
    syncRunId,
    quantity: RECORD_QUANTITY,
  })

  // The required sample identifier never arrived.
  await createSourceRecord({
    sourceSystem: SYSTEM,
    sourceRecordId: uniqueRef('REC-MISSING'),
    occurredAt: shiftHours(windowStart, 9),
    payload: {
      result_value: 13,
      tested_at: shiftHours(windowStart, 9),
      method: 'ISO 6579',
    },
    syncRunId,
    quantity: RECORD_QUANTITY,
  })

  // A number arrived as text and the payload carries a field the mapping does
  // not explain.
  await createSourceRecord({
    sourceSystem: SYSTEM,
    sourceRecordId: uniqueRef('REC-TYPE'),
    occurredAt: shiftHours(windowStart, 10),
    payload: {
      sample_id: 'S-3',
      result_value: '14',
      tested_at: shiftHours(windowStart, 10),
      method: 'ISO 6579',
      instrument_serial: 'SN-99',
    },
    syncRunId,
    quantity: RECORD_QUANTITY,
  })

  must(
    await declareSyncRun(
      {
        sourceSystem: SYSTEM,
        syncRunId,
        declaredRecordCount: 3,
        declaredQuantity: RECORD_QUANTITY * 3,
        unit: 'cfu_per_25g',
        windowStart,
        windowEnd,
      },
      qa.token,
    ),
    201,
    'declare sync run',
  )

  const readiness = must(
    await contractReadiness(SYSTEM, qa.token, syncRunId),
    200,
    'contract readiness',
  )
  expect(readiness.denominator_basis).toBe('DECLARED_RECORDS')
  expect(readiness.denominator).toBe(3)
  expect(readiness.assessed_records).toBe(3)
  expect(readiness.complete_records).toBe(1)
  expect(readiness.completeness_bps).toBe(3333)
  expect(readiness.ready).toBe(false)
  expect(readiness.unmapped_fields).toEqual(['instrument_serial'])
  expect(readiness.field_anomaly_total).toBe(2)

  const samples = readiness.failure_samples as Array<Record<string, unknown>>
  expect(samples).toHaveLength(2)
  expect(samples.some((sample) => sample.path === 'sample_id' && sample.kind === 'MISSING')).toBe(
    true,
  )
  expect(
    samples.some((sample) => sample.path === 'result_value' && sample.kind === 'WRONG_TYPE'),
  ).toBe(true)

  const codes = gapCodes(readiness)
  expect(codes).toContain('FIELD_ANOMALIES')
  expect(codes).toContain('UNMAPPED_FIELDS')
  expect(codes).toContain('COMPLETENESS_BELOW_MINIMUM')
  expect(codes).toContain('HISTORY_NOT_COVERED')
})

test('没有约定分母时不得给出完整率', async () => {
  const qa = await loginApi(QA)

  must(await setSourceContract(SYSTEM, CONTRACT, qa.token), 200, 'agree data contract')

  const readiness = must(
    await contractReadiness(SYSTEM, qa.token),
    200,
    'readiness without a declared run',
  )
  expect(readiness.denominator).toBeNull()
  expect(readiness.completeness_bps).toBeNull()
  expect(readiness.ready).toBe(false)
  expect(gapCodes(readiness)).toContain('DENOMINATOR_UNKNOWN')
})

test('字段齐全且映射明确的源数据才具备支撑判断的条件', async () => {
  const qa = await loginApi(QA)
  const syncRunId = uniqueRef('SYNC-READY')
  const windowStart = (await sourceCheckpoint(qa.token, SYSTEM)) ?? FIRST_WINDOW_START
  const windowEnd = shiftHours(windowStart, 24)

  must(
    await setSourceContract(SYSTEM, { ...CONTRACT, historyFrom: undefined }, qa.token),
    200,
    'agree data contract without a history requirement',
  )

  for (const hours of [8, 9]) {
    await createSourceRecord({
      sourceSystem: SYSTEM,
      sourceRecordId: uniqueRef('REC-READY'),
      occurredAt: shiftHours(windowStart, hours),
      payload: {
        sample_id: `S-${hours}`,
        result_value: hours,
        tested_at: shiftHours(windowStart, hours),
        method: 'ISO 6579',
      },
      syncRunId,
      quantity: RECORD_QUANTITY,
    })
  }

  must(
    await declareSyncRun(
      {
        sourceSystem: SYSTEM,
        syncRunId,
        declaredRecordCount: 2,
        declaredQuantity: RECORD_QUANTITY * 2,
        unit: 'cfu_per_25g',
        windowStart,
        windowEnd,
      },
      qa.token,
    ),
    201,
    'declare sync run',
  )

  const readiness = must(
    await contractReadiness(SYSTEM, qa.token, syncRunId),
    200,
    'contract readiness',
  )
  expect(readiness.denominator).toBe(2)
  expect(readiness.complete_records).toBe(2)
  expect(readiness.completeness_bps).toBe(10_000)
  expect(readiness.unmapped_fields).toEqual([])
  expect(gapCodes(readiness)).toEqual([])
  expect(readiness.ready).toBe(true)
})

test('高风险数据源未达契约时必须阻断依赖它的判断，并升级到具名责任人', async () => {
  const qa = await loginApi(QA)

  must(await setSourceContract(SYSTEM, CONTRACT, qa.token), 200, 'agree data contract')
  must(await setSourceResponsibility(SYSTEM, MATRIX, qa.token), 200, 'register responsibility')

  const fact = await createSourceRecord({
    sourceSystem: SYSTEM,
    sourceRecordId: uniqueRef('REC-BLOCK'),
    occurredAt: new Date().toISOString(),
    // A temperature excursion the MES rule matches, on a record that does not
    // carry the fields the contract requires.
    payload: { measured_value: 92, limit_min: 80, limit_max: 90, method: 'ISO 6579' },
    syncRunId: uniqueRef('SYNC-BLOCK'),
    quantity: RECORD_QUANTITY,
  })

  const event = await createEventFromSource({
    sourceRecordId: String(fact.id),
    ruleId: 'RULE_TEMP_EXCURSION',
    title: '依赖未达标数据源的判断',
    description: '该判断所依赖的数据集未达到约定契约',
  })

  const detail = await getEvent(qa.token, String(event.id))
  expect(blockerCodes(detail)).toContain('SOURCE_CONTRACT_NOT_READY')

  const freshness = must(await listSourceFreshness(qa.token), 200, 'list source freshness')
  const row = freshness.items.find((item) => item.source_system === SYSTEM)
  const escalation = row?.escalation as {
    business_owner: string
    interface_owner: string
    reasons: Array<{ reason: string; gaps?: string[] }>
  }
  expect(escalation.business_owner).toBe('qa-mes-owner@example.test')
  expect(escalation.interface_owner).toBe('mes-data-owner@example.test')
  const reason = escalation.reasons.find((entry) => entry.reason === 'CONTRACT_NOT_READY')
  expect(reason, 'the owners must be told about the contract gap').toBeDefined()
  expect(reason?.gaps?.length).toBeGreaterThan(0)
})
