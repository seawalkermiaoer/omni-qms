import { expect, test } from '@playwright/test'
import {
  QA,
  SOURCE_TOKEN,
  call,
  errorCode,
  listAuditEntries,
  loginApi,
  must,
  uniqueRef,
} from './support/api'

function sourceBody(sourceRecordId: string, syncRunId: string): Record<string, unknown> {
  return {
    source_system: 'LIMS',
    source_record_id: sourceRecordId,
    source_version: '1',
    site_id: 'SITE-A',
    occurred_at: new Date().toISOString(),
    unit: 'cfu_per_25g',
    payload: {
      test_code: 'MICRO-01',
      method_version: 'M-1',
      spec_version: 'SPEC-1',
      status: 'NORMAL',
      value: 12,
    },
    sync_run_id: syncRunId,
    object_type: 'QUALITY_EVENT',
    dry_run: false,
  }
}

test('幂等键在同一源事件上可重放，且不产生第二条记录', async () => {
  const key = uniqueRef('IDEM')
  const body = sourceBody(uniqueRef('LIMS-IDEM'), uniqueRef('SYNC-IDEM'))

  const first = await call<{ id: string; version: number }>('POST', '/api/v1/source-records', {
    token: SOURCE_TOKEN,
    body,
    idempotencyKey: key,
  })
  const created = must(first, 201, 'first delivery')
  expect(first.replayed).toBe(false)

  const second = await call<{ id: string; version: number }>('POST', '/api/v1/source-records', {
    token: SOURCE_TOKEN,
    body,
    idempotencyKey: key,
  })
  const replayed = must(second, 201, 'replayed delivery')
  expect(second.replayed).toBe(true)
  expect(replayed.id).toBe(created.id)
  expect(replayed.version).toBe(created.version)

  const listed = must(
    await call<{ items: Array<Record<string, unknown>> }>('GET', '/api/v1/source-records', {
      token: SOURCE_TOKEN,
    }),
    200,
    'list source records',
  )
  const matching = listed.items.filter(
    (item) => item.source_record_id === body.source_record_id,
  )
  expect(matching.length).toBe(1)
})

test('幂等键被用于另一个源事件时必须拒绝并报警', async () => {
  const qa = await loginApi(QA)
  const key = uniqueRef('IDEM')
  const firstRecord = uniqueRef('LIMS-IDEM')
  const secondRecord = uniqueRef('LIMS-IDEM')

  const first = await call('POST', '/api/v1/source-records', {
    token: SOURCE_TOKEN,
    body: sourceBody(firstRecord, uniqueRef('SYNC-IDEM')),
    idempotencyKey: key,
  })
  must(first, 201, 'first delivery')

  const reused = await call('POST', '/api/v1/source-records', {
    token: SOURCE_TOKEN,
    body: sourceBody(secondRecord, uniqueRef('SYNC-IDEM')),
    idempotencyKey: key,
  })
  expect(reused.status).toBe(409)
  expect(errorCode(reused.body)).toBe('IDEMPOTENCY_KEY_CONFLICT')

  const details = reused.body.details as Record<string, unknown>
  expect(details.existing_source_event_scope).toBe(`LIMS:${firstRecord}`)
  expect(details.source_event_scope).toBe(`LIMS:${secondRecord}`)

  const audit = await listAuditEntries(qa.token)
  const alarm = audit.find(
    (entry) => entry.action === 'SECURITY_IDEMPOTENCY_PAYLOAD_MISMATCH',
  )
  expect(alarm, 'a reused key with a different payload must raise an alarm').toBeDefined()

  const payload = alarm?.payload as Record<string, unknown>
  expect(alarm?.category).toBe('SECURITY')
  expect(payload.idempotency_key).toBe(key)
  expect(payload.path).toBe('/api/v1/source-records')
  expect(payload.existing_source_event_scope).toBe(`LIMS:${firstRecord}`)
  expect(payload.source_event_scope).toBe(`LIMS:${secondRecord}`)
})
