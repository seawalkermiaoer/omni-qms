import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import test from 'node:test'
import * as demoData from './demo-ivbag-data.mjs'
import {
  AUDITS, CHANGES, COMPANY, DOCUMENTS, DUTY_FACTS, EVENTS, EXTRA_FACTS, GENEALOGY_COMPONENT_EDGES,
  GENEALOGY_EDGES, GENEALOGY_LOTS, INSPECTIONS, INSPECTION_SPECS, LOTS,
  MES_FACTS, PERSONNEL_EVENTS, RECALL, RETENTION, RISKS, SHIPMENTS, SOURCE_SYSTEMS, TRAININGS,
} from './demo-ivbag-data.mjs'

const byLot = new Map(LOTS.map((lot) => [lot.lot_ref, lot]))
const byKey = new Map(GENEALOGY_LOTS.map((lot) => [lot.lot_key, byLot.get(lot.lot_ref)]))
const event = (key) => EVENTS.find((item) => item.key === key)
const time = (value) => {
  const parsed = Date.parse(value)
  assert.ok(Number.isFinite(parsed), `invalid date: ${value}`)
  return parsed
}
const closeTo = (actual, expected) => assert.ok(Math.abs(actual - expected) < 1e-8, `${actual} != ${expected}`)
const text = (value) => JSON.stringify(value)

// No test may generate SQL on disk. Node's permission sandbox also catches import side effects.
const sqlModuleUrl = new URL('./demo-documents-sql.mjs', import.meta.url).href
function sqlProcess(code) {
  const result = spawnSync(process.execPath, [
    '--permission', `--allow-fs-read=${fileURLToPath(new URL('./', import.meta.url))}`,
    '--input-type=module', '-e', `const sql = await import(${JSON.stringify(sqlModuleUrl)}); ${code}`,
  ], { encoding: 'utf8', cwd: fileURLToPath(new URL('../', import.meta.url)) })
  assert.equal(result.error, undefined)
  assert.equal(result.status, 0, result.stderr)
  return result.stdout
}

test('BOM only consumes assembled caps, not their components a second time', () => {
  assert.equal(GENEALOGY_EDGES.length, 6 * 3)
  assert.equal(GENEALOGY_COMPONENT_EDGES.length, 2)
  for (const edge of GENEALOGY_EDGES) {
    assert.ok(!['MAT-STOPPER', 'MAT-PORT'].includes(byKey.get(edge.from_lot_key).product_ref))
  }
  const octoberFilm = GENEALOGY_EDGES.find((edge) =>
    edge.to_lot_key === 'MES-IVB-261020-01' && byKey.get(edge.from_lot_key).product_ref === 'MAT-FILM-3L')
  assert.equal(octoberFilm.from_lot_key, 'WMS-FM-260902-03')
  const caps = byLot.get('CAP-260908-01').quantity
  const stopper = GENEALOGY_COMPONENT_EDGES.find((edge) => edge.from_lot_key === 'WMS-RS-260825-01')
  const ports = GENEALOGY_COMPONENT_EDGES.find((edge) => edge.from_lot_key === 'WMS-PT-260901-02')
  closeTo(stopper.quantity, caps * 0.002)
  closeTo(ports.quantity, caps * 2 * 0.003)
  closeTo(stopper.quantity + ports.quantity, caps * 0.008)
  closeTo(GENEALOGY_EDGES.filter((edge) => edge.from_lot_key === 'MES-CAP-260908-01')
    .reduce((sum, edge) => sum + edge.quantity, 0), caps * 0.008)
  for (const lot of LOTS.filter((item) => item.kind === 'FINISHED')) {
    const inputs = GENEALOGY_EDGES.filter((edge) => edge.to_lot_key === `MES-${lot.lot_ref}`)
    assert.equal(inputs.length, 3)
    closeTo(inputs.find((edge) => edge.from_lot_key === 'MES-CAP-260908-01').quantity, lot.quantity * 0.008)
    closeTo(inputs.find((edge) => edge.from_lot_key === 'WMS-PK-260905-01').quantity, lot.quantity * 0.005)
  }
})

