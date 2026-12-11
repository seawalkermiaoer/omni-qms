/**
 * 把模拟输液袋企业（南通瑞康医用高分子有限公司，全部虚构）灌入隔离演示库。
 *
 * 只走平台公开 API，与 e2e 同一口径：源系统事实由 SYSTEM 令牌写入，QMS 判断
 * 由人工身份签署，控制指令经 Outbox 下发并取得源系统回执后才算核实。
 *
 *   node scripts/seed-demo-ivbag.mjs
 *
 * 前置：DEMO_DATABASE_NAME 指向 prepare-demo-ivbag.mjs 新建的隔离库，
 *       DEMO_API_BASE_URL 指向连接该库的本地演示 API（不得使用8080）。
 */
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { writeFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { seedKey, demoClock, commandDeadline, mappedFieldPaths, assertDemoTarget, demoPostgresEnv, verifyDemoIdentity, verifyDemoResults } from './demo-seed-safety.mjs'
import {
  COMPANY,
  SOURCE_SYSTEMS,
  PRODUCTS,
  MATERIALS,
  SUPPLIERS,
  CUSTOMERS,
  LOTS,
  GENEALOGY_LOTS,
  GENEALOGY_EDGES,
  GENEALOGY_COMPONENT_EDGES,
  STERILIZATION_CYCLES,
  SHIPMENTS,
  FINISHED_INVENTORY,
  INSPECTIONS,
  MES_FACTS,
  EVENTS,
  PERSONNEL_EVENTS,
  DOCUMENTS,
  INSPECTION_SPECS,
  TRAININGS,
  CHANGES,
  RISKS,
  AUDITS,
  CONTRACT_MANUFACTURING,
  RECALL,
  EXTRA_FACTS,
  DUTY_FACTS,
  RETENTION,
} from './demo-ivbag-data.mjs'

const BASE = (process.env.DEMO_API_BASE_URL ?? 'http://127.0.0.1:8082').replace(/\/$/, '')
const DATABASE = process.env.DEMO_DATABASE_NAME
assertDemoTarget(BASE, DATABASE)
const ROOT = fileURLToPath(new URL('../', import.meta.url))
const PSQL = fileURLToPath(new URL('../.tools/postgres/pgsql/bin/psql.exe', import.meta.url))
const databaseEnv = { ...demoPostgresEnv(), PGDATABASE: DATABASE, PGOPTIONS: '-c default_transaction_read_only=on' }
const readDatabase = sql => execFileSync(PSQL, ['-XAt', '-v', 'ON_ERROR_STOP=1', '-c', sql], {
  encoding: 'utf8', env: databaseEnv,
}).trim()
assert.equal(readDatabase("SELECT count(*) FROM tenants WHERE code = 'RK-IVBAG' AND is_demo = true AND id = '11111111-1111-1111-1111-111111111111'"), '1', 'isolated demo identity not prepared')
assert.equal(readDatabase("SELECT count(*) FROM idempotency_keys WHERE key NOT LIKE 'ivbag-%'"), '0', 'legacy or manually modified demo: prepare a new isolated database instead of duplicating records')
const healthResponse = await fetch(`${BASE}/health`, { redirect: 'error' })
assert.equal(healthResponse.status, 200)
assert.ok(['development', 'test'].includes((await healthResponse.json()).env), 'refusing production API')
const AGENT_TOKEN = process.env.QMS_AGENT_TOKEN ?? 'test-agent-token-000000000001'
const SOURCE_A = process.env.QMS_SOURCE_TOKEN ?? 'test-source-token-000000000001'
const SOURCE_B = process.env.QMS_SOURCE_B_TOKEN ?? 'test-source-b-token-00000000001'

const databaseIdentity = JSON.parse(readDatabase("SELECT json_build_object('id', id, 'tenant_id', tenant_id, 'doc_no', doc_no, 'version', version, 'content_hash', content_hash) FROM controlled_documents WHERE tenant_id = '11111111-1111-1111-1111-111111111111' AND doc_no = 'QM-2026' AND version = 'C.0'"))
await verifyDemoIdentity(BASE, databaseIdentity, SOURCE_A)

const PEOPLE = {
  qa: { company_name: COMPANY.name, email: 'qa@example.test', password: 'QaPass123!' },
  director: { company_name: COMPANY.name, email: 'director@example.test', password: 'Director456!' },
  operator: { company_name: COMPANY.name, email: 'operator@example.test', password: 'Operator789!' },
}

const BOUNDARY = '2026-11-30T00:00:00Z'
const NOW = demoClock(`${ROOT}/.tools/${DATABASE}-clock.json`)
const INCREMENTAL_END = new Date(NOW.getTime() + 1000).toISOString()
const limitations = [
  '仅模拟源系统事实与回执；未连接真实ERP/MES/WMS，不代表实际执行或交付验收。',
  '医疗器械召回与委托生产保留为ERP源事实；当前专用接口含食品规则，不用于器械合规计时、法定报告或责任认定。',
  'CAPA多批/多日有效性证据不足，相关事件保持未关闭。',
  '向上物料谱系不等于客户流向覆盖，客户发运链以ERP源事实核对。',
]

const report = []
const failures = []
const note = (line) => {
  report.push(line)
  console.log(line)
}
const isoDays = (days) => new Date(NOW.getTime() + days * 86_400_000).toISOString()

async function call(method, path, { token, body, key, headers } = {}) {
  const h = { ...(headers ?? {}) }
  if (token) h.Authorization = `Bearer ${token}`
  if (method !== 'GET') {
    h['Idempotency-Key'] = seedKey(method, path, key)
  }
  if (body !== undefined) h['Content-Type'] = 'application/json'
  const res = await fetch(`${BASE}/api/v1${path}`, {
    method,
    redirect: 'error',
    headers: h,
    body: body === undefined ? undefined : JSON.stringify(body),
  })
  const text = await res.text()
  let parsed = null
  try {
    parsed = text === '' ? null : JSON.parse(text)
  } catch {
    parsed = { raw: text.slice(0, 400) }
  }
  return { status: res.status, body: parsed }
}

const codeOf = (body) => body?.code ?? body?.error?.code ?? 'UNKNOWN'

function must(res, expected, label) {
  if (res.status !== expected) {
    throw new Error(`${label}: expected ${expected}, got ${res.status} ${codeOf(res.body)}`)
  }
  return res.body
}

/** 记录失败但继续，用于外围能力，最后在汇报中如实列出。 */
async function soft(label, fn) {
  try {
    return await fn()
  } catch (error) {
    failures.push(`${label}: ${error.message}`)
    note(`  ! ${label} 失败：${error.message.slice(0, 300)}`)
    return null
  }
}

const post = (path, token, body, key) => call('POST', path, { token, body, key })
const put = (path, token, body, key) => call('PUT', path, { token, body, key })
const get = (path, token) => call('GET', path, { token })

const tokenFor = (system) =>
  ['LIMS', 'WMS', 'MES'].includes(system) ? SOURCE_A : SOURCE_B

/**
 * 审计哈希链的规范化形式拒绝浮点数（canonical.rs），因此小数测量值以文本
 * 连同单位记录——与基因谱系边同一口径。整数值保持数字。
 */
function canonicalSafe(value) {
  if (Array.isArray(value)) return value.map(canonicalSafe)
  if (value && typeof value === 'object') {
    return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, canonicalSafe(v)]))
  }
  if (typeof value === 'number' && !Number.isInteger(value)) return String(value)
  return value
}

