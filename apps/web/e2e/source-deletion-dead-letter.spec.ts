import { expect, test } from '@playwright/test'
import {
  AGENT_TOKEN,
  QA,
  SOURCE_TOKEN,
  call,
  createSourceRecord,
  errorCode,
  inspectionPayload,
  listAuditEntries,
  loginApi,
  must,
  uniqueRef,
} from './support/api'

const RECORD_QUANTITY = 480

function deletionBody(): Record<string, unknown> {
  return {
    source_version: '2',
    occurred_at: new Date().toISOString(),
    unit: 'cfu_per_25g',
    sync_run_id: uniqueRef('SYNC-DEL'),
    reason: 'the laboratory voided the sample',
    impact_summary: 're-evaluate the release decision that used this result',
    requires_re_review: true,
    requires_resign: true,
    dry_run: false,
  }
}

function correctionBody(): Record<string, unknown> {
  return {
    source_version: '3',
    occurred_at: new Date().toISOString(),
    unit: 'cfu_per_25g',
    quantity: RECORD_QUANTITY,
    sync_run_id: uniqueRef('SYNC-CORR'),
    reason: 'the analyst retyped the result',
    payload: inspectionPayload('ABNORMAL', 41),
    impact_assessment: {
      summary: 're-evaluate the release decision',
      affected_objects: [],
      requires_re_review: true,
      requires_resign: true,
    },
    dry_run: false,
  }
}

function ingestBody(sourceRecordId: string, unit: string): Record<string, unknown> {
  return {
    source_system: 'LIMS',
    source_record_id: sourceRecordId,
    source_version: '1',
    site_id: 'SITE-A',
    occurred_at: new Date().toISOString(),
    unit,
    payload: inspectionPayload('ABNORMAL', RECORD_QUANTITY),
    sync_run_id: uniqueRef('SYNC-INGEST'),
    object_type: 'QUALITY_EVENT',
    dry_run: false,
  }
}

test('源删除标记：删除只追加标记版本，历史版本保持可读且不得再更正', async () => {
  const qa = await loginApi(QA)
  const sourceRecordId = uniqueRef('REC-DEL')
  const record = await createSourceRecord({
    sourceSystem: 'LIMS',
    sourceRecordId,
    occurredAt: new Date().toISOString(),
    payload: inspectionPayload('ABNORMAL', RECORD_QUANTITY),
    syncRunId: uniqueRef('SYNC-DEL'),
    quantity: RECORD_QUANTITY,
  })
  const recordId = String(record.id)

  const noReason = await call('POST', `/api/v1/source-records/${recordId}/deletions`, {
    token: qa.token,
    body: { ...deletionBody(), reason: '   ' },
  })
  expect(noReason.status).toBe(422)
  expect(errorCode(noReason.body)).toBe('SOURCE_DELETION_REASON_REQUIRED')

  const noImpact = await call('POST', `/api/v1/source-records/${recordId}/deletions`, {
    token: qa.token,
    body: { ...deletionBody(), impact_summary: '' },
  })
  expect(noImpact.status).toBe(422)
  expect(errorCode(noImpact.body)).toBe('SOURCE_DELETION_IMPACT_REQUIRED')

  const deleted = must(
    await call('POST', `/api/v1/source-records/${recordId}/deletions`, {
      token: qa.token,
      body: deletionBody(),
    }),
    201,
    '删除源记录',
  )
  expect(deleted.deletion_marker).toBe(true)
  expect(deleted.version).toBe(2)
  expect(deleted.superseded_version).toBe(1)
  expect(deleted.deletion_reason).toBe('the laboratory voided the sample')

  const detail = must(
    await call<{ deleted_at: unknown; versions: Array<Record<string, unknown>> }>(
      'GET',
      `/api/v1/source-records/${recordId}`,
      { token: qa.token },
    ),
    200,
    '读取源记录详情',
  )
  expect(typeof detail.deleted_at).toBe('string')
  expect(detail.versions).toHaveLength(2)
  expect(detail.versions[0]?.deletion_marker).toBe(false)
  expect((detail.versions[0]?.payload as { value: number }).value).toBe(RECORD_QUANTITY)
  expect(detail.versions[1]?.deletion_marker).toBe(true)

  const second = await call('POST', `/api/v1/source-records/${recordId}/deletions`, {
    token: qa.token,
    body: { ...deletionBody(), source_version: '3' },
  })
  expect(second.status).toBe(422)
  expect(errorCode(second.body)).toBe('SOURCE_RECORD_ALREADY_DELETED')

  const correction = await call('POST', `/api/v1/source-records/${recordId}/corrections`, {
    token: qa.token,
    body: correctionBody(),
  })
  expect(correction.status).toBe(409)
  expect(errorCode(correction.body)).toBe('SOURCE_RECORD_DELETED')

  const audit = await listAuditEntries(qa.token)
  const deletions = audit.filter(
    (entry) => entry.action === 'SOURCE_RECORD_DELETED' && entry.object_id === recordId,
  )
  expect(deletions, '删除必须留痕').toHaveLength(1)
})