test('every consumption follows source arrival and total kg stays within native-unit stock', () => {
  const unitKg = { 'MAT-STOPPER': 0.002, 'MAT-PORT': 0.003, 'CAP-ASSY': 0.008, 'MAT-POUCH': 0.005 }
  const consumed = new Map()
  for (const edge of [...GENEALOGY_EDGES, ...GENEALOGY_COMPONENT_EDGES]) {
    const source = byKey.get(edge.from_lot_key)
    const target = byKey.get(edge.to_lot_key)
    assert.ok(source && target)
    assert.equal(edge.unit, 'kg')
    assert.ok(edge.quantity > 0)
    assert.ok(time(source.occurred_at) < time(edge.occurred_at), `${source.lot_ref} arrived after consumption`)
    assert.ok(time(edge.occurred_at) <= time(target.occurred_at), `${target.lot_ref} completed before consumption`)
    if (target.started_at) assert.ok(time(target.started_at) <= time(edge.occurred_at))
    const stockKg = source.unit === 'kg' ? source.quantity : source.quantity * unitKg[source.product_ref]
    const total = (consumed.get(source.lot_ref) ?? 0) + edge.quantity
    consumed.set(source.lot_ref, total)
    assert.ok(total <= stockKg + 1e-8, `${source.lot_ref}: ${total}kg > ${stockKg}kg`)
  }
})

test('November 18 sampling belongs to an in-process batch; EO starts after batch completion', () => {
  const lot = byLot.get('IVB-261120-03')
  assert.equal(lot.occurred_at, '2026-11-20T09:10:00Z')
  assert.ok(time(lot.started_at) < time(lot.occurred_at))
  for (const fact of [MES_FACTS.find((item) => item.id === 'MES-FILL-261118-01'),
    INSPECTIONS.find((item) => item.id === 'LIMS-FP-261119-01')]) {
    assert.ok(time(lot.started_at) <= time(fact.occurred_at))
    assert.ok(time(fact.occurred_at) < time(lot.occurred_at))
  }
  const eo = byLot.get('EO-261120-01')
  const failedTest = INSPECTIONS.find((item) => item.id === 'LIMS-FP-261122-01')
  assert.ok(time(eo.occurred_at) > time(lot.occurred_at))
  assert.ok(time(eo.occurred_at) + (eo.cycle.exposure_hours + eo.cycle.aeration_hours) * 3600000 < time(failedTest.occurred_at))
})

test('EO completion precedes its missed record-review deadline and OA references stay consistent', () => {
  const eo = byLot.get('EO-261120-01')
  const completed = time(eo.occurred_at) + (eo.cycle.exposure_hours + eo.cycle.aeration_hours) * 3600000
  const review = EXTRA_FACTS.find((item) => item.id === 'OA-DUTY-261120-01')
  assert.ok(time(review.payload.due_at) > completed)
  assert.ok(time(review.occurred_at) > time(review.payload.due_at))
  const index = DUTY_FACTS.findIndex((item) => item.result === 'MISSED' && item.items.includes(eo.lot_ref))
  const duty = DUTY_FACTS[index]
  const personnel = PERSONNEL_EVENTS.find((item) => item.key === 'E10')
  assert.equal(duty.date, review.payload.due_at.slice(0, 10))
  assert.equal(personnel.fact, `OA-DUTY-${duty.date}-${String(index + 1).padStart(2, '0')}`)
  assert.ok(personnel.description.includes(duty.date))
})

test('audits cannot close the same unresolved water and EO corrective actions', () => {
  const internal = AUDITS.find((item) => item.title.startsWith('2026年度内部'))
  assert.notEqual(internal.target_state, 'CLOSED')
  for (const code of ['IA-2026-02', 'IA-2026-03']) {
    const finding = internal.findings.find((item) => item.code === code)
    assert.equal(finding.status, 'OPEN')
    assert.equal(finding.closed_at, null)
  }
  const external = AUDITS.find((item) => item.title.includes('飞行检查'))
  for (const finding of external.findings) {
    assert.ok(time(finding.observed_at) >= time(external.audited_at))
  }
})