// ---------------------------------------------------------------- 事实装配

/** 每条源事实：system / id / occurred_at / site_id / payload / link（关联事件）。 */
const facts = []
const addFact = (system, id, occurredAt, payload, siteId = 'SITE-NT01', link = null) => {
  facts.push({ system, id, occurred_at: occurredAt, site_id: siteId, payload, link })
}

const INSPECTION_LINK = {
  'LIMS-FP-261110-04': 'E1',
  'LIMS-FP-261116-05': 'E1',
  'LIMS-FP-261116-06': 'E1',
  'LIMS-FP-261128-02': 'E2',
  'LIMS-WATER-261115-02': 'E4',
}
const MES_LINK = {
  'MES-SEAL-261125-01': 'E3',
  'MES-LEAK-261125-02': 'E3',
  'MES-FILL-261118-01': 'E7',
  'EO-261120-01': 'E2',
}

for (const item of INSPECTIONS) {
  addFact(
    'LIMS',
    item.id,
    item.occurred_at,
    {
      kind: 'INSPECTION_RESULT',
      test_code: item.test_code,
      name: item.name,
      method: item.method,
      spec_version: item.spec_version,
      status: item.status,
      value: item.value === null ? '待最终结论' : String(item.value),
      limit: item.limit,
      unit: item.unit,
      lot_ref: item.lot_ref,
      ...(item.detail ? { detail: item.detail } : {}),
      ...(item.retest_of ? { retest_of: item.retest_of } : {}),
      ...(item.retest_reason ? { retest_reason: item.retest_reason } : {}),
      ...(item.approved_by ? { approved_by: item.approved_by } : {}),
    },
    'SITE-NT01',
    INSPECTION_LINK[item.id] ?? null,
  )
}

for (const item of MES_FACTS) {
  addFact(
    'MES',
    item.id,
    item.occurred_at,
    { kind: item.kind, lot_ref: item.lot_ref, abnormal: item.abnormal, ...(item.detail ? { detail: item.detail } : {}), ...item.payload },
    'SITE-NT01',
    MES_LINK[item.id] ?? null,
  )
}

for (const cycle of STERILIZATION_CYCLES) {
  addFact(
    'MES',
    cycle.lot_ref,
    cycle.occurred_at,
    {
      kind: 'STERILIZATION_CYCLE',
      lot_ref: cycle.lot_ref,
      product_ref: cycle.product_ref,
      quantity: cycle.quantity,
      unit: cycle.unit,
      ...cycle.cycle,
    },
    cycle.site_id,
    MES_LINK[cycle.lot_ref] ?? null,
  )
}

for (const lot of LOTS.filter((l) => l.kind === 'FINISHED' || l.kind === 'INTERMEDIATE')) {
  addFact(
    'MES',
    `MES-BATCH-${lot.lot_ref}`,
    lot.occurred_at,
    {
      kind: 'BATCH_RECORD',
      lot_ref: lot.lot_ref,
      product_ref: lot.product_ref,
      quantity: lot.quantity,
      unit: lot.unit,
      site_id: lot.site_id,
      ...(lot.expiry ? { expiry_at: lot.expiry } : {}),
      ...(lot.udi ? { udi: lot.udi } : {}),
      ...(lot.hold ? { hold_note: lot.hold } : {}),
    },
    lot.site_id,
  )
}

for (const lot of LOTS.filter((l) => l.kind === 'RAW')) {
  addFact(
    'WMS',
    `WMS-LOT-${lot.lot_ref}`,
    lot.occurred_at,
    {
      kind: 'INVENTORY_LOT',
      lot_ref: lot.lot_ref,
      material_ref: lot.material,
      quantity: lot.quantity,
      unit: lot.unit,
      supplier_lot_ref: lot.supplier_lot,
      site_id: lot.site_id,
      ...(lot.iqc ? { iqc_status: lot.iqc, iqc_reason: lot.iqc_reason } : {}),
    },
    lot.site_id,
  )
}

for (const stock of FINISHED_INVENTORY) {
  addFact('WMS', `WMS-FG-${stock.lot_ref}`, stock.as_of,
    { kind: 'FINISHED_INVENTORY', simulated: true, ...stock }, stock.site_id)
}

addFact('WMS', 'WMS-SNAP-261205-01', '2026-12-05T22:00:00Z', {
  kind: 'STOCK_SNAPSHOT',
  snapshot_date: '2026-12-05',
  lot_count: LOTS.filter((l) => l.kind !== 'STERILIZATION').length,
  held_lots: LOTS.filter((l) => l.hold).map((l) => l.lot_ref),
  warehouse: '南通一厂成品库 / 二厂半成品库',
  counted_by: '孙浩',
})

PRODUCTS.forEach((p) =>
  addFact('ERP', `ERP-PROD-${p.product_ref}`, '2026-09-01T01:00:00Z', {
    kind: 'PRODUCT_MASTER',
    product_ref: p.product_ref,
    name: p.name,
    spec: p.spec,
    udi_di: p.udi_di,
    shelf_life_months: p.shelf_life_months,
    registration_no: COMPANY.license.registration,
  }),
)

MATERIALS.forEach((m) =>
  addFact('ERP', `ERP-MAT-${m.material_ref}`, '2026-09-01T01:10:00Z', {
    kind: 'MATERIAL_MASTER',
    material_ref: m.material_ref,
    name: m.name,
    supplier: m.supplier,
    unit: m.unit,
    spec: m.spec,
  }),
)

SUPPLIERS.forEach((s, i) =>
  addFact('ERP', `ERP-SUP-${String(i + 1).padStart(2, '0')}`, '2026-09-01T01:20:00Z', {
    kind: 'SUPPLIER_MASTER',
    party_name: s.party_name,
    party_type: s.party_type,
    scope: s.scope,
    audit: s.audit,
    license: s.license,
  }),
)

CUSTOMERS.forEach((c, i) =>
  addFact('ERP', `ERP-CUS-${String(i + 1).padStart(2, '0')}`, '2026-09-01T01:30:00Z', {
    kind: 'CUSTOMER_MASTER',
    party_name: c.party_name,
    party_type: c.party_type,
    scope: c.scope,
  }),
)

for (const s of SHIPMENTS) {
  addFact('ERP', `ERP-SHIP-${s.order}`, s.occurred_at, {
    kind: 'SALES_DELIVERY',
    order: s.order,
    lot_ref: s.lot_ref,
    customer: s.customer,
    quantity: s.quantity,
    unit: s.unit,
  })
}

for (const f of CONTRACT_MANUFACTURING.agreement_facts) {
  addFact('ERP', f.id, f.occurred_at, { kind: f.kind, ...f.payload })
}
addFact('ERP', 'ERP-RECALL-IVB-261120-03', RECALL.quantities.as_of, {
  kind: 'MEDICAL_DEVICE_RECALL_SNAPSHOT',
  ...RECALL,
  simulated: true,
  compliance_assessment: 'NOT_EVALUATED',
}, 'SITE-NT01', RECALL.event_key)

for (const d of DOCUMENTS) {
  addFact('DMS', `DMS-DOC-${d.doc_no}-${d.version}`, '2026-12-06T00:00:00Z', {
    kind: 'DOCUMENT_VERSION',
    doc_no: d.doc_no,
    title: d.title,
    version: d.version,
    category: d.category,
    status: d.status,
  })
}

