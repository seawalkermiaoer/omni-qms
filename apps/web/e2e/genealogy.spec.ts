import { expect, test } from '@playwright/test'
import { AGENT_TOKEN, QA, SOURCE_TOKEN, call, errorCode, listAuditEntries, loginApi, must, uniqueRef } from './support/api'

/**
 * 最终方案第 3.2 与 7.2 节：批以「厂区／源系统／批次主键」联合识别，同名批号不碰撞，
 * 物料版本、混拆批数量守恒、单位换算与时区都明确；缺边不能得出“全部安全”。
 */

interface TraceNode {
  site_id: string
  source_system: string
  lot_key: string
  lot_ref: string | null
}

interface TraceFlow {
  node: TraceNode
  base_unit: string
  quantity: number
  edge_count: number
}

interface Trace {
  complete: boolean
  coverage: string
  all_safe_claim_permitted: boolean
  nodes: TraceNode[]
  inputs: TraceFlow[]
  outputs: TraceFlow[]
  blockers: Array<{ code: string; message: string }>
  ambiguous_lot_refs: string[]
}

interface LotInput {
  siteId?: string
  sourceSystem?: string
  lotKey: string
  lotRef: string
  lotKind: 'RAW' | 'INTERMEDIATE' | 'FINISHED'
  materialRef?: string
  materialVersion?: string
  supplierLotRef?: string
  expiryAt?: string
}

interface EdgeInput {
  fromSiteId?: string
  fromSourceSystem?: string
  fromLotKey: string
  toSiteId?: string
  toSourceSystem?: string
  toLotKey: string
  edgeKind?: 'CONSUMPTION' | 'SPLIT' | 'MIX'
  quantity: number
  unit: string
  occurredAt: string
}

async function registerLot(token: string, input: LotInput): Promise<void> {
  must(
    await call('POST', '/api/v1/genealogy/lots', {
      token,
      body: {
        site_id: input.siteId ?? 'SITE-A',
        source_system: input.sourceSystem ?? 'MES',
        lot_key: input.lotKey,
        lot_ref: input.lotRef,
        lot_kind: input.lotKind,
        material_ref: input.materialRef ?? 'MILK-POWDER',
        material_version: input.materialVersion ?? 'V1',
        supplier_lot_ref: input.supplierLotRef ?? null,
        expiry_at: input.expiryAt ?? null,
        dry_run: false,
      },
    }),
    201,
    `register lot ${input.lotKey}`,
  )
}

async function recordEdge(token: string, input: EdgeInput): Promise<void> {
  must(
    await call('POST', '/api/v1/genealogy/edges', {
      token,
      body: {
        from_site_id: input.fromSiteId ?? 'SITE-A',
        from_source_system: input.fromSourceSystem ?? 'MES',
        from_lot_key: input.fromLotKey,
        to_site_id: input.toSiteId ?? 'SITE-A',
        to_source_system: input.toSourceSystem ?? 'MES',
        to_lot_key: input.toLotKey,
        edge_kind: input.edgeKind ?? 'CONSUMPTION',
        quantity: input.quantity,
        unit: input.unit,
        occurred_at: input.occurredAt,
        source_system: 'MES',
        dry_run: false,
      },
    }),
    201,
    `record edge ${input.fromLotKey} -> ${input.toLotKey}`,
  )
}

async function trace(
  token: string,
  direction: 'trace-back' | 'trace-forward',
  siteId: string,
  sourceSystem: string,
  lotKey: string,
): Promise<Trace> {
  return must<Trace>(
    await call<Trace>(
      'GET',
      `/api/v1/genealogy/${direction}?site_id=${siteId}&source_system=${sourceSystem}&lot_key=${lotKey}`,
      { token },
    ),
    200,
    `${direction} ${lotKey}`,
  )
}

function blockerCodes(result: Trace): string[] {
  return result.blockers.map((blocker) => blocker.code)
}

function reached(result: Trace): string[] {
  return result.nodes.map((node) => node.lot_key)
}