test('E7, legacy FILL facts, specs, SOPs and posts describe empty-bag capacity, not drug filling', () => {
  const e7 = event('E7')
  assert.match(e7.title, /袋体容量校准不合格/)
  assert.match(e7.capa.root_cause, /热合模具.*有效容积/)
  assert.match(e7.capa.action, /热合模具/)
  const mes = MES_FACTS.find((item) => item.id === 'MES-FILL-261118-01')
  assert.equal(mes.kind, 'FILL-VOLUME')
  assert.match(mes.detail, /袋体容量/)
  for (const inspection of INSPECTIONS.filter((item) => item.test_code === 'FILL-VOLUME')) {
    assert.match(inspection.name, /袋体容量/)
  }
  assert.match(INSPECTION_SPECS.find((item) => item.test_code === 'FILL-VOLUME').name, /袋体容量/)
  assert.doesNotMatch(text([e7, COMPANY, SOURCE_SYSTEMS, DOCUMENTS, TRAININGS, MES_FACTS]), /灌装机|计量泵|柱塞|灌装操作员|制袋灌装/)
})

test('E1 keeps an unconfirmed contamination hypothesis and cannot rework finished bags by changing film', () => {
  const e1 = event('E1')
  assert.equal(e1.target_state, 'CAPA_IN_PROGRESS')
  assert.match(e1.capa.root_cause, /制袋环境.*假设|假设.*制袋环境/)
  assert.match(e1.description, /调查.*未闭环|未闭环.*调查/)
  const retests = INSPECTIONS.filter((item) => item.lot_ref === 'IVB-261108-02' && item.retest_of)
  assert.equal(retests.length, 2)
  assert.doesNotMatch(text([e1, retests]), /更换膜材批.*返工|芥酸酰胺.*形成纤维/)
  assert.ok(INSPECTIONS.some((item) => item.id === 'LIMS-FP-261110-03' && item.status === 'ABNORMAL'))
})

test('E1/E7 lack three same-specification batches and cannot enter effectiveness review or close', () => {
  for (const key of ['E1', 'E7']) {
    const item = event(key)
    assert.equal(item.target_state, 'CAPA_IN_PROGRESS')
    assert.match(item.capa.criteria, /连续3批同规格/)
    assert.match(item.description, /缺.*3批同规格|缺.*三批同规格/)
    const failed = INSPECTIONS.find((inspection) => inspection.id === item.inspection)
    const product = byLot.get(failed.lot_ref).product_ref
    const matchingLots = new Set(INSPECTIONS.filter((inspection) =>
      inspection.test_code === failed.test_code && inspection.status === 'NORMAL' &&
      time(inspection.occurred_at) > time(failed.occurred_at) &&
      byLot.get(inspection.lot_ref)?.product_ref === product).map((inspection) => inspection.lot_ref))
    assert.ok(matchingLots.size < 3)
  }
  // A 1000ml normal capacity test is not evidence for the 250ml deviation.
  assert.equal(byLot.get('IVB-261203-01').product_ref, 'IVB-1000')
})

test('a single water retest at 12cfu/ml does not satisfy 14 days at <=10cfu/ml', () => {
  const e4 = event('E4')
  assert.equal(e4.target_state, 'CAPA_IN_PROGRESS')
  assert.match(e4.description, /12cfu\/ml/)
  assert.match(e4.description, /14天/)
  assert.match(e4.capa.criteria, /连续14天.*≤10cfu\/ml/)
  const retests = INSPECTIONS.filter((item) => item.retest_of === 'LIMS-WATER-261112-01')
  assert.equal(retests.length, 1)
  assert.equal(retests[0].value, 12)
})

test('risk entries do not claim five EO cycles or water effectiveness without evidence', () => {
  for (const title of ['环氧乙烷残留超出产品技术要求限值', '纯化水系统生物膜导致微生物污染']) {
    const risk = RISKS.find((item) => item.title === title)
    assert.notEqual(risk.target_state, 'MITIGATED')
    assert.match(risk.residual, /待验证/)
    assert.doesNotMatch(risk.residual, /剩余风险可接受/)
  }
})

