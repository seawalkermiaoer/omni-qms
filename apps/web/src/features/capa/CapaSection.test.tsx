import { describe, expect, it, vi } from 'vitest'
import { act, render, screen, waitFor } from '@testing-library/react'
import { i18n } from '@/shared/i18n'
import userEvent from '@testing-library/user-event'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { CapaSection } from '@/features/capa/CapaSection'
import type { QmsDataApi } from '@/shared/api/data'
import type { Capa, CapaPlanInput } from '@/shared/types'

function fakeApi(overrides: Partial<QmsDataApi> = {}): QmsDataApi {
  const records: Capa[] = []
  const api: QmsDataApi = {
    createEventFromSource: vi.fn(async () => { throw new Error('unused') }),
    listCapas: vi.fn(async () => records),
    listEvents: vi.fn(async () => []),
    getEvent: vi.fn(async () => {
      throw new Error('unused')
    }),
    reviseEvent: vi.fn(async () => undefined),
    signEvent: vi.fn(async () => undefined),
    transitionEvent: vi.fn(async () => undefined),
    listContainmentActions: vi.fn(async () => []),
    createContainmentAction: vi.fn(async () => ({ id: 'ca-new', actionType: 'LOT_HOLD' as const, instruction: 'LOT_HOLD LOT-1', status: 'PENDING' as const, commandId: 'CMD-NEW', sourceSystem: 'WMS', actualState: null, verificationKind: null, escalation: null, evidence: [], verifiedAt: null })),
    listAuditEntries: vi.fn(async () => []),
    verifyAuditChain: vi.fn(async () => ({
      valid: true,
      checkedRows: 0,
      brokenSeqId: null,
      tipHash: null,
      limitation: '',
    })),
    runAutoOq: vi.fn(async () => ({
      cases: [],
      disclaimer: '',
      goldenLoop: [],
      goldenLoopNote: '',
      substitutesForCustomerAcceptance: false,
    })),
    createCapa: vi.fn(async (input: CapaPlanInput) => ({ id: 'capa-1', ...input })),
    submitCapaEffectiveness: vi.fn(async () => ({
      status: 'REOPENED' as const,
      reopen: true,
      escalate: true,
      reopenedCount: 1,
    })),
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
  const create = api.createCapa
  api.createCapa = vi.fn(async (input: CapaPlanInput) => {
    const record = await create(input)
    records.push(record)
    return record
  })
  return api
}

function renderSection(api: QmsDataApi) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  })
  return render(
    <QueryClientProvider client={queryClient}>
      <CapaSection api={api} eventId="event-1" />
    </QueryClientProvider>,
  )
}

async function fillPlan() {
  await userEvent.type(screen.getByLabelText('CAPA 标题'), '冷链偏离 CAPA')
  await userEvent.type(screen.getByLabelText('根因'), '转运车保温失效')
  await userEvent.type(screen.getByLabelText('判定标准'), '观察窗口内无再次偏离')
  await userEvent.type(screen.getByLabelText('度量指标'), 'excursion_count')
  await userEvent.type(screen.getByLabelText('观察窗口开始'), '2026-11-01T00:00:00Z')
  await userEvent.type(screen.getByLabelText('观察窗口结束'), '2026-12-01T00:00:00Z')
  await userEvent.type(screen.getByLabelText('责任人'), 'actor-qa')
  await userEvent.type(screen.getByLabelText('审核人'), 'actor-director')
  await userEvent.type(screen.getByLabelText('到期日'), '2026-12-31T00:00:00Z')
  await userEvent.type(screen.getByLabelText('根因证据编号 1'), 'src-1')
  await userEvent.type(screen.getByLabelText('根因证据版本 1'), '1')
}