for (const f of EXTRA_FACTS.filter((x) => x.system !== 'OA')) {
  addFact(f.system, f.id, f.occurred_at, { kind: f.kind, ...f.payload })
}

for (const t of TRAININGS) {
  addFact(
    'LMS',
    `LMS-TR-${t.employee_ref}-${t.course_ref}`,
    t.assessed_at ?? '2026-11-28T00:00:00Z',
    {
      kind: 'TRAINING_RECORD',
      employee_ref: t.employee_ref,
      employee_name: t.employee_name,
      post: t.post,
      course_ref: t.course_ref,
      course_name: t.course_name,
      training_status: t.status,
      ...(t.assessed_at ? { assessed_at: t.assessed_at } : {}),
      ...(t.assessment_ref ? { assessment_ref: t.assessment_ref } : {}),
      ...(t.score === null ? {} : { score: t.score }),
      ...(t.note ? { note: t.note } : {}),
    },
  )
}

DUTY_FACTS.forEach((d, i) => {
  const status = d.result === 'DONE' ? 'COMPLETED' : d.result
  const performedAt =
    status === 'LATE' ? '2026-12-05T02:00:00Z' : status === 'MISSED' ? null : `${d.date}T08:30:00Z`
  addFact(
    'OA',
    `OA-DUTY-${d.date}-${String(i + 1).padStart(2, '0')}`,
    performedAt ?? `${d.date}T10:00:00Z`,
    {
      kind: 'DUTY_CHECK',
      duty_type: d.duty,
      duty_status: status,
      post: d.post,
      owner_name: d.owner,
      due_at: `${d.date}T09:00:00Z`,
      ...(performedAt ? { performed_at: performedAt, performed_by: d.owner, signed_by: d.owner } : {}),
      items: d.items,
      ...(d.evidence ? { evidence_ref: d.evidence } : {}),
      ...(d.note ? { note: d.note } : {}),
    },
  )
})

/** 围堵回执事实：源系统确认实际冻结状态。 */
for (const ev of EVENTS.filter((e) => e.hold)) {
  addFact(
    ev.hold.system,
    `${ev.hold.system}-HOLD-${ev.key}`,
    NOW.toISOString(),
    {
      kind: 'HOLD_CONFIRMATION',
      simulated: true,
      lot_ref: ev.hold.target,
      held: true,
      quantity: ev.hold.quantity,
      unit: LOTS.find(lot => lot.lot_ref === ev.hold.target)?.unit ?? '取水点',
      hold_reason: ev.hold.reason,
      command_id: `CMD-${ev.key}-01`,
      confirmed_by: ev.hold.system === 'WMS' ? '孙浩' : '何军',
      stock_status: 'HELD',
    },
    'SITE-NT01',
    ev.key,
  )
}

const triggerIds = new Set(EVENTS.map((e) => e.inspection).filter(Boolean))
const phaseA = facts.filter((f) => !f.link)
const phaseC = facts.filter((f) => f.link)

// ---------------------------------------------------------------- 主流程

const sessions = {}
for (const [role, cred] of Object.entries(PEOPLE)) {
  const body = must(
    await post('/auth/login', undefined, cred, `login-${role}`),
    200,
    `login ${role}`,
  )
  sessions[role] = {
    token: body.token,
    actorId: body.actor.id,
    tenantId: body.actor.tenant_id,
    password: cred.password,
    name: body.actor.display_name,
  }
}
const qa = sessions.qa
const director = sessions.director
const identity = must(await get('/auth/me', qa.token), 200, 'demo identity')
assert.match(identity.session_id, /^[0-9a-f-]{36}$/)
assert.equal(readDatabase(`SELECT count(*) FROM sessions WHERE id = '${identity.session_id}' AND tenant_id = '11111111-1111-1111-1111-111111111111'`), '1', 'API is not connected to the verified demo database')
writeFileSync(`${ROOT}/.tools/${DATABASE}-report.json`, JSON.stringify({ status: 'RUNNING', database: DATABASE, at: new Date().toISOString(), productionReady: false }))
note(`登录：${Object.values(sessions).map((s) => s.name).join(' / ')}（租户 ${qa.tenantId}）`)

const sourceUuid = {}
async function writeFact(fact, objectId) {
  const payload = canonicalSafe({ ...fact.payload })
  if (typeof payload.retest_of === 'string' && sourceUuid[payload.retest_of]) {
    payload.retest_of = sourceUuid[payload.retest_of]
  }
  const body = {
    source_system: fact.system,
    source_record_id: fact.id,
    source_version: '1',
    site_id: fact.site_id,
    occurred_at: fact.occurred_at,
    unit: '条',
    quantity: 1,
    payload,
    sync_run_id: runIdFor(fact),
    object_type: 'QUALITY_EVENT',
    dry_run: false,
  }
  if (objectId) body.object_id = objectId
  const res = await post('/source-records', tokenFor(fact.system), body, `src-${fact.id}`)
  const record = must(res, 201, `source record ${fact.id}`)
  sourceUuid[fact.id] = String(record.id)
  return record
}

const runIds = {}
function runIdFor(fact) {
  const historical = new Date(fact.occurred_at) < new Date(BOUNDARY)
  const key = `${fact.system}-${historical ? 'H' : 'I'}`
  if (!runIds[key]) runIds[key] = `SYNC-${fact.system}-${historical ? 'HIST-2026' : 'INC-261206'}`
  return runIds[key]
}

// 1. 治理：责任矩阵、数据契约、新鲜度、拦截能力
const CONTRACT_REQUIRED = {
  LIMS: [
    { path: 'test_code', kind: 'TEXT' },
    { path: 'status', kind: 'TEXT' },
    { path: 'spec_version', kind: 'TEXT' },
    { path: 'value', kind: 'TEXT' },
  ],
  MES: [
    { path: 'lot_ref', kind: 'TEXT' },
    { path: 'kind', kind: 'TEXT' },
  ],
  WMS: [{ path: 'kind', kind: 'TEXT' }],
  ERP: [{ path: 'kind', kind: 'TEXT' }],
  DMS: [{ path: 'doc_no', kind: 'TEXT' }],
  HR: [{ path: 'subject_ref', kind: 'TEXT' }],
  LMS: [
    { path: 'employee_ref', kind: 'TEXT' },
    { path: 'course_ref', kind: 'TEXT' },
  ],
  OA: [
    { path: 'duty_type', kind: 'TEXT' },
    { path: 'duty_status', kind: 'TEXT' },
  ],
}
const MAX_AGE = {
  LIMS: 259_200,
  MES: 172_800,
  WMS: 172_800,
  ERP: 604_800,
  DMS: 604_800,
  HR: 2_592_000,
  LMS: 2_592_000,
  OA: 604_800,
}

