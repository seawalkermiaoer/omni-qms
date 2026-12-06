import { expect, test } from '@playwright/test'
import {
  AGENT_TOKEN,
  QA,
  SOURCE_TOKEN,
  TENANT_B_QA,
  call,
  createSourceRecord,
  errorCode,
  listAuditEntries,
  loginApi,
  must,
  uniqueRef,
} from './support/api'

test('本租户记录可携出，导出留痕，且不跨租户', async () => {
  const qa = await loginApi(QA)
  const other = await loginApi(TENANT_B_QA)
  const recordRef = uniqueRef('SRC-EXP')

  await createSourceRecord({
    sourceSystem: 'LIMS',
    sourceRecordId: recordRef,
    occurredAt: '2026-12-01T08:00:00Z',
    payload: { record_category: 'LIMS_RESULT', product_ref: 'PROD-EXP-E2E' },
  })

  const exported = must(
    await call<Record<string, unknown>>(
      'GET',
      '/api/v1/exports?object_type=SOURCE_RECORD&limit=5000',
      { token: qa.token },
    ),
    200,
    'export source records',
  )
  const items = exported.items as Array<Record<string, unknown>>
  expect(items.some((item) => item.source_record_id === recordRef)).toBe(true)
  expect(exported.record_count).toBe(items.length)
  expect(exported.truncated).toBe(false)

  const audit = await listAuditEntries(qa.token)
  const created = audit.filter((entry) => {
    if (entry.action !== 'EXPORT_CREATED') return false
    const payload = entry.payload as { export_id?: unknown } | null
    return payload?.export_id === exported.export_id
  })
  expect(created).toHaveLength(1)

  const foreign = must(
    await call<{ items: Array<Record<string, unknown>> }>(
      'GET',
      '/api/v1/exports?object_type=SOURCE_RECORD',
      { token: other.token },
    ),
    200,
    'export as tenant B',
  )
  expect(foreign.items.some((item) => item.source_record_id === recordRef)).toBe(false)
})

test('智能体与源系统不得导出，拒绝留痕；不支持的对象类型被拒', async () => {
  const qa = await loginApi(QA)

  const agent = await call('GET', '/api/v1/exports?object_type=SOURCE_RECORD', {
    token: AGENT_TOKEN,
  })
  expect(agent.status).toBe(403)
  expect(errorCode(agent.body)).toBe('EXPORT_HUMAN_ONLY')

  const source = await call('GET', '/api/v1/exports?object_type=QUALITY_EVENT', {
    token: SOURCE_TOKEN,
  })
  expect(source.status).toBe(403)
  expect(errorCode(source.body)).toBe('EXPORT_HUMAN_ONLY')

  const unsupported = await call('GET', '/api/v1/exports?object_type=AUDIT_RECORD', {
    token: qa.token,
  })
  expect(unsupported.status).toBe(422)
  expect(errorCode(unsupported.body)).toBe('EXPORT_OBJECT_TYPE_UNSUPPORTED')

  const audit = await listAuditEntries(qa.token)
  expect(audit.filter((entry) => entry.action === 'SECURITY_EXPORT_REJECTED').length).toBeGreaterThanOrEqual(2)
})

test('证据附件可携出：导出携带字节与摘要，且不跨租户', async () => {
  const qa = await loginApi(QA)
  const other = await loginApi(TENANT_B_QA)
  const recordRef = uniqueRef('SRC-EXP-ATT')

  const record = await createSourceRecord({
    sourceSystem: 'LIMS',
    sourceRecordId: recordRef,
    occurredAt: '2026-12-01T08:00:00Z',
    payload: { record_category: 'LIMS_RESULT', product_ref: 'PROD-EXP-ATT-E2E' },
  })
  const objectId = String(record.id)
  const contentBase64 = Buffer.from('disposal evidence photo').toString('base64')

  const captured = must(
    await call<Record<string, unknown>>('POST', '/api/v1/attachments', {
      token: qa.token,
      body: {
        object_type: 'SOURCE_RECORD',
        object_id: objectId,
        kind: 'IMAGE',
        file_name: 'disposal-photo.png',
        content_type: 'image/png',
        content_base64: contentBase64,
      },
    }),
    201,
    'capture evidence',
  )

  const exported = must(
    await call<{ items: Array<Record<string, unknown>> }>(
      'GET',
      '/api/v1/exports?object_type=ATTACHMENT&limit=5000',
      { token: qa.token },
    ),
    200,
    'export evidence',
  )
  const carried = exported.items.find((item) => item.id === captured.id)
  expect(carried).toBeDefined()
  expect(carried?.content_base64).toBe(contentBase64)
  expect(carried?.content_hash).toBe(captured.content_hash)
  expect(carried?.verified).toBe(true)
  expect(carried?.object_id).toBe(objectId)

  const agent = await call('GET', '/api/v1/exports?object_type=ATTACHMENT', {
    token: AGENT_TOKEN,
  })
  expect(agent.status).toBe(403)
  expect(errorCode(agent.body)).toBe('EXPORT_HUMAN_ONLY')

  const foreign = must(
    await call<{ items: Array<Record<string, unknown>> }>(
      'GET',
      '/api/v1/exports?object_type=ATTACHMENT',
      { token: other.token },
    ),
    200,
    'export evidence as tenant B',
  )
  expect(foreign.items.some((item) => item.id === captured.id)).toBe(false)
})