describe('CAPA 区块', () => {
  it('keeps create failures inside the drawer and blocks duplicate requests until success', async () => {
    let finish!: (value: Capa) => void
    const api = fakeApi({ createCapa: vi.fn<() => Promise<Capa>>()
      .mockRejectedValueOnce(new Error('CAPA_PLAN_INVALID'))
      .mockImplementationOnce(() => new Promise<Capa>((resolve) => { finish = resolve })) })
    renderSection(api)
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.add') }))
    await fillPlan()
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.saveDraft') }))
    await userEvent.click(screen.getByRole('button', { name: '提交 CAPA 计划' }))
    expect(screen.getByRole('dialog')).toContainElement(await screen.findByRole('alert'))
    expect(screen.getByRole('button', { name: i18n.t('records.deleteDraft') })).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: '提交 CAPA 计划' }))
    expect(screen.getByRole('button', { name: '提交 CAPA 计划' })).toBeDisabled()
    expect(screen.getByRole('button', { name: i18n.t('records.close') })).toBeDisabled()
    expect(screen.getByRole('button', { name: i18n.t('records.saveDraft') })).toBeDisabled()
    await userEvent.click(screen.getByRole('button', { name: '提交 CAPA 计划' }))
    expect(api.createCapa).toHaveBeenCalledTimes(2)
    const input = vi.mocked(api.createCapa).mock.calls[1]![0]
    await act(async () => { finish({ id: 'capa-1', ...input }) })
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument())
    expect(screen.getByRole('button', { name: '冷链偏离 CAPA' })).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.add') }))
    expect(screen.getByLabelText('CAPA 标题')).toHaveValue('')
    expect(screen.queryByRole('button', { name: i18n.t('records.deleteDraft') })).not.toBeInTheDocument()
    expect(api.listRecalls).not.toHaveBeenCalled()
    expect(api.listEvents).not.toHaveBeenCalled()
  })

  it('keeps records, review drafts and server feedback separate and reloads the persistent list', async () => {
    let count = 0
    const api = fakeApi({ createCapa: vi.fn(async (input: CapaPlanInput) => ({ id: `capa-${++count}`, ...input })) })
    const session = renderSection(api)
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.add') }))
    await fillPlan()
    await userEvent.click(screen.getByRole('button', { name: '提交 CAPA 计划' }))
    await userEvent.click(await screen.findByRole('button', { name: '冷链偏离 CAPA' }))
    await userEvent.type(screen.getByLabelText('有效性证据编号 1'), 'src-1')
    await userEvent.type(screen.getByLabelText('有效性证据版本 1'), '1')
    await userEvent.type(screen.getByLabelText('审核人'), 'actor-director')
    await userEvent.type(screen.getByLabelText('评审时间'), '2026-12-02T00:00:00Z')
    await userEvent.type(screen.getByLabelText('指标结果'), '1 次偏离')
    await userEvent.click(screen.getByRole('button', { name: '提交有效性结论' }))
    expect(await screen.findByText('CAPA 已重新打开')).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.saveDraft') }))
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.close') }))
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.add') }))
    await fillPlan()
    await userEvent.clear(screen.getByLabelText('CAPA 标题'))
    await userEvent.type(screen.getByLabelText('CAPA 标题'), '第二计划')
    await userEvent.click(screen.getByRole('button', { name: '提交 CAPA 计划' }))
    await userEvent.click(await screen.findByRole('button', { name: '第二计划' }))
    expect(screen.getByLabelText('指标结果')).toHaveValue('')
    expect(screen.queryByText('CAPA 已重新打开')).not.toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.close') }))
    await userEvent.click(screen.getByRole('button', { name: '冷链偏离 CAPA' }))
    expect(screen.getByLabelText('指标结果')).toHaveValue('1 次偏离')
    expect(screen.getByText('CAPA 已重新打开')).toBeInTheDocument()
    expect(api.listRecalls).not.toHaveBeenCalled()
    expect(api.listEvents).not.toHaveBeenCalled()
    session.unmount()
    renderSection(api)
    expect(await screen.findByRole('button', { name: '冷链偏离 CAPA' })).toBeInTheDocument()
    expect(api.listCapas).toHaveBeenCalledWith('event-1')
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
  }, 15000)
  it('defaults to the persistent list and opens creation only on request', async () => {
    renderSection(fakeApi())
    expect(screen.queryByLabelText('CAPA 标题')).not.toBeInTheDocument()
    expect(await screen.findByText(i18n.t('records.empty'))).toBeInTheDocument()
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.add') }))
    expect(screen.getByRole('dialog')).toContainElement(screen.getByLabelText('CAPA 标题'))
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.close') }))
    expect(screen.queryByLabelText('CAPA 标题')).not.toBeInTheDocument()
  })

  it('closes successful creation and opens the session record explicitly', async () => {
    renderSection(fakeApi())
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.add') }))
    await fillPlan()
    await userEvent.click(screen.getByRole('button', { name: '提交 CAPA 计划' }))
    const record = await screen.findByRole('button', { name: '冷链偏离 CAPA' })
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
    expect(screen.queryByLabelText('有效性证据编号 1')).not.toBeInTheDocument()
    await userEvent.click(record)
    expect(screen.getByRole('dialog')).toContainElement(screen.getByLabelText('有效性证据编号 1'))
  })
  it('updates a displayed operation failure and section heading when language changes', async () => {
    const api = fakeApi({ createCapa: vi.fn(async () => { throw null }) })
    renderSection(api)
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.add') }))
    await fillPlan()
    await userEvent.click(screen.getByRole('button', { name: '提交 CAPA 计划' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('CAPA 操作失败')
    await act(async () => { await i18n.changeLanguage('en') })
    expect(screen.getByRole('heading', { name: 'CAPA and effectiveness review' })).toBeInTheDocument()
    expect(screen.getByRole('alert')).toHaveTextContent('CAPA operation failed')
    expect(screen.getByLabelText('CAPA title')).toHaveValue('冷链偏离 CAPA')
  })

  it('创建计划后进入有效性评审并展示后端结论', async () => {
    const api = fakeApi()
    renderSection(api)
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.add') }))

    await fillPlan()
    await userEvent.click(screen.getByRole('button', { name: '提交 CAPA 计划' }))

    await waitFor(() =>
      expect(api.createCapa).toHaveBeenCalledWith(
        expect.objectContaining({ eventId: 'event-1', title: '冷链偏离 CAPA' }),
      ),
    )
    await userEvent.click(await screen.findByRole('button', { name: '冷链偏离 CAPA' }))
    expect(screen.getByRole('heading', { name: '冷链偏离 CAPA' })).toBeInTheDocument()

    await userEvent.type(screen.getByLabelText('有效性证据编号 1'), 'src-1')
    await userEvent.type(screen.getByLabelText('有效性证据版本 1'), '1')
    await userEvent.type(screen.getByLabelText('审核人'), 'actor-director')
    await userEvent.type(screen.getByLabelText('评审时间'), '2026-12-02T00:00:00Z')
    await userEvent.type(screen.getByLabelText('指标结果'), '1 次偏离')
    await userEvent.click(screen.getByRole('button', { name: '提交有效性结论' }))

    await waitFor(() =>
      expect(api.submitCapaEffectiveness).toHaveBeenCalledWith(
        expect.objectContaining({ capaId: 'capa-1', outcome: 'EFFECTIVE' }),
      ),
    )
    expect(await screen.findByText('CAPA 已重新打开')).toBeInTheDocument()
    expect(screen.getByText('需要升级处理')).toBeInTheDocument()
  })

  it('后端拒绝计划时展示错误信息', async () => {
    const api = fakeApi({
      createCapa: vi.fn(async () => {
        throw new Error('CAPA_PLAN_INVALID')
      }),
    })
    renderSection(api)
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.add') }))

    await fillPlan()
    await userEvent.click(screen.getByRole('button', { name: '提交 CAPA 计划' }))

    expect(await screen.findByRole('alert')).toHaveTextContent('CAPA 计划未通过校验')
    expect(screen.getByRole('alert')).toHaveTextContent('CAPA_PLAN_INVALID')
    await act(async () => { await i18n.changeLanguage('en') })
    expect(screen.getByRole('alert')).toHaveTextContent('The CAPA plan failed validation')
    expect(screen.getByRole('alert')).toHaveTextContent('CAPA_PLAN_INVALID')
  })
})
