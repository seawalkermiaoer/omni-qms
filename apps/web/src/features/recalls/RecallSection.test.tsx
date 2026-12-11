import { describe, expect, it, vi } from 'vitest'
import { act, render, screen, waitFor } from '@testing-library/react'
import { i18n } from '@/shared/i18n'
import userEvent from '@testing-library/user-event'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { RecallSection } from '@/features/recalls/RecallSection'
import type { QmsDataApi } from '@/shared/api/data'
import type { RecallCase } from '@/shared/types'

const recall: RecallCase = {
  id: 'recall-1',
  recallLevel: 'LEVEL_2',
  scope: 'LOT-2026-0001 and downstream',
  startedAt: '2026-12-05T00:00:00Z',
}

function fakeApi(overrides: Partial<QmsDataApi> = {}): QmsDataApi {
  return {
    createEventFromSource: vi.fn(async () => { throw new Error('unused') }),
    listCapas: vi.fn(async () => []),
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
    createCapa: vi.fn(async () => {
      throw new Error('unused')
    }),
    submitCapaEffectiveness: vi.fn(async () => {
      throw new Error('unused')
    }),
    createRecall: vi.fn(async () => recall),
    listRecalls: vi.fn(async () => [recall]),
    submitRecallQuantities: vi.fn(async () => ({
      difference: 0,
      balanced: true,
      categories: { INVENTORY_HELD: 200 },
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

function renderSection(api: QmsDataApi) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  })
  return render(
    <QueryClientProvider client={queryClient}>
      <RecallSection api={api} />
    </QueryClientProvider>,
  )
}

describe('召回区块', () => {
  it('saves incomplete creation, keeps errors in the drawer, blocks duplicates and closes on success', async () => {
    let finish!: (value: RecallCase) => void
    let records: RecallCase[] = []
    const api = fakeApi({
      listRecalls: vi.fn(async () => records),
      createRecall: vi.fn<() => Promise<RecallCase>>()
        .mockRejectedValueOnce(new Error('RECALL_INVALID'))
        .mockImplementationOnce(() => new Promise<RecallCase>((resolve) => { finish = resolve })),
    })
    renderSection(api)
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.add') }))
    await userEvent.selectOptions(screen.getByLabelText('召回级别'), 'LEVEL_3')
    await userEvent.type(screen.getByLabelText('召回范围'), '未完成范围')
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.saveDraft') }))
    expect(api.createRecall).not.toHaveBeenCalled()
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.close') }))
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.add') }))
    expect(screen.getByLabelText('召回范围')).toHaveValue('未完成范围')
    expect(screen.getByLabelText('召回级别')).toHaveValue('LEVEL_3')
    expect(screen.getByLabelText('启动时间')).toHaveValue('')
    await userEvent.type(screen.getByLabelText('启动时间'), recall.startedAt)
    await userEvent.click(screen.getByRole('button', { name: '创建召回' }))
    const error = await screen.findByRole('alert')
    expect(screen.getByRole('dialog')).toContainElement(error)
    expect(error).toHaveTextContent('RECALL_INVALID')
    expect(screen.getByRole('button', { name: i18n.t('records.deleteDraft') })).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: '创建召回' }))
    expect(screen.getByRole('button', { name: '创建召回' })).toBeDisabled()
    expect(screen.getByRole('button', { name: i18n.t('records.close') })).toBeDisabled()
    expect(screen.getByRole('button', { name: i18n.t('records.saveDraft') })).toBeDisabled()
    await userEvent.click(screen.getByRole('button', { name: '创建召回' }))
    expect(api.createRecall).toHaveBeenCalledTimes(2)
    records = [recall]
    await act(async () => { finish(recall) })
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument())
    expect(screen.queryByLabelText('受影响数量')).not.toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.add') }))
    expect(screen.getByLabelText('召回范围')).toHaveValue('')
    expect(screen.getByLabelText('召回级别')).toHaveValue('LEVEL_2')
    expect(screen.queryByRole('button', { name: i18n.t('records.deleteDraft') })).not.toBeInTheDocument()
  })
  it('defaults to the list without selecting a record or rendering inline inputs', async () => {
    renderSection(fakeApi())
    const record = await screen.findByRole('button', { name: `二级召回 · ${recall.scope}` })
    expect(screen.queryByLabelText('召回范围')).not.toBeInTheDocument()
    expect(screen.queryByLabelText('受影响数量')).not.toBeInTheDocument()
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
    expect(screen.getByRole('button', { name: i18n.t('records.add') })).toBeInTheDocument()
    await userEvent.click(record)
    expect(screen.getByRole('dialog')).toContainElement(screen.getByLabelText('受影响数量'))
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.close') }))
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.add') }))
    expect(screen.getByRole('dialog')).toContainElement(screen.getByLabelText('召回范围'))
  })

  it('discards unsaved create fields on explicit close confirmation', async () => {
    renderSection(fakeApi())
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.add') }))
    await userEvent.type(screen.getByLabelText('召回范围'), '不保存的编辑')
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.close') }))
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.discardChanges') }))
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.add') }))
    expect(screen.getByLabelText('召回范围')).toHaveValue('')
  })

  it('shows an empty list instead of a permanent create form', async () => {
    renderSection(fakeApi({ listRecalls: vi.fn(async () => []) }))
    expect(await screen.findByText(i18n.t('records.empty'))).toBeInTheDocument()
    expect(screen.queryByLabelText('召回范围')).not.toBeInTheDocument()
  })
  it('uses English recall menus while preserving levels, business scope and ISO input', async () => {
    await i18n.changeLanguage('en')
    const api = fakeApi({ createRecall: vi.fn(async () => { throw null }) })
    renderSection(api)
    expect(await screen.findByRole('navigation', { name: 'Recall cases' })).toBeInTheDocument()
    expect(await screen.findByRole('button', { name: `Level 2 recall · ${recall.scope}` })).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.add') }))
    await userEvent.selectOptions(screen.getByLabelText('Recall level'), 'LEVEL_3')
    await userEvent.type(screen.getByLabelText('Recall scope'), '原始召回范围')
    await userEvent.type(screen.getByLabelText('Start time'), '2026-12-05T00:00:00Z')
    await userEvent.click(screen.getByRole('button', { name: 'Create recall' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('Recall operation failed')
    expect(api.createRecall).toHaveBeenCalledWith({
      recallLevel: 'LEVEL_3', scope: '原始召回范围', startedAt: '2026-12-05T00:00:00Z',
    })
    await act(async () => { await i18n.changeLanguage('zh-CN') })
    expect(screen.getByRole('alert')).toHaveTextContent('召回操作失败')
    expect(screen.getByLabelText('召回范围')).toHaveValue('原始召回范围')
  })

  it('创建召回后可在同一区块提交数量核对并展示平衡结果', async () => {
    const api = fakeApi()
    renderSection(api)

    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.add') }))
    await userEvent.type(screen.getByLabelText('召回范围'), 'LOT-2026-0001 and downstream')
    await userEvent.type(screen.getByLabelText('启动时间'), '2026-12-05T00:00:00Z')
    await userEvent.click(screen.getByRole('button', { name: '创建召回' }))

    await waitFor(() =>
      expect(api.createRecall).toHaveBeenCalledWith({
        recallLevel: 'LEVEL_2',
        scope: 'LOT-2026-0001 and downstream',
        startedAt: '2026-12-05T00:00:00Z',
      }),
    )

    await userEvent.click(await screen.findByRole('button', { name: `二级召回 · ${recall.scope}` }))
    await userEvent.type(screen.getByLabelText('受影响数量'), '200')
    await userEvent.type(screen.getByLabelText('批号 1'), 'LOT-A')
    await userEvent.type(screen.getByLabelText('数量 1'), '200')
    await userEvent.click(screen.getByRole('button', { name: '提交数量核对' }))

    await waitFor(() =>
      expect(api.submitRecallQuantities).toHaveBeenCalledWith(
        expect.objectContaining({
          recallId: 'recall-1',
          affectedQuantity: 200,
          allocations: [{ lotRef: 'LOT-A', quantity: 200, unit: 'kg', category: 'INVENTORY_HELD' }],
        }),
      ),
    )
    expect(await screen.findByText('后端核对：已平衡')).toBeInTheDocument()
  })

  it('后端拒绝数量核对时展示错误信息', async () => {
    const api = fakeApi({
      submitRecallQuantities: vi.fn(async () => {
        throw new Error('RECALL_BALANCE_NOT_MET')
      }),
    })
    renderSection(api)

    await userEvent.click(await screen.findByRole('button', { name: `二级召回 · ${recall.scope}` }))
    await userEvent.type(screen.getByLabelText('受影响数量'), '200')
    await userEvent.type(screen.getByLabelText('批号 1'), 'LOT-A')
    await userEvent.type(screen.getByLabelText('数量 1'), '200')
    await userEvent.click(screen.getByRole('button', { name: '提交数量核对' }))

    expect(await screen.findByRole('alert')).toHaveTextContent('召回数量未平衡，差异需要说明')
    expect(screen.getByRole('alert')).toHaveTextContent('RECALL_BALANCE_NOT_MET')
    await act(async () => { await i18n.changeLanguage('en') })
    expect(screen.getByRole('alert')).toHaveTextContent('Recall quantities do not balance; explain the difference')
    expect(screen.getByRole('alert')).toHaveTextContent('RECALL_BALANCE_NOT_MET')
  })
})
