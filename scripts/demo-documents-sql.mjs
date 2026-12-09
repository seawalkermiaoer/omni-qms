/**
 * 生成演示库的受控文件台账 SQL（citation 解析与 GET /documents 的真源）。
 *
 *   node scripts/demo-documents-sql.mjs
 *   ./.tools/postgres/pgsql/bin/psql.exe -h 127.0.0.1 -p 55432 -U qms \
 *     -d qms_demo_ivbag -v ON_ERROR_STOP=1 -f .tools/demo-documents.sql
 *
 * content_hash 用 SM3（GB/T 32905-2016）对 "doc_no:version:title" 求值，
 * 与平台审计链同一算法；这里只写演示库，不触碰用户开发库。
 * 导入无副作用，renderDocumentsSql() 仅返回SQL；直接运行才写文件。
 */
import { writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { DOCUMENTS } from './demo-ivbag-data.mjs'
import { sm3Hex } from './demo-sm3.mjs'

const TENANT = '11111111-1111-1111-1111-111111111111'

/** 生效日期：SOP-ST-005直接使用数据模块中与DMS事实共用的日期，避免双重维护。 */
const EFFECTIVE_AT = {
  'QM-2026/C.0': '2026-01-05T00:00:00Z',
  'SOP-QA-001/V3.0': '2026-03-01T00:00:00Z',
  'SOP-QA-004/V2.1': '2026-02-10T00:00:00Z',
  'SOP-QA-007/V2.0': '2026-04-01T00:00:00Z',
  'SOP-QA-009/V2.2': '2026-05-06T00:00:00Z',
  'SOP-QA-012/V3.1': '2026-06-01T00:00:00Z',
  'SOP-PR-010/V4.0': '2026-09-20T00:00:00Z',
  'SOP-PR-014/V2.3': '2026-07-15T00:00:00Z',
  'SOP-QC-021/V2.0': '2026-03-20T00:00:00Z',
  'SOP-QC-022/V2.1': '2026-04-18T00:00:00Z',
  'SOP-QC-025/V1.4': '2026-02-25T00:00:00Z',
  'SOP-EQ-003/V3.0': '2026-08-10T00:00:00Z',
  'SOP-EQ-007/V2.0': '2026-06-20T00:00:00Z',
  'VAL-ST-2026-01/V1.0': '2026-09-10T00:00:00Z',
  'VAL-PK-2026-02/V1.0': '2026-09-28T00:00:00Z',
  'SOP-LB-002/V3.0': '2026-10-01T00:00:00Z',
  'SOP-LB-002/V2.0': '2025-05-01T00:00:00Z',
}
const SUPERSEDED_UNTIL = {
  'SOP-LB-002/V2.0': '2026-10-01T00:00:00Z',
}

const q = (value) => (value === null || value === undefined ? 'NULL' : `'${String(value).replace(/'/g, "''")}'`)

export function renderDocumentsSql() {
  const lines = [
    '-- 演示库受控文件台账（南通瑞康医用高分子有限公司，全部虚构）',
    '-- 由 scripts/demo-documents-sql.mjs 生成，content_hash = SM3(doc_no:version:title)',
    'BEGIN;',
    `SET LOCAL app.tenant_id = '${TENANT}';`,
    '-- 移除 seed 留下的合成冷链文件（仅演示租户 A）',
    `DELETE FROM controlled_documents WHERE tenant_id = '${TENANT}' AND doc_no IN ('SOP-QA-001','SOP-QA-002','SOP-QA-003') AND title LIKE 'Synthetic%';`,
  ]

  let index = 0
  for (const doc of DOCUMENTS) {
    index += 1
    const id = `cccc0000-0000-0000-0000-${String(index).padStart(12, '0')}`
    const key = `${doc.doc_no}/${doc.version}`
    const effectiveAt = doc.status === 'DRAFT' ? null : (doc.effective_at ?? EFFECTIVE_AT[key] ?? null)
    const until = doc.superseded_until ?? SUPERSEDED_UNTIL[key] ?? null
    const hash = sm3Hex(`${doc.doc_no}:${doc.version}:${doc.title}`)
    if (doc.governance_gap) lines.push(`-- ${doc.governance_gap}`)
    lines.push(
      `INSERT INTO controlled_documents (id, tenant_id, doc_no, title, version, status, category, content_hash, applicable, applicable_from, applicable_until, effective_at) VALUES (` +
        `${doc.doc_no === 'QM-2026' ? 'gen_random_uuid()' : q(id)}, ${q(TENANT)}, ${q(doc.doc_no)}, ${q(doc.title)}, ${q(doc.version)}, ${q(doc.status)}, ${q(doc.category)}, ${q(hash)}, TRUE, ` +
        `${q(effectiveAt)}, ${q(until)}, ${q(effectiveAt)}) ON CONFLICT (tenant_id, doc_no, version) DO UPDATE SET title = EXCLUDED.title, status = EXCLUDED.status, category = EXCLUDED.category, content_hash = EXCLUDED.content_hash, applicable_from = EXCLUDED.applicable_from, applicable_until = EXCLUDED.applicable_until, effective_at = EXCLUDED.effective_at;`,
    )
  }
  lines.push('COMMIT;')
  return lines.join('\n') + '\n'
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  writeFileSync(new URL('../.tools/demo-documents.sql', import.meta.url), renderDocumentsSql(), 'utf8')
  console.log(`已生成 .tools/demo-documents.sql：${DOCUMENTS.length} 份受控文件`)
}
