import { describe, expect, it, vi } from 'vitest'
import { createApiClient } from '@/shared/api/client'
import { createQmsDataApi } from '@/shared/api/qmsData'

interface RecordedRequest {
  url: string
  method: string
  headers: Record<string, string>
  body: unknown
}

function harness(responses: Record<string, unknown>) {
  const requests: RecordedRequest[] = []
  const fetchImpl = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input)
    const headers = Object.fromEntries(new Headers(init?.headers).entries())
    requests.push({
      url,
      method: init?.method ?? 'GET',
      headers,
      body: init?.body === undefined ? undefined : JSON.parse(String(init.body)),
    })
    const qualified = `${init?.method ?? 'GET'} ${url}`
    const methodKey = Object.keys(responses).find(
      (candidate) => /^(GET|POST|PATCH|PUT|DELETE) /.test(candidate) && qualified.includes(candidate),
    )
    const key = methodKey ?? Object.keys(responses).find((candidate) => url.includes(candidate))
    if (key === undefined) throw new Error(`unexpected request: ${url}`)
    return new Response(JSON.stringify(responses[key]), {
      status: 200,
      headers: { 'content-type': 'application/json' },
    })
  }) as unknown as typeof fetch

  const client = createApiClient({ baseUrl: '', getToken: () => 'token-1', fetchImpl })
  return { api: createQmsDataApi(client), requests }
}

const eventWire = {
  id: 'event-1',
  biz_code: 'QE-001',
  title: '巴氏杀菌 CCP 越限',
  description: '杀菌温度持续低于关键限值。',
  severity: 'MAJOR',
  status: 'AI_DRAFTED',
  version: 3,
  origin: 'AI_DRAFTED',
  created_by_kind: 'AGENT',
  trait_ref: 'food.temperature_excursion',
  trait_payload: { measured_value: 92 },
  citations: [
    {
      ref_type: 'CONTROLLED_DOCUMENT',
      ref_id: 'doc-1',
      version: '1.0',
      quote: '杀菌温度不得低于 72℃。',
    },
  ],
  source_refs: [
    {
      ref_type: 'SOURCE_RECORD_VERSION',
      ref_id: 'LIMS-100',
      version: '3',
    },
  ],
  closure_assessment: {
    is_clear: false,
    blockers: [{ code: 'ABNORMAL_TEST', detail: 'MICRO-01' }],
  },
  closed_at: null,
}

