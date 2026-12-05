import { describe, expect, it, vi } from 'vitest'
import { render, screen, waitFor } from '@testing-library/react'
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
    listEvents: vi.fn(async () => []),
    getEvent: vi.fn(async () => {
      throw new Error('unused')
    }),
    reviseEvent: vi.fn(async () => undefined),
    signEvent: vi.fn(async () => undefined),
    transitionEvent: vi.fn(async () => undefined),
    listContainmentActions: vi.fn(async () => []),
    createContainmentAction: vi.fn(async () => ({ id: 'ca-new', actionType: 'LOT_HOLD' as const, instruction: 'LOT_HOLD LOT-1', status: 'PENDING' as const, commandId: 'CMD-NEW', sourceSystem: 'WMS', actualState: null, evidence: [], verifiedAt: null })),
    listAuditEntries: vi.fn(async () => []),
    verifyAuditChain: vi.fn(async () => ({
      valid: true,
      checkedRows: 0,
      brokenSeqId: null,
      tipHash: null,
      limitation: '',
    })),
    runAutoOq: vi.fn(async () => ({ cases: [], disclaimer: '' })),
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
  it('创建召回后可在同一区块提交数量核对并展示平衡结果', async () => {
    const api = fakeApi()
    renderSection(api)

    await userEvent.type(await screen.findByLabelText('召回范围'), 'LOT-2026-0001 and downstream')
    await userEvent.type(screen.getByLabelText('启动时间'), '2026-12-05T00:00:00Z')
    await userEvent.click(screen.getByRole('button', { name: '创建召回' }))

    await waitFor(() =>
      expect(api.createRecall).toHaveBeenCalledWith({
        recallLevel: 'LEVEL_2',
        scope: 'LOT-2026-0001 and downstream',
        startedAt: '2026-12-05T00:00:00Z',
      }),
    )

    await userEvent.type(await screen.findByLabelText('受影响数量'), '200')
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

    await userEvent.type(await screen.findByLabelText('受影响数量'), '200')
    await userEvent.type(screen.getByLabelText('批号 1'), 'LOT-A')
    await userEvent.type(screen.getByLabelText('数量 1'), '200')
    await userEvent.click(screen.getByRole('button', { name: '提交数量核对' }))

    expect(await screen.findByRole('alert')).toHaveTextContent('RECALL_BALANCE_NOT_MET')
  })
})