for (const sys of SOURCE_SYSTEMS) {
  const mapped = [
    ...new Set(
      facts
        .filter((f) => f.system === sys.system)
        .flatMap((f) => mappedFieldPaths(f.payload)),
    ),
  ]
  must(
    await put(
      `/source-responsibilities/${sys.system}`,
      director.token,
      {
        dataset: sys.dataset,
        master_system: sys.system,
        business_owner: sys.business_owner,
        interface_owner: sys.interface_owner,
        access_scope: '只读同步至质量平台，平台不回写源系统数据库',
        quality_purpose: '质量判断与证据留存：检验、工艺、库存、资质、履职与文件版本',
        retention_requirement: RETENTION.basis,
        risk_level: sys.risk_level,
        dry_run: false,
      },
      `resp-${sys.system}`,
    ),
    200,
    `responsibility ${sys.system}`,
  )
  must(
    await put(
      `/source-contracts/${sys.system}`,
      director.token,
      {
        dataset: sys.dataset,
        risk_level: sys.risk_level,
        required_fields: CONTRACT_REQUIRED[sys.system],
        mapped_fields: mapped,
        // 关闭门禁评估契约时不带 sync_run_id，DECLARED_RECORDS 的分母永远未知；
        // 条数完整性由同步运行对账单独把关，这里按已入库记录计分。
        denominator: 'INGESTED_RECORDS',
        minimum_completeness_bps: 10_000,
        max_age_seconds: MAX_AGE[sys.system],
        version_scheme: 'SOURCE_VERSION',
        dry_run: false,
      },
      `contract-${sys.system}`,
    ),
    200,
    `contract ${sys.system}`,
  )
  must(
    await put(
      `/source-freshness/${sys.system}`,
      director.token,
      { max_age_seconds: MAX_AGE[sys.system] },
      `fresh-${sys.system}`,
    ),
    200,
    `freshness ${sys.system}`,
  )
}
note(`治理：8 个源系统的责任矩阵 / 数据契约 / 新鲜度策略已登记`)

limitations.push('源系统并发拦截能力尚未验证，不登记虚构ATOMIC测试报告，不承诺拦截发货。')

// 2. 阶段 A：主数据与触发事实
for (const fact of phaseA) await writeFact(fact)
note(`源事实（第一批）：${phaseA.length} 条写入（主数据、检验触发、工艺、库存、培训、履职）`)

// 3. 事件
const eventIds = {}
const eventSource = {}
for (const ev of EVENTS) {
  if (ev.origin === 'AI_DRAFT') continue
  const trigger = sourceUuid[ev.inspection]
  if (!trigger) throw new Error(`missing trigger record for ${ev.key}: ${ev.inspection}`)
  const body = must(
    await post(
      '/events/from-source',
      tokenFor('LIMS'),
      {
        source_record_id: trigger,
        rule_id: ev.rule_id,
        severity: ev.severity,
        title: ev.title,
        description: ev.description,
        dry_run: false,
      },
      `event-${ev.key}`,
    ),
    201,
    `event ${ev.key}`,
  )
  eventIds[ev.key] = String(body.id)
  eventSource[ev.key] = trigger
}

// AI 草稿（E6）：引用真实受控文件，人工确认后才成为正式事件
const documents = must(await get('/documents', qa.token), 200, 'list documents').items
const cited = documents.find(
  (d) => d.doc_no === EVENTS.find((e) => e.key === 'E6').cite_doc.doc_no && d.version === 'V3.0',
)
if (!cited) throw new Error('SOP-LB-002 V3.0 未在 controlled_documents 中，先执行 demo-documents.sql')
const e6 = EVENTS.find((e) => e.key === 'E6')
const draft = must(
  await post(
    '/events/drafts',
    AGENT_TOKEN,
    {
      title: e6.title,
      description: e6.description,
      severity: e6.severity,
      site_id: e6.site_id,
      citations: [
        {
          ref_type: 'CONTROLLED_DOCUMENT',
          ref_id: String(cited.id),
          version: cited.version,
          quote: e6.cite_doc.quote,
        },
      ],
      source_refs: [{ ref_type: 'SOURCE_RECORD_VERSION', ref_id: sourceUuid[e6.dms], version: '1' }],
      ai_generation: {
        model: 'SIMULATED-FIXTURE-NO-MODEL-EXECUTED',
        prompt_version: 'SIMULATED-NOT-AN-AI-RUN',
        input: `DMS 版本核查事实 DMS-VER-261202-01：包装工位 PB-02 领用 SOP-LB-002 V2.0（2026-10-01 废止），涉及批 IVB-261125-01 约 9000 袋`,
        rag_slices: [
          {
            source: `controlled_document:${cited.doc_no} ${cited.version}`,
            text: e6.cite_doc.quote,
          },
        ],
      },
      dry_run: false,
    },
    'event-E6',
  ),
  201,
  'agent draft E6',
)
eventIds.E6 = String(draft.id)

// 人员资质与履职事件：HR 上岗证过期、OA 履职缺失
for (const ev of PERSONNEL_EVENTS) {
  const trigger = sourceUuid[ev.fact]
  if (!trigger) throw new Error(`missing trigger record for ${ev.key}: ${ev.fact}`)
  const body = must(
    await post(
      '/events/from-source',
      tokenFor(ev.system),
      {
        source_record_id: trigger,
        rule_id: ev.rule_id,
        severity: ev.severity,
        title: ev.title,
        description: ev.description,
        dry_run: false,
      },
      `event-${ev.key}`,
    ),
    201,
    `event ${ev.key}`,
  )
  eventIds[ev.key] = String(body.id)
  eventSource[ev.key] = trigger
  note(
    `事件 ${ev.key}（${ev.system} ${ev.rule_id}）：subject_ref=${body.subject_ref ?? '无'} subject_actor_id=${body.subject_actor_id ?? '未匹配账号'}`,
  )
}
note(`事件：7 起由确定性规则从 LIMS 事实触发，2 起从 HR/OA 事实触发，1 起为智能体草稿（待人工确认）`)

// 4. 阶段 C：与事件关联的证据（复检、工艺偏离、围堵回执）
for (const fact of phaseC) await writeFact(fact, eventIds[fact.link])
note(`源事实（第二批）：${phaseC.length} 条关联证据写入（含复检与源系统冻结回执）`)

// 5. 同步对账
const runSummary = []
for (const sys of SOURCE_SYSTEMS) {
  for (const historical of [true, false]) {
    const group = facts.filter(
      (f) =>
        f.system === sys.system &&
        new Date(f.occurred_at) < new Date(BOUNDARY) === historical,
    )
    if (group.length === 0) continue
    const syncRunId = runIdFor(group[0])
    const start = historical
      ? new Date(Math.min(...group.map((f) => new Date(f.occurred_at).getTime())))
          .toISOString()
          .slice(0, 10) + 'T00:00:00Z'
      : BOUNDARY
    const end = historical ? BOUNDARY : INCREMENTAL_END
    // LIMS 历史导入故意少到 2 条纸质记录，必须由具名负责人解释
    const missing = historical && sys.system === 'LIMS' ? 2 : 0
    const declared = must(
      await post(
        '/sync-runs',
        tokenFor(sys.system),
        {
          source_system: sys.system,
          sync_run_id: syncRunId,
          declared_record_count: group.length + missing,
          declared_quantity: group.length + missing,
          unit: '条',
          window_start: start,
          window_end: end,
          run_kind: historical ? 'HISTORICAL_IMPORT' : 'INCREMENTAL',
          ...(historical ? { snapshot_boundary: BOUNDARY } : {}),
          dry_run: false,
        },
        `sync-${syncRunId}`,
      ),
      201,
      `sync run ${syncRunId}`,
    )
    const runUuid = String(declared.id)
    if (missing > 0) {
      for (const dimension of ['RECORD_COUNT', 'QUANTITY']) {
        must(
          await post(
            `/sync-runs/${runUuid}/explanations`,
            qa.token,
            {
              dimension,
              difference: missing,
              reason:
                '2026-09-28 与 2026-10-06 两份纯化水纸质监测记录尚未补录进 LIMS，QC 已安排 2026-12-10 前补录并复核',
              named_owner: 'QC实验室 吴倩',
              dry_run: false,
            },
            `sync-expl-${syncRunId}-${dimension}`,
          ),
          201,
          `sync explanation ${syncRunId} ${dimension}`,
        )
      }
    }
    const detail = must(await get(`/sync-runs/${runUuid}`, qa.token), 200, `sync detail ${syncRunId}`)
    assert.equal(detail.reconciliation?.status, missing > 0 ? 'EXPLAINED' : 'MATCHED', `sync verdict ${syncRunId}`)
    runSummary.push(`${sys.system}/${historical ? '历史' : '增量'} ${group.length}条 → ${detail.reconciliation?.status}`)
  }
}
note(`同步对账：${runSummary.length} 个运行；${runSummary.join('，')}`)