describe('QMS 数据适配层', () => {
  it('把事件详情映射为领域模型', async () => {
    const { api } = harness({ '/api/v1/events/event-1': eventWire })

    const event = await api.getEvent('event-1')

    expect(event.id).toBe('event-1')
    expect(event.bizCode).toBe('QE-001')
    expect(event.status).toBe('AI_DRAFTED')
    expect(event.version).toBe(3)
    expect(event.createdByKind).toBe('AGENT')
    expect(event.citations[0]).toEqual({
      refType: 'CONTROLLED_DOCUMENT',
      refId: 'doc-1',
      version: '1.0',
      quote: '杀菌温度不得低于 72℃。',
    })
    expect(event.sourceRefs[0]).toEqual({
      refType: 'SOURCE_RECORD_VERSION',
      refId: 'LIMS-100',
      version: '3',
    })
    expect(event.closure).toEqual({
      isClear: false,
      blockers: [{ code: 'ABNORMAL_TEST', detail: 'MICRO-01' }],
    })
    expect(event.closedAt).toBeNull()
  })

  it('容忍缺省的可选字段', async () => {
    const { api } = harness({
      '/api/v1/events/event-2': {
        id: 'event-2',
        title: '无来源事件',
        description: '',
        severity: 'MINOR',
        status: 'OPEN',
        version: 1,
        origin: 'DETERMINISTIC_RULE',
        created_by_kind: 'SYSTEM',
        closure_assessment: { is_clear: true, blockers: [] },
      },
    })

    const event = await api.getEvent('event-2')

    expect(event.bizCode).toBeNull()
    expect(event.traitRef).toBeNull()
    expect(event.citations).toEqual([])
    expect(event.sourceRefs).toEqual([])
  })

  it('规则生成的事件没有 Trait 载荷时映射为空对象', async () => {
    const { api } = harness({
      '/api/v1/events/event-3': {
        id: 'event-3',
        title: '确定性规则事件',
        description: '',
        severity: 'MAJOR',
        status: 'OPEN',
        version: 1,
        origin: 'DETERMINISTIC_RULE',
        created_by_kind: 'SYSTEM',
        trait_ref: null,
        trait_payload: null,
        citations: [],
        source_refs: [{ ref_type: 'SOURCE_RECORD_VERSION', ref_id: 'src-9', version: '1' }],
        closure_assessment: { is_clear: true, blockers: [] },
      },
    })

    const event = await api.getEvent('event-3')

    expect(event.traitRef).toBeNull()
    expect(event.traitPayload).toEqual({})
  })

  it('事件列表读取 items', async () => {
    const { api, requests } = harness({ '/api/v1/events': { items: [eventWire] } })

    const events = await api.listEvents()

    expect(requests[0]?.url).toContain('/api/v1/events')
    expect(events).toHaveLength(1)
    expect(events[0]?.title).toBe('巴氏杀菌 CCP 越限')
  })

  it('修订携带 If-Match 与幂等键', async () => {
    const { api, requests } = harness({
      '/api/v1/events/event-1': { version: 4, diff: { description: { from: 'a', to: 'b' } } },
    })

    await api.reviseEvent({
      eventId: 'event-1',
      version: 3,
      description: '补充现场核实结果。',
      reasonForChange: '现场复核',
    })

    const request = requests[0]
    expect(request?.method).toBe('PATCH')
    expect(request?.url).toBe('/api/v1/events/event-1')
    expect(request?.headers['if-match']).toBe('"3"')
    expect(request?.headers['idempotency-key']).toBeTruthy()
    expect(request?.body).toEqual({
      changes: { description: '补充现场核实结果。' },
      reason_for_change: '现场复核',
      dry_run: false,
    })
  })

  it('关闭签署附带目标状态，审阅签署不附带', async () => {
    const { api, requests } = harness({
      '/api/v1/events/event-1/esign': {
        signature: { id: 'sig-1' },
        event: eventWire,
        outbox_message_id: 'outbox-1',
      },
    })

    await api.signEvent({ eventId: 'event-1', password: 'QaPass123!', signingMeaning: 'CLOSE' })
    await api.signEvent({ eventId: 'event-1', password: 'QaPass123!', signingMeaning: 'REVIEW' })

    expect(requests[0]?.body).toEqual({
      password: 'QaPass123!',
      signing_meaning: 'CLOSE',
      to_state: 'CLOSED',
      dry_run: false,
    })
    expect(requests[1]?.body).toEqual({
      password: 'QaPass123!',
      signing_meaning: 'REVIEW',
      dry_run: false,
    })
  })

  it('围堵列表按事件过滤并映射指令与证据', async () => {
    const { api } = harness({
      '/api/v1/containment-actions': {
        items: [
          {
            id: 'ca-1',
            event_id: 'event-1',
            action_type: 'LOT_HOLD',
            hold_reason: 'MICROBIOLOGICAL',
            target_source_system: 'WMS',
            target_ref: 'LOT-2026-0001',
            command_id: 'CMD-1',
            status: 'ACKNOWLEDGED',
            actual_state: null,
            verified_at: null,
            evidence: [{ ref_type: 'SOURCE_RECORD_VERSION', ref_id: 'src-2', version: '1' }],
          },
          {
            id: 'ca-2',
            event_id: 'event-2',
            action_type: 'LINE_STOP',
            target_source_system: 'MES',
            target_ref: 'LINE-1',
            command_id: 'CMD-2',
            status: 'PENDING',
            actual_state: null,
            verified_at: null,
            evidence: [],
          },
        ],
      },
    })

    const actions = await api.listContainmentActions('event-1')

    expect(actions).toHaveLength(1)
    expect(actions[0]).toEqual({
      id: 'ca-1',
      actionType: 'LOT_HOLD',
      instruction: 'LOT_HOLD LOT-2026-0001',
      status: 'ACKNOWLEDGED',
      commandId: 'CMD-1',
      sourceSystem: 'WMS',
      actualState: null,
      evidence: ['SOURCE_RECORD_VERSION · src-2 · v1'],
      verifiedAt: null,
    })
  })

  it('创建围堵动作时提交目标与期限并映射指令', async () => {
    const { api, requests } = harness({
      '/api/v1/containment-actions': {
        id: 'ca-9',
        event_id: 'event-1',
        action_type: 'LOT_HOLD',
        target_source_system: 'WMS',
        target_ref: 'LOT-2026-0001',
        command_id: 'CMD-9',
        status: 'PENDING',
        actual_state: null,
        verified_at: null,
        evidence: [],
      },
    })

    const action = await api.createContainmentAction({
      eventId: 'event-1',
      actionType: 'LOT_HOLD',
      holdReason: 'MICROBIOLOGICAL',
      targetSourceSystem: 'WMS',
      targetRef: 'LOT-2026-0001',
      quantity: 100,
      unit: 'kg',
      deadlineAt: '2027-01-01T00:00:00Z',
    })

    expect(requests[0]?.method).toBe('POST')
    expect(requests[0]?.url).toBe('/api/v1/containment-actions')
    expect(requests[0]?.headers['idempotency-key']).toBeTruthy()
    expect(requests[0]?.body).toEqual({
      event_id: 'event-1',
      action_type: 'LOT_HOLD',
      hold_reason: 'MICROBIOLOGICAL',
      target_source_system: 'WMS',
      target_ref: 'LOT-2026-0001',
      quantity: 100,
      unit: 'kg',
      deadline_at: '2027-01-01T00:00:00Z',
      dry_run: false,
    })
    expect(action).toEqual({
      id: 'ca-9',
      actionType: 'LOT_HOLD',
      instruction: 'LOT_HOLD LOT-2026-0001',
      status: 'PENDING',
      commandId: 'CMD-9',
      sourceSystem: 'WMS',
      actualState: null,
      evidence: [],
      verifiedAt: null,
    })
  })

  it('审计列表按对象过滤并保留载荷', async () => {
    const { api } = harness({
      '/api/v1/audit': {
        items: [
          {
            seq: 7,
            action: 'QUALITY_EVENT_DRAFTED',
            category: 'QUALITY',
            actor_kind: 'AGENT',
            object_type: 'QUALITY_EVENT',
            object_id: 'event-1',
            payload: { origin: 'AI_DRAFTED' },
            record_hash: 'a'.repeat(64),
            occurred_at: '2026-12-05T01:00:00Z',
          },
          {
            seq: 8,
            action: 'SECURITY_AGENT_G3_REJECTED',
            category: 'SECURITY',
            actor_kind: 'AGENT',
            object_type: 'QUALITY_EVENT',
            object_id: 'event-2',
            payload: {},
            record_hash: 'b'.repeat(64),
            created_at: '2026-12-05T02:00:00Z',
          },
        ],
      },
    })

    const entries = await api.listAuditEntries('event-1')

    expect(entries).toHaveLength(1)
    expect(entries[0]).toEqual({
      id: 'seq-7',
      action: 'QUALITY_EVENT_DRAFTED',
      category: 'QUALITY',
      actorKind: 'AGENT',
      objectId: 'event-1',
      occurredAt: '2026-12-05T01:00:00Z',
      payload: { origin: 'AI_DRAFTED' },
    })
  })

  it('审计列表含无对象记录时仍能按对象过滤', async () => {
    const { api } = harness({
      '/api/v1/audit': {
        items: [
          {
            seq: 1,
            action: 'TENANT_GENESIS',
            category: 'SYSTEM',
            actor_kind: 'SYSTEM',
            object_type: null,
            object_id: null,
            correlation_id: null,
            request_id: null,
            payload: {},
            occurred_at: '2026-12-05T00:00:00Z',
          },
          {
            seq: 7,
            action: 'SECURITY_AGENT_G3_REJECTED',
            category: 'SECURITY',
            actor_kind: 'AGENT',
            object_type: 'QUALITY_EVENT',
            object_id: 'event-1',
            payload: {},
            occurred_at: '2026-12-05T01:00:00Z',
          },
        ],
      },
    })

    const entries = await api.listAuditEntries('event-1')

    expect(entries).toHaveLength(1)
    expect(entries[0]?.action).toBe('SECURITY_AGENT_G3_REJECTED')
  })

  it('哈希链验真结果映射为领域模型', async () => {
    const { api } = harness({
      '/api/v1/audit/verify': {
        valid: false,
        checked: 42,
        broken_at_seq: 17,
        limitation: '仅能发现未同步的篡改',
      },
    })

    const result = await api.verifyAuditChain()

    expect(result).toEqual({
      valid: false,
      checkedRows: 42,
      brokenSeqId: 17,
      tipHash: null,
      limitation: '仅能发现未同步的篡改',
    })
  })

  it('创建 CAPA 计划时提交完整计划并映射响应', async () => {
    const { api, requests } = harness({
      '/api/v1/capas': {
        id: 'capa-1',
        title: '冷链偏离 CAPA',
        root_cause: '转运车保温失效',
        criteria: '观察窗口内无再次偏离',
        metric: 'excursion_count',
        observation_window_start: '2026-11-01T00:00:00Z',
        observation_window_end: '2026-12-01T00:00:00Z',
        owner_actor_id: 'actor-qa',
        reviewer_actor_id: 'actor-director',
        due_date: '2026-12-31T00:00:00Z',
      },
    })

    const capa = await api.createCapa({
      eventId: 'event-1',
      title: '冷链偏离 CAPA',
      rootCause: '转运车保温失效',
      rootCauseEvidence: [{ refType: 'SOURCE_RECORD_VERSION', refId: 'src-1', version: '1' }],
      criteria: '观察窗口内无再次偏离',
      metric: 'excursion_count',
      observationWindowStart: '2026-11-01T00:00:00Z',
      observationWindowEnd: '2026-12-01T00:00:00Z',
      ownerActorId: 'actor-qa',
      reviewerActorId: 'actor-director',
      dueDate: '2026-12-31T00:00:00Z',
    })

    expect(requests[0]?.method).toBe('POST')
    expect(requests[0]?.url).toBe('/api/v1/capas')
    expect(requests[0]?.headers['idempotency-key']).toBeTruthy()
    expect(requests[0]?.body).toEqual({
      event_id: 'event-1',
      title: '冷链偏离 CAPA',
      root_cause: '转运车保温失效',
      root_cause_evidence: [{ ref_type: 'SOURCE_RECORD_VERSION', ref_id: 'src-1', version: '1' }],
      criteria: '观察窗口内无再次偏离',
      metric: 'excursion_count',
      observation_window_start: '2026-11-01T00:00:00Z',
      observation_window_end: '2026-12-01T00:00:00Z',
      owner_actor_id: 'actor-qa',
      reviewer_actor_id: 'actor-director',
      due_date: '2026-12-31T00:00:00Z',
      dry_run: false,
    })
    expect(capa).toEqual({
      id: 'capa-1',
      title: '冷链偏离 CAPA',
      rootCause: '转运车保温失效',
      criteria: '观察窗口内无再次偏离',
      metric: 'excursion_count',
      observationWindowStart: '2026-11-01T00:00:00Z',
      observationWindowEnd: '2026-12-01T00:00:00Z',
      ownerActorId: 'actor-qa',
      reviewerActorId: 'actor-director',
      dueDate: '2026-12-31T00:00:00Z',
    })
  })

  it('CAPA 响应缺省字段时回退到提交内容且不带事件时省略 event_id', async () => {
    const { api, requests } = harness({ '/api/v1/capas': { id: 'capa-2' } })

    const capa = await api.createCapa({
      eventId: null,
      title: '无事件 CAPA',
      rootCause: '原因',
      rootCauseEvidence: [{ refType: 'SOURCE_RECORD_VERSION', refId: 'src-1', version: '1' }],
      criteria: '标准',
      metric: 'metric',
      observationWindowStart: '2026-11-01T00:00:00Z',
      observationWindowEnd: '2026-12-01T00:00:00Z',
      ownerActorId: 'actor-qa',
      reviewerActorId: 'actor-director',
      dueDate: '2026-12-31T00:00:00Z',
    })

    expect(requests[0]?.body).not.toHaveProperty('event_id')
    expect(capa.id).toBe('capa-2')
    expect(capa.title).toBe('无事件 CAPA')
    expect(capa.criteria).toBe('标准')
  })

  it('提交有效性结论并映射重新打开结果', async () => {
    const { api, requests } = harness({
      '/api/v1/capas/capa-1/effectiveness': {
        status: 'REOPENED',
        reopen: true,
        escalate: true,
        reopened_count: 2,
      },
    })

    const result = await api.submitCapaEffectiveness({
      capaId: 'capa-1',
      outcome: 'INEFFECTIVE',
      evidence: [{ refType: 'SOURCE_RECORD_VERSION', refId: 'src-1', version: '1' }],
      reviewerActorId: 'actor-director',
      reviewedAt: '2026-12-02T00:00:00Z',
      metricResult: '1 次偏离',
    })

    expect(requests[0]?.url).toBe('/api/v1/capas/capa-1/effectiveness')
    expect(requests[0]?.body).toEqual({
      outcome: 'INEFFECTIVE',
      evidence: [{ ref_type: 'SOURCE_RECORD_VERSION', ref_id: 'src-1', version: '1' }],
      reviewer_actor_id: 'actor-director',
      reviewed_at: '2026-12-02T00:00:00Z',
      metric_result: '1 次偏离',
      dry_run: false,
    })
    expect(result).toEqual({
      status: 'REOPENED',
      reopen: true,
      escalate: true,
      reopenedCount: 2,
    })
  })

  it('创建召回并读取召回列表', async () => {
    const { api, requests } = harness({
      'POST /api/v1/recalls': {
        id: 'recall-1',
        recall_level: 'LEVEL_2',
        scope: 'LOT-2026-0001 and downstream',
        started_at: '2026-12-05T00:00:00Z',
      },
      '/api/v1/recalls': {
        items: [
          {
            id: 'recall-1',
            recall_level: 'LEVEL_2',
            scope: 'LOT-2026-0001 and downstream',
            started_at: '2026-12-05T00:00:00Z',
          },
        ],
      },
    })

    const created = await api.createRecall({
      recallLevel: 'LEVEL_2',
      scope: 'LOT-2026-0001 and downstream',
      startedAt: '2026-12-05T00:00:00Z',
    })
    const recalls = await api.listRecalls()

    expect(requests[0]?.method).toBe('POST')
    expect(requests[0]?.body).toEqual({
      recall_level: 'LEVEL_2',
      scope: 'LOT-2026-0001 and downstream',
      started_at: '2026-12-05T00:00:00Z',
      dry_run: false,
    })
    expect(created).toEqual({
      id: 'recall-1',
      recallLevel: 'LEVEL_2',
      scope: 'LOT-2026-0001 and downstream',
      startedAt: '2026-12-05T00:00:00Z',
    })
    expect(requests[1]?.method).toBe('GET')
    expect(recalls).toHaveLength(1)
    expect(recalls[0]?.id).toBe('recall-1')
  })

  it('提交召回数量核对并映射平衡结果', async () => {
    const { api, requests } = harness({
      '/api/v1/recalls/recall-1/quantities': {
        difference: 60,
        balanced: false,
        categories: { INVENTORY_HELD: 100, DISPOSED: 50, UNRECOVERED: 50 },
        explanations_count: 1,
      },
    })

    const result = await api.submitRecallQuantities({
      recallId: 'recall-1',
      asOf: '2026-12-05T01:00:00Z',
      affectedQuantity: 260,
      unit: 'kg',
      allocations: [
        { lotRef: 'LOT-A', quantity: 100, unit: 'kg', category: 'INVENTORY_HELD' },
        { lotRef: 'LOT-B', quantity: 50, unit: 'kg', category: 'DISPOSED' },
      ],
      explanations: [
        { difference: 110, reason: '承运回执未对账', namedOwner: 'warehouse-lead@example.test' },
      ],
    })

    expect(requests[0]?.url).toBe('/api/v1/recalls/recall-1/quantities')
    expect(requests[0]?.body).toEqual({
      as_of: '2026-12-05T01:00:00Z',
      affected_quantity: 260,
      unit: 'kg',
      allocations: [
        { lot_ref: 'LOT-A', quantity: 100, unit: 'kg', category: 'INVENTORY_HELD' },
        { lot_ref: 'LOT-B', quantity: 50, unit: 'kg', category: 'DISPOSED' },
      ],
      explanations: [
        {
          difference: 110,
          reason: '承运回执未对账',
          named_owner: 'warehouse-lead@example.test',
        },
      ],
      dry_run: false,
    })
    expect(result).toEqual({
      difference: 60,
      balanced: false,
      categories: { INVENTORY_HELD: 100, DISPOSED: 50, UNRECOVERED: 50 },
      explanationsCount: 1,
    })
  })

  it('状态流转提交目标状态与原因', async () => {
    const { api, requests } = harness({
      '/api/v1/events/event-1/transition': { version: 4, status: 'OPEN' },
    })

    await api.transitionEvent({ eventId: 'event-1', toState: 'OPEN', reason: '人工复核通过' })

    expect(requests[0]?.method).toBe('POST')
    expect(requests[0]?.url).toBe('/api/v1/events/event-1/transition')
    expect(requests[0]?.headers['idempotency-key']).toBeTruthy()
    expect(requests[0]?.body).toEqual({
      to_state: 'OPEN',
      reason: '人工复核通过',
      dry_run: false,
    })
  })

  it('Auto-OQ 报告映射为领域模型', async () => {
    const { api } = harness({
      '/api/v1/auto-oq/run': {
        checks: [
          { id: 'G3_BLOCK', result: 'PASS', title: 'G3 拦截', detail: '403' },
          { id: 'RLS', result: 'FAIL' },
        ],
        disclaimer: 'Auto-OQ 是测试证据，不是认证结论',
      },
    })

    const report = await api.runAutoOq()

    expect(report.disclaimer).toBe('Auto-OQ 是测试证据，不是认证结论')
    expect(report.cases).toEqual([
      { id: 'G3_BLOCK', title: 'G3 拦截', status: 'PASSED', detail: '403' },
      { id: 'RLS', title: 'RLS', status: 'FAILED', detail: '' },
    ])
  })
})