test('E2 preserves known risk on Nov 22, erroneous Nov 24-26 shipments and delayed Nov 27 recall', () => {
  assert.equal(RECALL.milestones.risk_known_at, '2026-11-22T06:20:00Z')
  assert.equal(RECALL.started_at.slice(0, 10), '2026-11-27')
  const shipments = SHIPMENTS.filter((item) => item.lot_ref === 'IVB-261120-03')
  assert.deepEqual(shipments.map((item) => item.occurred_at.slice(0, 10)), ['2026-11-24', '2026-11-25', '2026-11-26'])
  assert.equal(shipments.reduce((sum, item) => sum + item.quantity, 0), 12000)
  for (const shipment of shipments) {
    assert.ok(time(shipment.occurred_at) > time(RECALL.milestones.risk_known_at))
    assert.ok(time(shipment.occurred_at) < time(RECALL.started_at))
  }
  assert.ok(time(RECALL.milestones.plan_reported_at) >= time(RECALL.started_at))
  assert.match(event('E2').description, /11月22日.*未发货/)
  assert.match(event('E2').description, /源控制失效/)
  assert.match(text(RECALL), /迟报|延迟报告/)
  assert.doesNotMatch(RECALL.basis, /第十三条|36小时|20日内/)
  assert.equal(RECALL.quantities.allocations.reduce((sum, item) => sum + item.quantity, 0), RECALL.quantities.affected_quantity)
})

test('SOP V3 already required 24h; V4 training and unapproved change are remediation gaps', () => {
  const e2 = event('E2')
  assert.match(e2.capa.root_cause, /V3\.0.*24h/)
  assert.match(e2.capa.root_cause, /12h/)
  assert.match(e2.capa.root_cause, /审核缺失/)
  assert.doesNotMatch(e2.capa.root_cause, /培训记录未覆盖改版|旧版.*执行12h/)
  const training = TRAININGS.find((item) => item.course_ref === 'CRS-EO-ST-005-V4')
  assert.equal(training.status, 'ASSIGNED')
  assert.match(training.note, /整改缺口/)
  const change = CHANGES.find((item) => item.ref === 'CC-2026-035')
  assert.equal(change.target_state, 'UNDER_REVIEW')
  assert.match(text(change), /治理缺口/)
  const fact = EXTRA_FACTS.find((item) => item.id === 'DMS-DOC-261128-01')
  assert.equal(fact.payload.effective_at, '2026-11-28T00:00:00Z')
  assert.match(text(fact), /治理缺口/)
})

test('record retention separates 24-month shelf life from zero months after expiry', () => {
  assert.equal(RETENTION.shelf_life_months, 24)
  assert.equal(RETENTION.months_after_shelf_life, 0)
  assert.equal(RETENTION.retain_years_after_release, 5)
  assert.match(RETENTION.basis, /2025年第107号/)
  assert.match(RETENTION.basis, /取.*晚/)
  assert.doesNotMatch(RETENTION.basis, /2014年第64号/)
})

test('December 5 sterility observation cannot certify a batch sterilized on December 4', () => {
  const observation = INSPECTIONS.find(item => item.id === 'LIMS-FP-261205-02')
  assert.equal(observation.status, 'PENDING')
  assert.equal(observation.value, null)
  assert.match(observation.detail, /培养.*未结束|尚未.*最终/)
  assert.match(byLot.get('IVB-261203-01').hold, /无菌.*未.*完成|待.*无菌/)
})

test('finished inventory reconciles production, shipments and segregated recall returns', () => {
  assert.ok(Array.isArray(demoData.FINISHED_INVENTORY))
  const inventory = demoData.FINISHED_INVENTORY
  assert.equal(inventory.length, LOTS.filter(lot => lot.kind === 'FINISHED').length)
  for (const stock of inventory) {
    const lot = byLot.get(stock.lot_ref)
    const shipped = SHIPMENTS.filter(item => item.lot_ref === lot.lot_ref)
      .reduce((sum, item) => sum + item.quantity, 0)
    const returned = RECALL.quantities.allocations.filter(item =>
      item.lot_ref.split('/')[0] === lot.lot_ref && item.category === 'RECOVERED_PENDING_DISPOSAL')
      .reduce((sum, item) => sum + item.quantity, 0)
    assert.equal(stock.shipped_quantity, shipped)
    assert.equal(stock.returned_quarantine_quantity, returned)
    assert.equal(stock.quantity + shipped - returned, lot.quantity)
    assert.ok(stock.quantity >= 0)
    assert.equal(stock.available_quantity + stock.held_quantity, stock.quantity)
    if (lot.hold) assert.equal(stock.available_quantity, 0)
  }
  assert.equal(inventory.find(item => item.lot_ref === 'IVB-260915-01').quantity, 600)
  const recallStock = inventory.find(item => item.lot_ref === 'IVB-261120-03')
  assert.equal(recallStock.quantity, 12000)
  assert.equal(recallStock.returned_quarantine_quantity, 6000)
  assert.equal(recallStock.available_quantity, 0)
})