test.describe('批谱系反查与正查', () => {
  test('成品反查全部投入、原料正查受影响成品，且完整覆盖也不得声称全部安全', async () => {
    const qa = await loginApi(QA)
    const raw1 = uniqueRef('RAW-1')
    const raw2 = uniqueRef('RAW-2')
    const inter = uniqueRef('INTER-1')
    const finished = uniqueRef('FIN-1')

    for (const lot of [
      { lotKey: raw1, lotRef: raw1, lotKind: 'RAW' as const, supplierLotRef: 'SUP-LOT-1', expiryAt: '2027-01-01T00:00:00Z' },
      { lotKey: raw2, lotRef: raw2, lotKind: 'RAW' as const, supplierLotRef: 'SUP-LOT-2', expiryAt: '2027-01-01T00:00:00Z' },
      { lotKey: inter, lotRef: inter, lotKind: 'INTERMEDIATE' as const, materialRef: 'BLEND' },
      { lotKey: finished, lotRef: finished, lotKind: 'FINISHED' as const, materialRef: 'BLEND' },
    ]) {
      await registerLot(SOURCE_TOKEN, lot)
    }

    await recordEdge(SOURCE_TOKEN, {
      fromLotKey: raw1,
      toLotKey: inter,
      quantity: 2,
      unit: 'kg',
      occurredAt: '2026-11-01T08:00:00Z',
    })
    await recordEdge(SOURCE_TOKEN, {
      fromLotKey: raw2,
      toLotKey: inter,
      quantity: 500,
      unit: 'g',
      occurredAt: '2026-11-01T08:05:00Z',
    })
    await recordEdge(SOURCE_TOKEN, {
      fromLotKey: inter,
      toLotKey: finished,
      quantity: 2.5,
      unit: 'kg',
      occurredAt: '2026-11-02T08:00:00Z',
    })

    const back = await trace(qa.token, 'trace-back', 'SITE-A', 'MES', finished)
    expect(back.complete).toBe(true)
    expect(back.coverage).toBe('COMPLETE')
    // 覆盖完整只说明链路齐全，绝不等于“全部安全”。
    expect(back.all_safe_claim_permitted).toBe(false)
    for (const lotKey of [finished, inter, raw1, raw2]) {
      expect(reached(back)).toContain(lotKey)
    }

    const normalized = back.inputs.find((item) => item.node.lot_key === inter)
    expect(normalized, '中间批必须带换算后的投入').toBeTruthy()
    expect(normalized?.base_unit).toBe('g')
    expect(normalized?.quantity).toBe(2500)

    const out = back.outputs.find((item) => item.node.lot_key === inter)
    expect(out, '中间批必须带换算后的产出').toBeTruthy()
    expect(out?.quantity).toBe(2500)

    const forward = await trace(qa.token, 'trace-forward', 'SITE-A', 'MES', raw1)
    expect(forward.complete).toBe(true)
    expect(reached(forward)).toContain(finished)

    const audit = await listAuditEntries(qa.token)
    expect(audit.some((item) => item.action === 'GENEALOGY_LOT_REGISTERED'), '批号登记必须留痕').toBe(true)
    expect(audit.some((item) => item.action === 'GENEALOGY_EDGE_RECORDED'), '投料边必须留痕').toBe(true)
  })

  test('缺来源边时不得得出“全部安全”', async () => {
    const qa = await loginApi(QA)
    const inter = uniqueRef('INTER-1')
    const finished = uniqueRef('FIN-1')

    await registerLot(SOURCE_TOKEN, { lotKey: inter, lotRef: inter, lotKind: 'INTERMEDIATE', materialRef: 'BLEND' })
    await registerLot(SOURCE_TOKEN, { lotKey: finished, lotRef: finished, lotKind: 'FINISHED', materialRef: 'BLEND' })
    await recordEdge(SOURCE_TOKEN, {
      fromLotKey: inter,
      toLotKey: finished,
      quantity: 1,
      unit: 'kg',
      occurredAt: '2026-11-02T08:00:00Z',
    })

    const back = await trace(qa.token, 'trace-back', 'SITE-A', 'MES', finished)
    expect(back.complete).toBe(false)
    expect(back.coverage).toBe('INCOMPLETE')
    expect(back.all_safe_claim_permitted).toBe(false)
    expect(blockerCodes(back)).toEqual(['GENEALOGY_SOURCE_MISSING'])
  })

  test('过期原料投料必须被报告', async () => {
    const qa = await loginApi(QA)
    const raw = uniqueRef('RAW-1')
    const finished = uniqueRef('FIN-1')

    await registerLot(SOURCE_TOKEN, {
      lotKey: raw,
      lotRef: raw,
      lotKind: 'RAW',
      supplierLotRef: 'SUP-LOT-1',
      expiryAt: '2026-10-01T00:00:00Z',
    })
    await registerLot(SOURCE_TOKEN, { lotKey: finished, lotRef: finished, lotKind: 'FINISHED', materialRef: 'BLEND' })
    await recordEdge(SOURCE_TOKEN, {
      fromLotKey: raw,
      toLotKey: finished,
      quantity: 1,
      unit: 'kg',
      occurredAt: '2026-11-02T08:00:00Z',
    })

    const back = await trace(qa.token, 'trace-back', 'SITE-A', 'MES', finished)
    expect(blockerCodes(back)).toEqual(['GENEALOGY_EXPIRED_INPUT'])
    expect(back.all_safe_claim_permitted).toBe(false)
  })

  test('同批号跨厂、跨源系统都不得串号，且歧义批号被标记', async () => {
    const qa = await loginApi(QA)
    const raw = uniqueRef('RAW-1')
    const finished = uniqueRef('FIN-1')

    for (const site of ['SITE-A', 'SITE-B']) {
      await registerLot(SOURCE_TOKEN, {
        siteId: site,
        lotKey: raw,
        lotRef: raw,
        lotKind: 'RAW',
        supplierLotRef: `SUP-${site}`,
        expiryAt: '2027-01-01T00:00:00Z',
      })
      await registerLot(SOURCE_TOKEN, { siteId: site, lotKey: finished, lotRef: finished, lotKind: 'FINISHED', materialRef: 'BLEND' })
      await recordEdge(SOURCE_TOKEN, {
        fromSiteId: site,
        fromLotKey: raw,
        toSiteId: site,
        toLotKey: finished,
        quantity: 1,
        unit: 'kg',
        occurredAt: '2026-11-02T08:00:00Z',
      })
    }

    // 同一厂区、同一批号，但源系统与批次主键不同，仍是两个物理批。
    for (const [system, lotKey] of [
      ['MES', `${raw}-MES`],
      ['WMS', `${raw}-WMS`],
    ] as const) {
      await registerLot(SOURCE_TOKEN, {
        sourceSystem: system,
        lotKey,
        lotRef: raw,
        lotKind: 'RAW',
        supplierLotRef: `SUP-${system}`,
        expiryAt: '2027-01-01T00:00:00Z',
      })
      await registerLot(SOURCE_TOKEN, {
        sourceSystem: system,
        lotKey: `${finished}-${system}`,
        lotRef: finished,
        lotKind: 'FINISHED',
        materialRef: 'BLEND',
      })
      await recordEdge(SOURCE_TOKEN, {
        fromSourceSystem: system,
        fromLotKey: lotKey,
        toSourceSystem: system,
        toLotKey: `${finished}-${system}`,
        quantity: 1,
        unit: 'kg',
        occurredAt: '2026-11-02T08:00:00Z',
      })
    }

    const back = await trace(qa.token, 'trace-back', 'SITE-A', 'MES', finished)
    expect(back.complete).toBe(true)
    for (const node of back.nodes) {
      expect(node.site_id, 'B 厂批号绝不能出现在 A 厂追溯里').toBe('SITE-A')
      expect(node.source_system, 'WMS 批号绝不能出现在 MES 追溯里').toBe('MES')
    }
    // 只按批号出报告会把多个物理批合并，所以歧义批号必须被标记。
    expect(back.ambiguous_lot_refs).toContain(raw)
    expect(back.ambiguous_lot_refs).toContain(finished)
  })

  test('物料版本必须明确，同一物料的两个版本不得并入同一批', async () => {
    const qa = await loginApi(QA)
    const raw1 = uniqueRef('RAW-1')
    const raw2 = uniqueRef('RAW-2')
    const inter = uniqueRef('INTER-1')

    await registerLot(SOURCE_TOKEN, {
      lotKey: raw1,
      lotRef: raw1,
      lotKind: 'RAW',
      materialRef: 'MILK-POWDER',
      materialVersion: 'V1',
      supplierLotRef: 'SUP-1',
    })
    await registerLot(SOURCE_TOKEN, {
      lotKey: raw2,
      lotRef: raw2,
      lotKind: 'RAW',
      materialRef: 'MILK-POWDER',
      materialVersion: 'V2',
      supplierLotRef: 'SUP-2',
    })
    await registerLot(SOURCE_TOKEN, {
      lotKey: inter,
      lotRef: inter,
      lotKind: 'INTERMEDIATE',
      materialRef: 'MILK-POWDER',
      materialVersion: 'V1',
    })
    await recordEdge(SOURCE_TOKEN, {
      fromLotKey: raw1,
      toLotKey: inter,
      edgeKind: 'MIX',
      quantity: 1,
      unit: 'kg',
      occurredAt: '2026-11-01T08:00:00Z',
    })
    await recordEdge(SOURCE_TOKEN, {
      fromLotKey: raw2,
      toLotKey: inter,
      edgeKind: 'MIX',
      quantity: 1,
      unit: 'kg',
      occurredAt: '2026-11-01T08:05:00Z',
    })

    const back = await trace(qa.token, 'trace-back', 'SITE-A', 'MES', inter)
    expect(back.complete).toBe(false)
    expect(blockerCodes(back)).toContain('GENEALOGY_MATERIAL_VERSION_MISMATCH')

    // 物料与版本是必填，缺一个就不予登记。
    const missing = await call('POST', '/api/v1/genealogy/lots', {
      token: SOURCE_TOKEN,
      body: {
        site_id: 'SITE-A',
        source_system: 'MES',
        lot_key: uniqueRef('RAW-NO-VERSION'),
        lot_ref: 'RAW-NO-VERSION',
        lot_kind: 'RAW',
        supplier_lot_ref: 'SUP-1',
        dry_run: false,
      },
    })
    expect(missing.status).toBe(422)
  })

  test('拆分批数量必须守恒，超出投入必须被报告', async () => {
    const qa = await loginApi(QA)
    const raw = uniqueRef('RAW-1')
    const inter = uniqueRef('INTER-1')
    const fin1 = uniqueRef('FIN-1')
    const fin2 = uniqueRef('FIN-2')

    await registerLot(SOURCE_TOKEN, {
      lotKey: raw,
      lotRef: raw,
      lotKind: 'RAW',
      supplierLotRef: 'SUP-1',
      expiryAt: '2027-01-01T00:00:00Z',
    })
    for (const lotKey of [inter, fin1, fin2]) {
      await registerLot(SOURCE_TOKEN, {
        lotKey,
        lotRef: lotKey,
        lotKind: lotKey === inter ? 'INTERMEDIATE' : 'FINISHED',
        materialRef: 'BLEND',
      })
    }

    await recordEdge(SOURCE_TOKEN, {
      fromLotKey: raw,
      toLotKey: inter,
      quantity: 2,
      unit: 'kg',
      occurredAt: '2026-11-01T08:00:00Z',
    })
    await recordEdge(SOURCE_TOKEN, {
      fromLotKey: inter,
      toLotKey: fin1,
      edgeKind: 'SPLIT',
      quantity: 1,
      unit: 'kg',
      occurredAt: '2026-11-02T08:00:00Z',
    })
    await recordEdge(SOURCE_TOKEN, {
      fromLotKey: inter,
      toLotKey: fin2,
      edgeKind: 'SPLIT',
      quantity: 1,
      unit: 'kg',
      occurredAt: '2026-11-02T08:05:00Z',
    })

    const back = await trace(qa.token, 'trace-back', 'SITE-A', 'MES', fin1)
    expect(back.complete).toBe(true)
    const split = back.outputs.find((item) => item.node.lot_key === inter)
    expect(split, '拆批必须报告换算后的产出').toBeTruthy()
    expect(split?.quantity).toBe(2000)
    expect(split?.edge_count).toBe(2)

    await recordEdge(SOURCE_TOKEN, {
      fromLotKey: inter,
      toLotKey: fin2,
      edgeKind: 'SPLIT',
      quantity: 1,
      unit: 'kg',
      occurredAt: '2026-11-02T09:00:00Z',
    })

    const over = await trace(qa.token, 'trace-back', 'SITE-A', 'MES', fin1)
    expect(over.complete).toBe(false)
    expect(blockerCodes(over)).toContain('GENEALOGY_QUANTITY_NOT_CONSERVED')
  })

  test('无时区时间戳拒写，未知单位与未注册批号拒写，Agent 不得写谱系', async () => {
    const qa = await loginApi(QA)
    const raw1 = uniqueRef('RAW-1')
    const raw2 = uniqueRef('RAW-2')
    const finished = uniqueRef('FIN-1')

    for (const lotKey of [raw1, raw2]) {
      await registerLot(SOURCE_TOKEN, {
        lotKey,
        lotRef: lotKey,
        lotKind: 'RAW',
        supplierLotRef: 'SUP-1',
        expiryAt: '2027-01-01T00:00:00Z',
      })
    }
    await registerLot(SOURCE_TOKEN, { lotKey: finished, lotRef: finished, lotKind: 'FINISHED', materialRef: 'BLEND' })
    await recordEdge(SOURCE_TOKEN, {
      fromLotKey: raw1,
      toLotKey: finished,
      quantity: 1,
      unit: 'kg',
      occurredAt: '2026-11-02T08:00:00Z',
    })
    await recordEdge(SOURCE_TOKEN, {
      fromLotKey: raw2,
      toLotKey: finished,
      quantity: 1,
      unit: 'L',
      occurredAt: '2026-11-02T08:00:00Z',
    })

    const back = await trace(qa.token, 'trace-back', 'SITE-A', 'MES', finished)
    expect(blockerCodes(back)).toEqual(['GENEALOGY_UNIT_INCOMPATIBLE'])

    // 无时区的本地时间不得入库，否则每次比较都取决于读取机器。
    const naive = await call('POST', '/api/v1/genealogy/edges', {
      token: SOURCE_TOKEN,
      body: {
        from_site_id: 'SITE-A',
        from_source_system: 'MES',
        from_lot_key: raw1,
        to_site_id: 'SITE-A',
        to_source_system: 'MES',
        to_lot_key: finished,
        edge_kind: 'CONSUMPTION',
        quantity: 1,
        unit: 'kg',
        occurred_at: '2026-11-03T08:00:00',
        source_system: 'MES',
        dry_run: false,
      },
    })
    expect(naive.status).toBe(422)
    expect(errorCode(naive.body)).toBe('GENEALOGY_TIMEZONE_REQUIRED')

    // 未知单位在写入时就被拒绝，而不是存下来以后悄悄丢掉。
    const unknownUnit = await call('POST', '/api/v1/genealogy/edges', {
      token: SOURCE_TOKEN,
      body: {
        from_site_id: 'SITE-A',
        from_source_system: 'MES',
        from_lot_key: raw1,
        to_site_id: 'SITE-A',
        to_source_system: 'MES',
        to_lot_key: finished,
        edge_kind: 'CONSUMPTION',
        quantity: 1,
        unit: 'bucket',
        occurred_at: '2026-11-03T08:00:00Z',
        source_system: 'MES',
        dry_run: false,
      },
    })
    expect(unknownUnit.status).toBe(422)
    expect(errorCode(unknownUnit.body)).toBe('GENEALOGY_UNIT_UNKNOWN')

    const unregistered = await call('POST', '/api/v1/genealogy/edges', {
      token: SOURCE_TOKEN,
      body: {
        from_site_id: 'SITE-A',
        from_source_system: 'MES',
        from_lot_key: uniqueRef('RAW-404'),
        to_site_id: 'SITE-A',
        to_source_system: 'MES',
        to_lot_key: finished,
        edge_kind: 'CONSUMPTION',
        quantity: 1,
        unit: 'kg',
        occurred_at: '2026-11-03T08:00:00Z',
        source_system: 'MES',
        dry_run: false,
      },
    })
    expect(unregistered.status).toBe(422)
    expect(errorCode(unregistered.body)).toBe('GENEALOGY_LOT_NOT_REGISTERED')

    const agent = await call('POST', '/api/v1/genealogy/lots', {
      token: AGENT_TOKEN,
      body: {
        site_id: 'SITE-A',
        source_system: 'MES',
        lot_key: uniqueRef('RAW-AGENT'),
        lot_ref: 'RAW-AGENT',
        lot_kind: 'RAW',
        material_ref: 'MILK-POWDER',
        material_version: 'V1',
        supplier_lot_ref: 'SUP-1',
        expiry_at: null,
        dry_run: false,
      },
    })
    expect(agent.status).toBe(403)
    expect(errorCode(agent.body)).toBe('AGENT_NOT_PERMITTED')
  })
})