test('入站死信：有限重试后拒绝自动重试，仅人工可重放并留痕', async () => {
  const qa = await loginApi(QA)
  const sourceRecordId = uniqueRef('REC-DEAD')

  for (const attempt of [1, 2, 3]) {
    const refused = await call('POST', '/api/v1/source-records', {
      token: SOURCE_TOKEN,
      body: ingestBody(sourceRecordId, ''),
    })
    expect(refused.status).toBe(422)

    const listed = must(
      await call<{ items: Array<Record<string, unknown>> }>(
        'GET',
        '/api/v1/source-ingest-failures',
        { token: qa.token },
      ),
      200,
      '读取入站失败台账',
    )
    const item = listed.items.find((entry) => entry.source_record_id === sourceRecordId)
    expect(item, `第 ${attempt} 次失败必须入台账`).toBeDefined()
    expect(item?.attempt_count).toBe(attempt)
    expect(item?.status).toBe(attempt < 3 ? 'OPEN' : 'DEAD_LETTER')
  }

  // 重试预算用尽后不再无限重试。
  const exhausted = await call('POST', '/api/v1/source-records', {
    token: SOURCE_TOKEN,
    body: ingestBody(sourceRecordId, ''),
  })
  expect(exhausted.status).toBe(409)
  expect(errorCode(exhausted.body)).toBe('SOURCE_INGEST_DEAD_LETTERED')

  const listed = must(
    await call<{ items: Array<Record<string, unknown>> }>('GET', '/api/v1/source-ingest-failures', {
      token: qa.token,
    }),
    200,
    '读取入站失败台账',
  )
  const failure = listed.items.find((entry) => entry.source_record_id === sourceRecordId)
  const failureId = String(failure?.id)
  expect(failureId).not.toBe('undefined')

  const agent = await call('POST', `/api/v1/source-ingest-failures/${failureId}/replay`, {
    token: AGENT_TOKEN,
    body: ingestBody(sourceRecordId, 'cfu_per_25g'),
  })
  expect(agent.status).toBe(403)
  expect(errorCode(agent.body)).toBe('INGEST_REPLAY_HUMAN_ONLY')

  const replayed = must(
    await call('POST', `/api/v1/source-ingest-failures/${failureId}/replay`, {
      token: qa.token,
      body: ingestBody(sourceRecordId, 'cfu_per_25g'),
    }),
    201,
    '人工重放死信',
  )
  expect(replayed.replayed_failure_id).toBe(failureId)
  expect(replayed.source_record_id).toBe(sourceRecordId)

  const after = must(
    await call<{ items: Array<Record<string, unknown>> }>('GET', '/api/v1/source-ingest-failures', {
      token: qa.token,
    }),
    200,
    '读取入站失败台账',
  )
  const closed = after.items.find((entry) => entry.id === failureId)
  expect(closed?.status).toBe('REPLAYED')
  expect(closed?.attempt_count).toBe(4)

  const again = await call('POST', `/api/v1/source-ingest-failures/${failureId}/replay`, {
    token: qa.token,
    body: ingestBody(sourceRecordId, 'cfu_per_25g'),
  })
  expect(again.status).toBe(409)
  expect(errorCode(again.body)).toBe('SOURCE_INGEST_ALREADY_REPLAYED')

  const audit = await listAuditEntries(qa.token)
  expect(
    audit.some(
      (entry) =>
        entry.action === 'SOURCE_INGEST_REPLAYED' &&
        JSON.stringify(entry).includes(sourceRecordId),
    ),
    '人工重放必须留痕',
  ).toBe(true)
  expect(
    audit.some((entry) => entry.action === 'SECURITY_INGEST_REPLAY_REJECTED'),
    '智能体重放被拒必须留痕',
  ).toBe(true)
})