test('pending sterility keeps the December sales order blocked rather than inventing a shipment', () => {
  const lotRef = 'IVB-261203-01'
  assert.equal(SHIPMENTS.filter(item => item.lot_ref === lotRef).length, 0)
  const order = EXTRA_FACTS.find(item => item.id === 'ERP-SO-261204-0402')
  assert.equal(order.payload.quantity, 3000)
  assert.equal(order.payload.lot_ref, lotRef)
  assert.equal(order.payload.status, 'BLOCKED_PENDING_RELEASE')
})

test('EO aeration completes before residual sampling and completed cycle-record review', () => {
  const cycle = byLot.get('EO-261204-01')
  const completed = time(cycle.occurred_at) + (cycle.cycle.exposure_hours + cycle.cycle.aeration_hours) * 3600000
  for (const inspection of INSPECTIONS.filter(item => item.lot_ref === 'IVB-261203-01')) {
    assert.ok(time(inspection.occurred_at) >= completed, inspection.id)
  }
  for (const duty of DUTY_FACTS.filter(item => item.result === 'DONE' && item.post === '灭菌柜次记录审核')) {
    const reviewed = byLot.get(duty.items.match(/EO-\d{6}-\d{2}/)[0])
    const finished = time(reviewed.occurred_at) + (reviewed.cycle.exposure_hours + reviewed.cycle.aeration_hours) * 3600000
    assert.ok(time(`${duty.date}T08:30:00Z`) >= finished, duty.items)
  }
})

test('SQL generator imports without writing files or printing and exports a pure renderer', () => {
  assert.equal(sqlProcess(''), '')
  const output = sqlProcess('process.stdout.write(String(typeof sql.renderDocumentsSql));')
  assert.equal(output, 'function')
})

test('SQL uses DMS effective date for V4 and the exact same V3 supersession boundary', () => {
  const sql = sqlProcess('process.stdout.write(sql.renderDocumentsSql());')
  const repeat = sqlProcess('process.stdout.write(sql.renderDocumentsSql());')
  assert.equal(sql, repeat)
  assert.equal(sql.split('\n').filter((line) => line.startsWith('INSERT INTO')).length, DOCUMENTS.length)
  const effectiveAt = EXTRA_FACTS.find((item) => item.id === 'DMS-DOC-261128-01').payload.effective_at
  const lines = sql.split('\n').filter((line) => line.startsWith('INSERT INTO') && line.includes("'SOP-ST-005'"))
  assert.equal(lines.length, 2)
  const current = DOCUMENTS.find((item) => item.doc_no === 'SOP-ST-005' && item.version === 'V4.0')
  const old = DOCUMENTS.find((item) => item.doc_no === 'SOP-ST-005' && item.version === 'V3.0')
  assert.equal(current.effective_at, effectiveAt)
  assert.equal(old.superseded_until, effectiveAt)
  const currentLine = lines.find((line) => line.includes("'V4.0'"))
  const oldLine = lines.find((line) => line.includes("'V3.0'"))
  assert.ok(currentLine.includes(`TRUE, '${effectiveAt}', NULL, '${effectiveAt}') ON CONFLICT`))
  assert.ok(oldLine.includes(`TRUE, '${old.effective_at}', '${effectiveAt}', '${old.effective_at}') ON CONFLICT`))
  assert.match(sql, /治理缺口/)
  assert.ok(sql.split('\n').find(line => line.startsWith('INSERT INTO') && line.includes("'QM-2026'")).includes('gen_random_uuid()'))
})
