import { expect, test } from '@playwright/test'
import {
  DIRECTOR,
  QA,
  call,
  createSourceRecord,
  errorCode,
  listAuditEntries,
  loginApi,
  must,
  uniqueRef,
} from './support/api'

test('站点范围由租户质量负责人配置，配置后该角色读不到其他站点，且变更与拒绝都留痕', async () => {
  const director = await loginApi(DIRECTOR)
  const qa = await loginApi(QA)

  const atB = await createSourceRecord({
    sourceSystem: 'LIMS',
    sourceRecordId: uniqueRef('SRC-SCOPE-B'),
    occurredAt: '2026-12-01T08:00:00Z',
    siteId: 'SITE-B',
    payload: { record_category: 'LIMS_RESULT' },
  })
  const bId = String(atB.id)

  const before = must(
    await call<{ items: Array<Record<string, unknown>> }>(
      'GET',
      '/api/v1/source-records?limit=500',
      { token: qa.token },
    ),
    200,
    'list source records before scoping',
  )
  expect(before.items.some((item) => item.id === bId)).toBe(true)

  try {
    const scoped = must(
      await call('POST', `/api/v1/actors/${qa.actorId}/site-scope`, {
        token: director.token,
        body: {
          site_scope: ['SITE-A'],
          reason: 'E2E 站点隔离验收',
          dry_run: false,
        },
      }),
      200,
      'scope the QA actor to one site',
    )
    expect(scoped.site_scope).toEqual(['SITE-A'])

    const after = must(
      await call<{ items: Array<Record<string, unknown>> }>(
        'GET',
        '/api/v1/source-records?limit=500',
        { token: qa.token },
      ),
      200,
      'list source records after scoping',
    )
    expect(after.items.every((item) => item.site_id === 'SITE-A')).toBe(true)
    expect(after.items.some((item) => item.id === bId)).toBe(false)

    const detail = await call('GET', `/api/v1/source-records/${bId}`, { token: qa.token })
    expect(detail.status).toBe(404)

    // A scoped actor may not reconfigure any scope, not even its own.
    const refused = await call('POST', `/api/v1/actors/${qa.actorId}/site-scope`, {
      token: qa.token,
      body: { site_scope: [], reason: 'self service', dry_run: false },
    })
    expect(refused.status).toBe(403)
    expect(errorCode(refused.body)).toBe('SITE_SCOPE_ADMIN_ONLY')
  } finally {
    await call('POST', `/api/v1/actors/${qa.actorId}/site-scope`, {
      token: director.token,
      body: { site_scope: [], reason: 'E2E 站点隔离验收结束，恢复全租户', dry_run: false },
    })
  }

  const entries = await listAuditEntries(director.token)
  expect(entries.some((entry) => entry.action === 'ACTOR_SITE_SCOPE_SET')).toBe(true)
  expect(entries.some((entry) => entry.action === 'SECURITY_SITE_SCOPE_REJECTED')).toBe(true)
})