// 6. 追溯图谱
for (const lot of GENEALOGY_LOTS) {
  const res = await post(
    '/genealogy/lots',
    tokenFor(lot.source_system),
    { ...lot, dry_run: false },
    `gen-lot-${lot.lot_key}`,
  )
  must(res, 201, `genealogy lot ${lot.lot_key}`)
}
for (const edge of [...GENEALOGY_COMPONENT_EDGES, ...GENEALOGY_EDGES]) {
  must(
    await post(
      '/genealogy/edges',
      tokenFor(edge.source_system),
      { ...edge, dry_run: false },
      `gen-edge-${edge.from_lot_key}-${edge.to_lot_key}-${edge.occurred_at}`,
    ),
    201,
    `genealogy edge ${edge.from_lot_key} → ${edge.to_lot_key}`,
  )
}
note(`追溯图谱：${GENEALOGY_LOTS.length} 个批号、${GENEALOGY_EDGES.length + GENEALOGY_COMPONENT_EDGES.length} 条投料边（kg）`)

// 7. 对象记录
const contracts = {}
/** 与 kernel workflow.rs HIGH_RISK_TRANSITIONS 一致：这些边必须电子签署。 */
const SIGNATURE_EDGES = {
  'ChangeControl|UNDER_REVIEW|APPROVED': 'APPROVAL',
  'ChangeControl|APPROVED|EFFECTIVE': 'RELEASE',
  'ChangeControl|EFFECTIVE|CLOSED': 'CLOSE',
  'RiskItem|ASSESSED|ACCEPTED': 'APPROVAL',
  'RiskItem|MITIGATED|CLOSED': 'CLOSE',
  'RiskItem|ACCEPTED|CLOSED': 'CLOSE',
  'AuditCase|REPORTED|CLOSED': 'CLOSE',
  'InspectionSpec|DRAFT|EFFECTIVE': 'RELEASE',
}
async function contractOf(type) {
  if (!contracts[type]) {
    const body = must(await get(`/contracts/objects/${type}`, qa.token), 200, `contract ${type}`)
    contracts[type] = body.transitions ?? body.contract?.transitions ?? []
  }
  return contracts[type]
}

const objectIds = { TrainingRecord: {}, ChangeControl: {}, RiskItem: {}, AuditCase: {}, ControlledDocument: {}, InspectionSpec: {} }

async function createObject(type, token, payload, key) {
  const body = must(
    await post(`/objects/${type}/records`, token, { ...canonicalSafe(payload), dry_run: false }, key),
    201,
    `create ${type}`,
  )
  return String(body.id)
}

/** 沿契约声明的流转路径推进；需要签名的边用电子签署完成。 */
async function advance(type, id, target, { token, password, patch, linked, reason }) {
  const transitions = await contractOf(type)
  const detail = must(await get(`/objects/${type}/records/${id}`, token), 200, `get ${type}`)
  let current = detail.status
  const path = []
  const queue = [[current]]
  const seen = new Set([current])
  while (queue.length) {
    const p = queue.shift()
    if (p[p.length - 1] === target) {
      path.push(...p.slice(1))
      break
    }
    for (const t of transitions) {
      if (t.from === p[p.length - 1] && !seen.has(t.to)) {
        seen.add(t.to)
        queue.push([...p, t.to])
      }
    }
  }
  if (path.length === 0 && current !== target) {
    // 重跑时记录可能已推进到目标之后：只要目标能到达当前状态就视为已完成。
    const reachable = new Set([target])
    const stack = [target]
    while (stack.length) {
      const s = stack.pop()
      for (const t of transitions) {
        if (t.from === s && !reachable.has(t.to)) {
          reachable.add(t.to)
          stack.push(t.to)
        }
      }
    }
    if (reachable.has(current)) return current
    throw new Error(`no path ${type} ${current} → ${target}`)
  }
  for (const step of path) {
    const body = {
      to_state: step,
      reason: reason ?? `${current} → ${step}`,
      dry_run: false,
    }
    if (patch && step === target) body.payload_patch = canonicalSafe(patch)
    if (linked && step === target) body.linked_refs = linked
    const meaning = SIGNATURE_EDGES[`${type}|${current}|${step}`]
    if (meaning) {
      must(
        await post(
          `/objects/${type}/records/${id}/esign`,
          token,
          { ...body, password, signing_meaning: meaning },
          `esign-${type}-${id}-${step}`,
        ),
        200,
        `esign ${type} → ${step}`,
      )
    } else {
      must(
        await post(`/objects/${type}/records/${id}/transition`, token, body, `trans-${type}-${id}-${step}`),
        200,
        `transition ${type} → ${step}`,
      )
    }
    current = step
  }
  return current
}

