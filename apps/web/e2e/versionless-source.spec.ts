import { expect, test } from '@playwright/test'
import {
  QA,
  SOURCE_B_TOKEN,
  call,
  errorCode,
  listAuditEntries,
  loginApi,
  must,
  uniqueRef,
} from './support/api'

/**
 * 最终方案第 2 节：源版本缺失时定义可审计的变更识别方案，不伪造版本或采集时间。
 *
 * OA 不带版本号，也不属于任何其它验收用例；它由源系统 B 身份写入，所以本文件
 * 独占该源系统的契约与记录。两个 project 共用同一个数据库，因此每个用例都在
 * 写入前重新声明契约，不依赖其它用例留下的状态。
 */

const SYSTEM = 'OA'
const OCCURRED_AT = '2026-12-01T08:00:00Z'

interface VersionBody {
  id: string
  version: number
  source_version: string | null
  change_scheme: string
  change_key: string
  payload_hash: string
  occurred_at: string
}

async function declareScheme(
  token: string,
  scheme: 'SOURCE_VERSION' | 'PAYLOAD_DIGEST',
): Promise<void> {
  must(
    await call('PUT', `/api/v1/source-contracts/${SYSTEM}`, {
      token,
      body: {
        dataset: 'patrol and duty records',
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
        version_scheme: scheme,
        dry_run: false,
      },
    }),
    200,
    '约定数据契约',
  )
}

function recordBody(sourceVersion?: string): Record<string, unknown> {
  const body: Record<string, unknown> = {
    source_system: SYSTEM,
    source_record_id: uniqueRef('REC'),
    site_id: 'SITE-A',
    occurred_at: OCCURRED_AT,
    unit: 'kg',
    quantity: 480,
    payload: { sample_id: 'SAMPLE-1', result_value: 480 },
    sync_run_id: uniqueRef('RUN'),
    dry_run: false,
  }
  if (sourceVersion !== undefined) body.source_version = sourceVersion
  return body
}

async function ingest(sourceVersion?: string) {
  return call<VersionBody>('POST', '/api/v1/source-records', {
    token: SOURCE_B_TOKEN,
    body: recordBody(sourceVersion),
  })
}

