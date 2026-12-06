import { describe, expect, it, vi } from 'vitest'
import { render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { WorkbenchPage } from '@/features/workbench/WorkbenchPage'
import type { QmsDataApi } from '@/shared/api/data'
import type { ContainmentAction, QualityEvent } from '@/shared/types'

const event: QualityEvent = {
  id: 'event-1',
  bizCode: 'QE-001',
  title: '巴氏杀菌 CCP 越限',
  description: '杀菌温度持续低于关键限值。',
  severity: 'MAJOR',
  status: 'AI_DRAFTED',
  version: 1,
  origin: 'AI_DRAFTED',
  createdByKind: 'AGENT',
  traitRef: 'food.temperature_excursion',
  traitPayload: { measured_value: 92, limit_max: 90, unit: 'celsius' },
  citations: [
    {
      refType: 'CONTROLLED_DOCUMENT',
      refId: 'doc-1',
      version: '1.0',
      quote: '杀菌温度不得低于 72℃。',
    },
  ],
  sourceRefs: [],
  closure: { isClear: false, blockers: [{ code: 'CONTAINMENT_PENDING', detail: null }] },
  closedAt: null,
}

const clearEvent: QualityEvent = {
  ...event,
  closure: { isClear: true, blockers: [] },
}

const containment: ContainmentAction = {
  id: 'ca-1',
  actionType: 'LOT_HOLD',
  instruction: '冻结 LOT-2026-0001',
  status: 'ACKNOWLEDGED',
  commandId: 'CMD-001',
  sourceSystem: 'WMS',
  actualState: null,
  verificationKind: null, escalation: null,
  evidence: [],
  verifiedAt: null,
}

function fakeApi(overrides: Partial<QmsDataApi> = {}): QmsDataApi {
  return {
    listEvents: vi.fn(async () => [event]),
    getEvent: vi.fn(async () => event),
    reviseEvent: vi.fn(async () => undefined),
    signEvent: vi.fn(async () => undefined),
    transitionEvent: vi.fn(async () => undefined),
    listContainmentActions: vi.fn(async () => []),
    createContainmentAction: vi.fn(async () => containment ?? { id: 'ca-new', actionType: 'LOT_HOLD' as const, instruction: 'LOT_HOLD LOT-1', status: 'PENDING' as const, commandId: 'CMD-NEW', sourceSystem: 'WMS', actualState: null, verificationKind: null, escalation: null, evidence: [], verifiedAt: null }),
    listAuditEntries: vi.fn(async () => []),
    verifyAuditChain: vi.fn(async () => ({
      valid: true,
      checkedRows: 3,
      brokenSeqId: null,
      tipHash: 'abc123',
      limitation: '仅能发现未同步的篡改',
    })),
    runAutoOq: vi.fn(async () => ({
      disclaimer: 'Auto-OQ 是测试证据，不是认证结论',
      cases: [{ id: 'G3', title: 'G3 代理签署拦截', status: 'PASSED' as const, detail: '403' }],
      goldenLoop: [],
      goldenLoopNote: '',
      substitutesForCustomerAcceptance: false,
    })),
    createCapa: vi.fn(async () => {
      throw new Error('unused')
    }),
    submitCapaEffectiveness: vi.fn(async () => {
      throw new Error('unused')
    }),
    createRecall: vi.fn(async () => ({ id: 'recall-1', recallLevel: '', scope: '', startedAt: '' })),
    listRecalls: vi.fn(async () => []),
    submitRecallQuantities: vi.fn(async () => ({
      difference: 0,
      balanced: true,
      categories: {},
      explanationsCount: 0,
    })),
    listOutboxMessages: vi.fn(async () => []),
    replayOutboxMessage: vi.fn(async () => {
      throw new Error('unused')
    }),
    listSourceFreshness: vi.fn(async () => []),
    ...overrides,
  }
}

function renderPage(api: QmsDataApi) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  })
  return render(
    <QueryClientProvider client={queryClient}>
      <WorkbenchPage api={api} actorType="HUMAN" />
    </QueryClientProvider>,
  )
}

describe('质量工作台', () => {
  it('列出事件并默认展示首条详情', async () => {
    renderPage(fakeApi())

    expect(await screen.findByRole('button', { name: '巴氏杀菌 CCP 越限' })).toBeInTheDocument()
    expect(await screen.findByRole('heading', { name: '巴氏杀菌 CCP 越限' })).toBeInTheDocument()
  })

  it('展示该事件的围堵动作与审计轨迹', async () => {
    const api = fakeApi({
      listContainmentActions: vi.fn(async () => [containment]),
      listAuditEntries: vi.fn(async () => [
        {
          id: 'audit-1',
          action: 'QUALITY_EVENT_DRAFTED',
          category: 'QUALITY',
          actorKind: 'AGENT' as const,
          objectId: 'event-1',
          occurredAt: '2026-12-05T01:00:00Z',
          payload: { origin: 'AI_DRAFTED' },
        },
      ]),
    })
    renderPage(api)

    expect(await screen.findByText('冻结 LOT-2026-0001')).toBeInTheDocument()
    expect(await screen.findByText('QUALITY_EVENT_DRAFTED')).toBeInTheDocument()
  })

  it('提交修订时携带版本与修改原因', async () => {
    const api = fakeApi()
    renderPage(api)

    await userEvent.type(await screen.findByLabelText('修改原因'), '现场复核')
    await userEvent.click(screen.getByRole('button', { name: '保存修订' }))

    await waitFor(() =>
      expect(api.reviseEvent).toHaveBeenCalledWith({
        eventId: 'event-1',
        version: 1,
        description: '杀菌温度持续低于关键限值。',
        reasonForChange: '现场复核',
      }),
    )
  })

  it('服务端阻断项禁止关闭签署', async () => {
    renderPage(fakeApi())

    await userEvent.selectOptions(await screen.findByLabelText('签名含义'), 'CLOSE')

    expect(screen.getByText('围堵尚未核实实际状态')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: '确认签署并关闭' })).toBeDisabled()
  })

  it('无阻断项时提交电子签名', async () => {
    const api = fakeApi({ getEvent: vi.fn(async () => clearEvent) })
    renderPage(api)

    await userEvent.type(await screen.findByLabelText('签署密码'), 'QaPass123!')
    await userEvent.click(screen.getByRole('button', { name: '确认签署审阅' }))

    await waitFor(() =>
      expect(api.signEvent).toHaveBeenCalledWith({
        eventId: 'event-1',
        password: 'QaPass123!',
        signingMeaning: 'REVIEW',
      }),
    )
  })

  it('工作台聚焦事件处理，不加载独立的系统与召回页面', async () => {
    const api = fakeApi()
    renderPage(api)

    expect(await screen.findByRole('heading', { name: event.title })).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'SM3 哈希链一键验真' })).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: '运行 Auto-OQ 验证报告' })).not.toBeInTheDocument()
    expect(api.listRecalls).not.toHaveBeenCalled()
    expect(api.listSourceFreshness).not.toHaveBeenCalled()
  })
})