// 7a. 源系统拥有的对象（只能 SYSTEM 写）
for (const p of PRODUCTS) {
  await createObject(
    'ProductReference',
    SOURCE_B,
    {
      product_ref: p.product_ref,
      name: p.name,
      spec: p.spec,
      udi_di: p.udi_di,
      shelf_life_months: p.shelf_life_months,
      registration_no: COMPANY.license.registration,
      source_system: 'ERP',
      source_record_ref: `ERP-PROD-${p.product_ref}`,
    },
    `obj-prod-${p.product_ref}`,
  )
}
const parties = [
  ...SUPPLIERS.map((s, i) => ({ ...s, ref: `ERP-SUP-${String(i + 1).padStart(2, '0')}` })),
  ...CUSTOMERS.map((c, i) => ({ ...c, ref: `ERP-CUS-${String(i + 1).padStart(2, '0')}` })),
]
for (const p of parties) {
  await createObject(
    'ComplianceParty',
    SOURCE_B,
    {
      party_name: p.party_name,
      party_type: p.party_type,
      scope: p.scope,
      ...(p.audit ? { audit: p.audit } : {}),
      ...(p.license ? { license: p.license } : {}),
      source_system: 'ERP',
      source_record_ref: p.ref,
    },
    `obj-party-${p.ref}`,
  )
}
for (const t of TRAININGS) {
  const ref = `LMS-TR-${t.employee_ref}-${t.course_ref}`
  const id = await createObject(
    'TrainingRecord',
    SOURCE_B,
    {
      employee_ref: t.employee_ref,
      employee_name: t.employee_name,
      post: t.post,
      course_ref: t.course_ref,
      course_name: t.course_name,
      ...(t.assessment_ref ? { assessment_ref: t.assessment_ref } : {}),
      ...(t.score === null ? {} : { score: t.score }),
      ...(t.note ? { note: t.note } : {}),
      source_system: 'LMS',
      source_record_ref: ref,
    },
    `obj-tr-${ref}`,
  )
  objectIds.TrainingRecord[t.course_ref] = id
  if (t.status === 'QUALIFIED' || t.status === 'EXPIRED') {
    await advance('TrainingRecord', id, 'QUALIFIED', {
      token: SOURCE_B,
      patch: { assessment_ref: t.assessment_ref, assessed_at: t.assessed_at, score: t.score },
      reason: `LMS 考核合格记录 ${t.assessment_ref}`,
    })
  }
  if (t.status === 'EXPIRED') {
    await advance('TrainingRecord', id, 'EXPIRED', {
      token: SOURCE_B,
      reason: '年度复训到期，资质失效',
    })
  }
}
for (const lot of GENEALOGY_LOTS) {
  const ref =
    lot.source_system === 'WMS'
      ? LOTS.find((l) => l.lot_ref === lot.lot_ref && l.kind === 'RAW')
        ? `WMS-LOT-${lot.lot_ref}`
        : `WMS-FG-${lot.lot_ref}`
      : `MES-BATCH-${lot.lot_ref}`
  await createObject(
    'LotGenealogy',
    tokenFor(lot.source_system),
    {
      lot_ref: lot.lot_ref,
      product_ref: lot.material_ref,
      lot_kind: lot.lot_kind,
      site_id: lot.site_id,
      ...(lot.supplier_lot_ref ? { supplier_lot_ref: lot.supplier_lot_ref } : {}),
      source_system: lot.source_system,
      source_record_ref: ref,
    },
    `obj-gen-${lot.lot_key}`,
  )
}
note(`源系统对象：ProductReference 5、ComplianceParty ${parties.length}、TrainingRecord ${TRAININGS.length}、LotGenealogy ${GENEALOGY_LOTS.length}`)

// 7b. QMS 拥有的对象（人工写入与签署）
for (const d of DOCUMENTS) {
  const id = await createObject(
    'ControlledDocument',
    qa.token,
    {
      doc_no: d.doc_no,
      title: d.title,
      version: d.version,
      category: d.category,
      applicable: true,
      source_system: 'DMS',
      source_record_ref: `DMS-DOC-${d.doc_no}-${d.version}`,
    },
    `obj-doc-${d.doc_no}-${d.version}`,
  )
  objectIds.ControlledDocument[`${d.doc_no}-${d.version}`] = id
  if (d.status !== 'DRAFT') {
    await advance('ControlledDocument', id, d.status, {
      token: qa.token,
      reason: d.status === 'SUPERSEDED' ? '新版生效，旧版废止' : '文件批准生效',
    })
  }
}
for (const s of INSPECTION_SPECS) {
  const id = await createObject(
    'InspectionSpec',
    qa.token,
    {
      spec_no: s.spec_no,
      test_code: s.test_code,
      version: s.version,
      name: s.name,
      limit: s.limit,
      method: s.method,
    },
    `obj-spec-${s.spec_no}-${s.test_code}`,
  )
  objectIds.InspectionSpec[s.test_code] = id
  await advance('InspectionSpec', id, 'EFFECTIVE', {
    token: director.token,
    password: director.password,
    reason: '检验规程批准生效（注册产品技术要求 PTR-IVB-2019）',
  })
}
for (const c of CHANGES) {
  const id = await createObject(
    'ChangeControl',
    qa.token,
    {
      change_ref: c.ref,
      title: c.title,
      change_type: c.change_type,
      reason: c.reason,
      impact: c.impact,
      regulation: c.regulation,
      training_course: c.training_course,
      ...(c.blocked_note ? { blocked_note: c.blocked_note } : {}),
    },
    `obj-cc-${c.ref}`,
  )
  objectIds.ChangeControl[c.ref] = id
  const trainingId = objectIds.TrainingRecord[c.training_course]
  await advance('ChangeControl', id, c.target_state, {
    token: director.token,
    password: director.password,
    linked: trainingId ? [{ object_type: 'TrainingRecord', id: trainingId }] : [],
    reason: `${c.ref} ${c.target_state}`,
  })
}
for (const r of RISKS) {
  const id = await createObject(
    'RiskItem',
    qa.token,
    {
      title: r.title,
      category: r.category,
      severity: r.severity,
      mitigation: r.mitigation,
      residual: r.residual,
      regulation: r.regulation,
    },
    `obj-risk-${r.title.slice(0, 12)}`,
  )
  await advance('RiskItem', id, 'ASSESSED', { token: qa.token, reason: '风险评估完成' })
  await advance('RiskItem', id, r.target_state, {
    token: director.token,
    password: director.password,
    patch: r.acceptance_reason ? { acceptance_reason: r.acceptance_reason } : undefined,
    reason: r.target_state === 'ACCEPTED' ? '剩余风险由质量总监评审接受' : '控制措施已实施',
  })
}
for (const a of AUDITS) {
  const id = await createObject(
    'AuditCase',
    qa.token,
    {
      title: a.title,
      scope: a.scope,
      audited_at: a.audited_at,
      lead_auditor: a.lead_auditor,
      findings: a.findings,
    },
    `obj-audit-${a.findings[0].code}`,
  )
  objectIds.AuditCase[a.findings[0].code] = id
  await advance('AuditCase', id, a.target_state, {
    token: director.token,
    password: director.password,
    reason: a.target_state === 'CLOSED' ? '全部缺陷已关闭，审计结案' : `${a.title} ${a.target_state}`,
  })
}
note(`QMS 对象：受控文件 ${DOCUMENTS.length}、检验规程 ${INSPECTION_SPECS.length}、变更 ${CHANGES.length}、风险 ${RISKS.length}、审计 ${AUDITS.length}`)

// 8. 事件链：围堵 → 回执核实 → 调查 → CAPA → 有效性 → 签署关闭
const capaIds = {}
const containmentIds = {}

async function transitionEvent(key, to, reason) {
  return must(
    await post(
      `/events/${eventIds[key]}/transition`,
      qa.token,
      { to_state: to, reason, dry_run: false },
      `ev-trans-${key}-${to}`,
    ),
    200,
    `event ${key} → ${to}`,
  )
}

