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

const evidenceBytes = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x44, 0x49])

function uploadBody(objectId: string, overrides: Record<string, unknown> = {}) {
  return {
    object_type: 'SOURCE_RECORD',
    object_id: objectId,
    kind: 'IMAGE',
    file_name: 'disposal-photo.png',
    content_type: 'image/png',
    content_base64: evidenceBytes.toString('base64'),
    ...overrides,
  }
}

async function sourceRecordForEvidence() {
  const created = await createSourceRecord({
    sourceSystem: 'LIMS',
    sourceRecordId: uniqueRef('SRC-ATT'),
    occurredAt: '2026-12-01T08:00:00Z',
    payload: { record_category: 'LIMS_RESULT', product_ref: 'PROD-ATT-E2E' },
  })
  return String(created.id)
}

test('处置证据图片可采集、读回字节一致、摘要复核通过并进入审计链', async () => {
  const qa = await loginApi(QA)
  const objectId = await sourceRecordForEvidence()

  const created = must(
    await call<Record<string, unknown>>('POST', '/api/v1/attachments', {
      token: qa.token,
      body: uploadBody(objectId),
    }),
    201,
    'capture attachment',
  )
  expect(created.object_id).toBe(objectId)
  expect(created.kind).toBe('IMAGE')
  expect(created.size_bytes).toBe(evidenceBytes.length)
  expect(String(created.content_hash)).toHaveLength(64)
  expect(created.captured_by_actor_id).toBe(qa.actorId)

  const attachmentId = String(created.id)

  const content = must(
    await call<Record<string, unknown>>('GET', `/api/v1/attachments/${attachmentId}/content`, {
      token: qa.token,
    }),
    200,
    'read attachment content',
  )
  expect(content.verified).toBe(true)
  expect(content.content_hash).toBe(created.content_hash)
  expect(Buffer.from(String(content.content_base64), 'base64').equals(evidenceBytes)).toBe(true)

  const listed = must(
    await call<{ items: Array<Record<string, unknown>> }>(
      'GET',
      `/api/v1/attachments?object_type=SOURCE_RECORD&object_id=${objectId}`,
      { token: qa.token },
    ),
    200,
    'list attachments',
  )
  expect(listed.items.map((item) => item.id)).toContain(attachmentId)

  const audit = await listAuditEntries(qa.token)
  const captured = audit.filter(
    (entry) => entry.action === 'ATTACHMENT_CAPTURED' && entry.object_id === attachmentId,
  )
  expect(captured).toHaveLength(1)
})

test('另一租户、智能体与源系统都既不能读取也不能采集证据', async () => {
  const qa = await loginApi(QA)
  const other = await loginApi(TENANT_B_QA)
  const objectId = await sourceRecordForEvidence()

  const created = must(
    await call<Record<string, unknown>>('POST', '/api/v1/attachments', {
      token: qa.token,
      body: uploadBody(objectId),
    }),
    201,
    'capture attachment',
  )
  const attachmentId = String(created.id)

  const detail = await call('GET', `/api/v1/attachments/${attachmentId}`, { token: other.token })
  expect(detail.status).toBe(404)
  expect(errorCode(detail.body)).toBe('ATTACHMENT_NOT_FOUND')

  const content = await call('GET', `/api/v1/attachments/${attachmentId}/content`, {
    token: other.token,
  })
  expect(content.status).toBe(404)
  expect(errorCode(content.body)).toBe('ATTACHMENT_NOT_FOUND')

  const listed = must(
    await call<{ items: Array<Record<string, unknown>> }>(
      'GET',
      `/api/v1/attachments?object_type=SOURCE_RECORD&object_id=${objectId}`,
      { token: other.token },
    ),
    200,
    'list attachments as tenant B',
  )
  expect(listed.items).toHaveLength(0)

  const intruder = await call('POST', '/api/v1/attachments', {
    token: other.token,
    body: uploadBody(objectId, { file_name: 'intruder.png' }),
  })
  expect(intruder.status).toBe(404)
  expect(errorCode(intruder.body)).toBe('ATTACHMENT_OBJECT_NOT_FOUND')

  const agent = await call('POST', '/api/v1/attachments', {
    token: AGENT_TOKEN,
    body: uploadBody(objectId, { file_name: 'agent.png' }),
  })
  expect(agent.status).toBe(403)
  expect(errorCode(agent.body)).toBe('AGENT_NOT_PERMITTED')

  const source = await call('POST', '/api/v1/attachments', {
    token: SOURCE_TOKEN,
    body: uploadBody(objectId, { file_name: 'lims.png' }),
  })
  expect(source.status).toBe(403)
  expect(errorCode(source.body)).toBe('ATTACHMENT_HUMAN_ONLY')
})

test('缺名、未知类别与损坏内容的证据被拒，且不留存任何附件', async () => {
  const qa = await loginApi(QA)
  const objectId = await sourceRecordForEvidence()

  const nameless = await call('POST', '/api/v1/attachments', {
    token: qa.token,
    body: uploadBody(objectId, { file_name: '   ' }),
  })
  expect(nameless.status).toBe(422)
  expect(errorCode(nameless.body)).toBe('ATTACHMENT_FILENAME_REQUIRED')

  const unknownKind = await call('POST', '/api/v1/attachments', {
    token: qa.token,
    body: uploadBody(objectId, { kind: 'AUDIO', file_name: 'clip.mp3' }),
  })
  expect(unknownKind.status).toBe(422)
  expect(errorCode(unknownKind.body)).toBe('ATTACHMENT_KIND_UNKNOWN')

  const broken = await call('POST', '/api/v1/attachments', {
    token: qa.token,
    body: uploadBody(objectId, { content_base64: '!!! not base64 !!!' }),
  })
  expect(broken.status).toBe(422)
  expect(errorCode(broken.body)).toBe('ATTACHMENT_CONTENT_INVALID')

  const listed = must(
    await call<{ items: Array<Record<string, unknown>> }>(
      'GET',
      `/api/v1/attachments?object_type=SOURCE_RECORD&object_id=${objectId}`,
      { token: qa.token },
    ),
    200,
    'list attachments after refusals',
  )
  expect(listed.items).toHaveLength(0)
})