test.describe('无版本源系统的变更识别', () => {
  test('未声明变更识别方案时，无版本记录必须被拒绝而不是被补造版本', async () => {
    const qa = await loginApi(QA)
    await declareScheme(qa.token, 'SOURCE_VERSION')

    for (const version of [undefined, '']) {
      const refused = await ingest(version)
      expect(refused.status, `source_version=${String(version)}`).toBe(422)
      expect(errorCode(refused.body)).toBe('SOURCE_VERSION_REQUIRED')
    }
  })

  test('声明按载荷摘要识别变更后，无版本记录可入库且可审计回放', async () => {
    const qa = await loginApi(QA)
    await declareScheme(qa.token, 'PAYLOAD_DIGEST')
    // 责任人齐备，交付包不会因为本用例新增一个无主告警的源系统。
    must(
      await call('PUT', `/api/v1/source-responsibilities/${SYSTEM}`, {
        token: qa.token,
        body: {
          dataset: 'patrol and duty records',
          master_system: SYSTEM,
          business_owner: 'qa-owner@example.test',
          interface_owner: 'interface-owner@example.test',
          access_scope: 'read duty records for SITE-A',
          quality_purpose: 'release decisions and recall evidence',
          retention_requirement: 'keep 3 years after shelf life',
          risk_level: 'HIGH',
          dry_run: false,
        },
      }),
      200,
      '登记源系统责任人',
    )

    const created = must(await ingest(), 201, '写入无版本记录')
    expect(created.source_version).toBeNull()
    expect(created.change_scheme).toBe('PAYLOAD_DIGEST')
    expect(created.change_key).toBe(created.payload_hash)
    // 采集时间仍是源系统报告的那个，没有被平台补造。
    expect(created.occurred_at).toBe(OCCURRED_AT)

    const detail = must(
      await call<{ versions: VersionBody[] }>('GET', `/api/v1/source-records/${created.id}`, {
        token: qa.token,
      }),
      200,
      '读取源记录',
    )
    expect(detail.versions).toHaveLength(1)
    expect(detail.versions[0]?.source_version).toBeNull()
    expect(detail.versions[0]?.change_scheme).toBe('PAYLOAD_DIGEST')
    expect(detail.versions[0]?.change_key).toBe(detail.versions[0]?.payload_hash)

    const audit = await listAuditEntries(qa.token)
    const entry = audit.find(
      (item) => item.action === 'SOURCE_RECORD_INGESTED' && item.object_id === created.id,
    )
    expect(entry, '入库必须留痕').toBeTruthy()
    const payload = entry?.payload as { source_version: string | null; change_scheme: string }
    expect(payload.source_version).toBeNull()
    expect(payload.change_scheme).toBe('PAYLOAD_DIGEST')
  })

  test('无版本记录的更正与删除同样不伪造版本', async () => {
    const qa = await loginApi(QA)
    await declareScheme(qa.token, 'PAYLOAD_DIGEST')

    const created = must(await ingest(), 201, '写入无版本记录')

    const corrected = must(
      await call<VersionBody>('POST', `/api/v1/source-records/${created.id}/corrections`, {
        token: qa.token,
        body: {
          occurred_at: '2026-12-02T09:00:00Z',
          unit: 'kg',
          quantity: 120,
          payload: { sample_id: 'SAMPLE-1', result_value: 120 },
          sync_run_id: uniqueRef('RUN'),
          reason: '源系统重发了更正后的记录',
          impact_assessment: {
            summary: '没有已签证据依赖该记录',
            affected_objects: [],
            requires_re_review: false,
            requires_resign: false,
          },
          dry_run: false,
        },
      }),
      201,
      '更正无版本记录',
    )
    expect(corrected.version).toBe(2)
    expect(corrected.source_version).toBeNull()
    expect(corrected.change_scheme).toBe('PAYLOAD_DIGEST')
    expect(corrected.change_key).toBe(corrected.payload_hash)

    const deleted = must(
      await call<VersionBody>('POST', `/api/v1/source-records/${created.id}/deletions`, {
        token: qa.token,
        body: {
          occurred_at: '2026-12-03T09:00:00Z',
          unit: 'kg',
          sync_run_id: uniqueRef('RUN'),
          reason: '源系统撤回了该记录',
          impact_summary: '没有质量事件依赖该记录',
          requires_re_review: false,
          requires_resign: false,
          dry_run: false,
        },
      }),
      201,
      '删除无版本记录',
    )
    expect(deleted.version).toBe(3)
    expect(deleted.source_version).toBeNull()
    expect(deleted.change_scheme).toBe('PAYLOAD_DIGEST')

    const detail = must(
      await call<{ versions: VersionBody[] }>('GET', `/api/v1/source-records/${created.id}`, {
        token: qa.token,
      }),
      200,
      '读取源记录',
    )
    expect(detail.versions).toHaveLength(3)
    for (const version of detail.versions) {
      expect(version.source_version).toBeNull()
      expect(version.change_scheme).toBe('PAYLOAD_DIGEST')
    }
  })

  test('有版本的源系统仍然必须报告版本', async () => {
    const qa = await loginApi(QA)
    await declareScheme(qa.token, 'SOURCE_VERSION')

    const created = must(await ingest('1'), 201, '写入有版本记录')
    expect(created.change_scheme).toBe('SOURCE_VERSION')
    expect(created.change_key).toBe('1')

    const refused = await call('POST', `/api/v1/source-records/${created.id}/corrections`, {
      token: qa.token,
      body: {
        occurred_at: '2026-12-02T09:00:00Z',
        unit: 'kg',
        payload: { sample_id: 'SAMPLE-1', result_value: 120 },
        sync_run_id: uniqueRef('RUN'),
        reason: '有版本的源系统不得借更正丢掉版本',
        impact_assessment: {
          summary: '没有已签证据依赖该记录',
          affected_objects: [],
          requires_re_review: false,
          requires_resign: false,
        },
        dry_run: false,
      },
    })
    expect(refused.status).toBe(422)
    expect(errorCode(refused.body)).toBe('SOURCE_VERSION_REQUIRED')
  })
})