const commandMessageIds = []
for (const ev of EVENTS) {
  const id = eventIds[ev.key]
  if (ev.origin === 'AI_DRAFT') {
    await transitionEvent(ev.key, 'OPEN', 'QA经理沈静复核智能体草稿与引用条款后确认立案')
    note(`  ${ev.key} 智能体草稿 → 人工确认 OPEN`)
    continue
  }
  if (ev.hold) {
    const decision = must(await post(`/events/${id}/esign`, qa.token, {
      password: qa.password,
      signing_meaning: 'APPROVAL',
      reason: `模拟围堵批准：${ev.hold.target}；不代表真实源系统已执行`,
      dry_run: false,
    }, `hold-approval-${ev.key}`), 200, `hold approval ${ev.key}`)
    const action = must(
      await post(
        '/containment-actions',
        qa.token,
        {
          event_id: id,
          action_type: 'LOT_HOLD',
          hold_reason: ev.hold.reason,
          target_source_system: ev.hold.system,
          target_ref: ev.hold.target,
          target_version: '1',
          command_id: `CMD-${ev.key}-01`,
          authorization_basis: { kind: 'G3_SIGNATURE', reference: decision.signature.id },
          quantity: ev.hold.quantity,
          unit: LOTS.find(lot => lot.lot_ref === ev.hold.target)?.unit ?? '取水点',
          deadline_at: commandDeadline(readDatabase(`SELECT deadline_at FROM containment_actions WHERE tenant_id = '11111111-1111-1111-1111-111111111111' AND command_id = 'CMD-${ev.key}-01'`)),
          dry_run: false,
        },
        `hold-${ev.key}`,
      ),
      201,
      `containment ${ev.key}`,
    )
    containmentIds[ev.key] = String(action.id)
    await transitionEvent(ev.key, 'CONTAINMENT_IN_PROGRESS', '冻结指令已下发，等待源系统回执')
    commandMessageIds.push(String(action.outbox_message_id))
    const delivered = must(await post(`/outbox/${action.outbox_message_id}/delivery-attempt`, qa.token, {
      outcome: 'DELIVERED', detail: '模拟连接器投递完成；未连接真实源系统，不代表实际冻结', dry_run: false,
    }, `delivery-${ev.key}`), 200, `simulated delivery ${ev.key}`)
    assert.equal(delivered.status, 'PUBLISHED', `command ${ev.key} remains undelivered`)
    const confirm = sourceUuid[`${ev.hold.system}-HOLD-${ev.key}`]
    const ack = must(
      await post(
        `/containment-actions/${action.id}/source-ack`,
        tokenFor(ev.hold.system),
        {
          command_id: `CMD-${ev.key}-01`,
          target_version: '1',
          source_system: ev.hold.system,
          status: 'ACCEPTED',
          actual_state: 'HELD',
          evidence: [{ ref_type: 'SOURCE_RECORD_VERSION', ref_id: confirm, version: '1' }],
          dry_run: false,
        },
        `ack-${ev.key}`,
      ),
      200,
      `source ack ${ev.key}`,
    )
    assert.equal(ack.status, 'VERIFIED', `containment ${ev.key} was not verified`)
    note(`  ${ev.key} 围堵 ${ev.hold.target}：模拟源系统回执 ${ack.status}（非真实源系统执行）`)
  }
  if (ev.target_state === 'CONTAINMENT_IN_PROGRESS') continue
  await transitionEvent(ev.key, 'INVESTIGATION', '围堵已核实，进入调查')
  if (ev.target_state === 'INVESTIGATION') continue
  if (ev.capa) {
    const window = {
      start: NOW.toISOString(),
      end: isoDays(ev.capa.observation_days),
    }
    const capa = must(
      await post(
        '/capas',
        qa.token,
        {
          event_id: id,
          title: ev.capa.title,
          root_cause: ev.capa.root_cause,
          criteria: ev.capa.criteria,
          metric: ev.capa.metric,
          observation_window_start: window.start,
          observation_window_end: window.end,
          owner_actor_id: qa.actorId,
          reviewer_actor_id: director.actorId,
          due_date: isoDays(ev.capa.observation_days + 7),
          root_cause_evidence: [
            { ref_type: 'SOURCE_RECORD_VERSION', ref_id: eventSource[ev.key], version: '1' },
          ],
          dry_run: false,
        },
        `capa-${ev.key}`,
      ),
      201,
      `CAPA ${ev.key}`,
    )
    capaIds[ev.key] = String(capa.id)
    await transitionEvent(ev.key, 'CAPA_IN_PROGRESS', 'CAPA 已开立并落实措施')
  }
  note(`  ${ev.key} 停在 ${ev.target_state}，不虚构有效性结论`)
}

const recallId = sourceUuid['ERP-RECALL-IVB-261120-03']
assert.ok(recallId, 'medical-device recall source evidence is missing')
const allocations = RECALL.quantities.allocations
assert.equal(new Set(allocations.map(a => a.lot_ref)).size, allocations.length)
assert.equal(allocations.reduce((total, a) => total + a.quantity, 0), RECALL.quantities.affected_quantity)
assert.ok(allocations.every(a => a.unit === RECALL.quantities.unit && a.quantity > 0))
note('器械召回数量：18000袋互斥核算守恒；仅记录ERP事实和事件附件，不套用食品召回时钟。')
note('委托生产：协议与生产报告作为ERP源事实留存；器械专用合规流程待行业契约实现。')

// 10. 附件与保存策略
await soft('附件', async () => {
  const csv =
    '批号,检验项目,结果,限值,结论,检验员,日期\n' +
    'IVB-261108-02,可见异物,11981袋未见纤维（19袋隔离待处置）,不得检出,同批筛选结果不替代初检与放行,吴倩,2026-11-16\n' +
    'IVB-261108-02,不溶性微粒≥10µm,11粒/ml,≤25粒/ml,调查性复检不证明CAPA有效,吴倩,2026-11-16\n' +
    'IVB-261108-02,不溶性微粒≥25µm,1粒/ml,≤3粒/ml,调查性复检不证明CAPA有效,吴倩,2026-11-16\n'
  must(
    await post(
      '/attachments',
      qa.token,
      {
        object_type: 'QUALITY_EVENT',
        object_id: eventIds.E1,
        kind: 'DOCUMENT',
        file_name: 'RW-261113-01-筛选与调查性复检记录.csv',
        content_type: 'text/csv',
        content_base64: Buffer.from(csv, 'utf8').toString('base64'),
        dry_run: false,
      },
      'attach-E1',
    ),
    201,
    'attachment E1',
  )
  const report =
    'EO-261120-01 柜次偏离调查\n解析时间12h（工艺≥24h），解析房温度43℃（工艺50±5℃）。\n' +
    '根因：蒸汽疏水阀故障，未执行当时有效V3.0的24h要求且柜次审核缺失；后续V4.0培训未完成属于整改缺口。\n' +
    '措施：更换疏水阀、加装温度连续记录仪、SOP升版培训、解析时间纳入MES强制字段。\n'
  must(
    await post(
      '/attachments',
      qa.token,
      {
        object_type: 'QUALITY_EVENT',
        object_id: eventIds.E2,
        kind: 'DOCUMENT',
        file_name: 'INV-261122-01-EO解析偏离调查.txt',
        content_type: 'text/plain',
        content_base64: Buffer.from(report, 'utf8').toString('base64'),
        dry_run: false,
      },
      'attach-E2',
    ),
    201,
    'attachment E2',
  )
  const recallLog =
    `二级召回进展报告（批IVB-261120-03，18000袋）\n` +
    RECALL.progress_reports.map((p) => `${p.reported_at} ${p.summary}`).join('\n') +
    `\n核算单元：厂内库存6000袋冻结；SO-261122-0308 江海医药商业6000袋已退回待销毁；` +
    `SO-261123-0312 通城3600袋在途控制；SO-261125-0319 泰州市仁济医院2400袋未回收（1800袋已使用）。\n`
  must(
    await post(
      '/attachments',
      qa.token,
      {
        object_type: 'QUALITY_EVENT',
        object_id: eventIds.E2,
        kind: 'DOCUMENT',
        file_name: 'RC-261122-01-召回进展报告.txt',
        content_type: 'text/plain',
        content_base64: Buffer.from(recallLog, 'utf8').toString('base64'),
        dry_run: false,
      },
      'attach-recall',
    ),
    201,
    'attachment recall progress',
  )
})

await soft('保存策略', async () => {
  must(
    await post(
      '/retention/rules',
      director.token,
      {
        record_category: 'BATCH_RECORD',
        regulation_ref: RETENTION.basis,
        version: 1,
        minimum_years: RETENTION.retain_years_after_release,
        months_after_shelf_life: RETENTION.months_after_shelf_life,
        product_ref: RETENTION.product_ref,
        dry_run: false,
      },
      'retention-rule',
    ),
    201,
    'retention rule',
  )
  const lotRecord = must(
    await get('/objects/LotGenealogy/records?limit=200', qa.token),
    200,
    'list LotGenealogy',
  ).items.find((r) => r.payload?.lot_ref === 'IVB-261120-03')
  if (!lotRecord) throw new Error('LotGenealogy IVB-261120-03 未找到')
  must(
    await post(
      '/retention/holds',
      director.token,
      {
        object_type: 'OBJECT_RECORD',
        object_id: String(lotRecord.id),
        hold_kind: 'LEGAL_HOLD',
        reason: RETENTION.legal_hold,
        dry_run: false,
      },
      'retention-hold',
    ),
    201,
    'retention hold',
  )
})

// 11. 资质与履职：上岗证过期阻断操作员签署
await soft('资质阻断', async () => {
  const blocks = must(await get('/qualification/blocks', sessions.operator.token), 200, 'qualification blocks')
  if (blocks.blocked !== true) throw new Error(`expected operator blocked, got ${JSON.stringify(blocks)}`)
  note(`资质阻断：陆明 blocked=${blocks.blocked} ${JSON.stringify(blocks.findings)}`)
  const others = must(await get('/qualification/blocks', sessions.qa.token), 200, 'qualification blocks qa')
  assert.equal(others.blocked, false, 'unrelated QA must not be blocked')
  note(`资质阻断：沈静（QA）blocked=${others.blocked}（他人不受影响）`)
})

// 12. 验证
for (const sys of SOURCE_SYSTEMS) {
  const readiness = must(await get(`/source-contracts/${sys.system}/readiness`, qa.token), 200, `readiness ${sys.system}`)
  assert.equal(readiness.ready, true, `contract ${sys.system} not ready`)
  assert.equal(readiness.field_anomaly_total, 0, `contract ${sys.system} has anomalies`)
}
const sources = must(await get('/source-records?limit=500', qa.token), 200, 'source readback')
assert.equal(sources.items.length, facts.length, 'source fact count changed')
assert.equal(new Set(sources.items.map(s => `${s.source_system}:${s.source_record_id}`)).size, facts.length)
for (const fact of facts) {
  const source = sources.items.find(item => item.source_system === fact.system && item.source_record_id === fact.id)
  assert.ok(source, `missing source fact ${fact.id}`)
  const detail = must(await get(`/source-records/${source.id}`, qa.token), 200, `source detail ${fact.id}`)
  assert.equal(detail.versions.length, 1, `unexpected source revision ${fact.id}`)
  const version = detail.versions[0]
  const expectedPayload = canonicalSafe({ ...fact.payload })
  if (typeof expectedPayload.retest_of === 'string' && sourceUuid[expectedPayload.retest_of]) {
    expectedPayload.retest_of = sourceUuid[expectedPayload.retest_of]
  }
  assert.deepEqual(version.payload, expectedPayload, `source payload mismatch ${fact.id}`)
  assert.equal(Date.parse(version.occurred_at), Date.parse(fact.occurred_at), `source timestamp mismatch ${fact.id}`)
  assert.equal(detail.site_id, fact.site_id, `source site mismatch ${fact.id}`)
}
note(`源事实逐条回读：${facts.length}/${facts.length}，载荷、发生时间、站点及单一版本一致`)
for (const [type, expected] of Object.entries({ ProductReference: PRODUCTS.length, ComplianceParty: parties.length, TrainingRecord: TRAININGS.length, LotGenealogy: GENEALOGY_LOTS.length, ControlledDocument: DOCUMENTS.length, InspectionSpec: INSPECTION_SPECS.length, ChangeControl: CHANGES.length, RiskItem: RISKS.length, AuditCase: AUDITS.length })) {
  const records = must(await get(`/objects/${type}/records?limit=200`, qa.token), 200, `object readback ${type}`)
  assert.equal(records.items.length, expected, `${type} duplicate or missing records`)
}
assert.deepEqual(must(await get('/recalls', qa.token), 200, 'food recall isolation').items, [])
assert.deepEqual(must(await get('/contract-manufacturing/agreements', director.token), 200, 'food agreement isolation').items, [])
const verify = must(await get('/audit/verify', director.token), 200, 'audit verify')
note(`审计链校验：${JSON.stringify(verify).slice(0, 300)}`)
const oq = must(await get('/auto-oq/run', director.token), 200, 'auto OQ')
note(`自动OQ：${oq.passed}/${oq.total}，黄金链 ${oq.golden_loop_passed}/${oq.golden_loop_total}`)
const pkg = must(await get('/delivery/package', director.token), 200, 'delivery package')
note(`交付包：complete=${pkg.complete} blockers=${JSON.stringify(pkg.blockers)}`)
if (pkg.complete !== true) limitations.push(`交付验收未完成：${JSON.stringify(pkg.blockers)}`)
const trace = must(
  await get('/genealogy/trace-back?site_id=SITE-NT01&source_system=MES&lot_key=MES-IVB-261120-03', qa.token),
  200,
  'trace back',
)
note(`追溯（批IVB-261120-03 向上）：${JSON.stringify(trace).slice(0, 400)}`)
const events = must(await get('/events?limit=100', qa.token), 200, 'list events')
note(`事件清单：${events.items.map((e) => `${e.title.slice(0, 14)}…=${e.status}`).join(' | ')}`)

const commandDeliveries = must(await get('/outbox?limit=500', qa.token), 200, 'command delivery readback').items
  .filter(message => message.cloudevent.type === 'qms.containment.command_issued')
note(`模拟指令投递：${commandDeliveries.filter(message => message.status === 'PUBLISHED').length}/${commandMessageIds.length}；非真实源系统投递`)
await soft('最终验证', async () => verifyDemoResults({
  audit: verify, oq, trace, events, commands: commandDeliveries, expectedCommandIds: commandMessageIds,
  expectedEvents: [
    ...EVENTS.map(e => ({ id: eventIds[e.key], status: e.target_state })),
    ...PERSONNEL_EVENTS.map(e => ({ id: eventIds[e.key], status: 'OPEN' })),
  ],
}))
for (const limitation of limitations) note(`限制：${limitation}`)
writeFileSync(
  `${ROOT}/.tools/${DATABASE}-report.json`,
  JSON.stringify({ status: failures.length === 0 ? 'VERIFIED_WITH_LIMITATIONS' : 'FAILED', productionReady: false, base: BASE, database: DATABASE, at: new Date().toISOString(), clock: NOW.toISOString(), report, failures, limitations, eventIds, recallSourceId: recallId, verification: { audit: verify, oq, trace, delivery: pkg, commandDeliveries: commandDeliveries.map(({ id, status }) => ({ id, status })) } }, null, 2),
)
note(`\n模拟数据验证：失败 ${failures.length} 项；不代表医疗器械合规或生产交付通过`)
if (failures.length > 0) {
  console.error(failures.join('\n'))
  process.exitCode = 1
}