import { describe, expect, it, vi } from 'vitest'
import { act, render, screen, waitFor } from '@testing-library/react'
import { formatDateTime, i18n } from '@/shared/i18n'
import userEvent from '@testing-library/user-event'
import { RecallPanel } from '@/features/recalls/RecallPanel'
import { RecordDrawer } from '@/shared/components/RecordDrawer'
import type { RecallCase } from '@/shared/types'

const recall: RecallCase = {
  id: 'recall-1',
  recallLevel: 'LEVEL_2',
  scope: 'LOT-2026-0001 and downstream',
  startedAt: '2026-12-05T00:00:00Z',
}

async function fillRow(index: number, lotRef: string, quantity: string, category: string) {
  await userEvent.type(screen.getByLabelText(`批号 ${index}`), lotRef)
  await userEvent.type(screen.getByLabelText(`数量 ${index}`), quantity)
  await userEvent.selectOptions(screen.getByLabelText(`去向 ${index}`), category)
}

describe('召回数量平衡', () => {
  it('正式提交数量成功后直接关闭，不误报未保存修改', async () => {
    const close = vi.fn()
    const onSubmit = vi.fn().mockResolvedValue(undefined)
    render(<RecordDrawer open onClose={close} title="召回"><RecallPanel recall={recall} onSubmitQuantities={onSubmit} /></RecordDrawer>)
    await userEvent.type(screen.getByLabelText('受影响数量'), '5')
    await fillRow(1, 'LOT-A', '5', 'DISPOSED')
    await userEvent.click(screen.getByRole('button', { name: '提交数量核对' }))
    await waitFor(() => expect(screen.getByRole('button', { name: '提交数量核对' })).toBeEnabled())
    expect(onSubmit).toHaveBeenCalledOnce()
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(close).toHaveBeenCalledOnce()
    expect(screen.queryByText(/有未保存的修改/)).not.toBeInTheDocument()
  })

  it('saves incomplete allocations and every quantity field, isolated by recall record', async () => {
    const onSubmit = vi.fn()
    const first = render(<RecallPanel recall={recall} onSubmitQuantities={onSubmit} />)
    await userEvent.clear(screen.getByLabelText('单位'))
    await userEvent.type(screen.getByLabelText('单位'), '件')
    await fillRow(1, 'LOT-A', '5', 'DISPOSED')
    await userEvent.click(screen.getByRole('button', { name: '新增批号' }))
    await userEvent.type(screen.getByLabelText('批号 2'), 'LOT-incomplete')
    await userEvent.type(screen.getByLabelText('差异说明'), '待核对')
    await userEvent.type(screen.getByLabelText('具名责任人'), 'owner-1')
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.saveDraft') }))
    expect(onSubmit).not.toHaveBeenCalled()
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
    first.unmount()
    const other = render(<RecallPanel recall={{ ...recall, id: 'recall-2' }} onSubmitQuantities={onSubmit} />)
    expect(screen.getByLabelText('单位')).toHaveValue('kg')
    expect(screen.getByLabelText('批号 1')).toHaveValue('')
    other.unmount()
    render(<RecallPanel recall={recall} onSubmitQuantities={onSubmit} />)
    expect(screen.getByLabelText('受影响数量')).toHaveValue(null)
    expect(screen.getByLabelText('单位')).toHaveValue('件')
    expect(screen.getByLabelText('批号 1')).toHaveValue('LOT-A')
    expect(screen.getByLabelText('数量 1')).toHaveValue(5)
    expect(screen.getByLabelText('去向 1')).toHaveValue('DISPOSED')
    expect(screen.getByLabelText('批号 2')).toHaveValue('LOT-incomplete')
    expect(screen.getByLabelText('数量 2')).toHaveValue(null)
    expect(screen.getByLabelText('差异说明')).toHaveValue('待核对')
    expect(screen.getByLabelText('具名责任人')).toHaveValue('owner-1')
    await userEvent.click(screen.getByRole('button', { name: '提交数量核对' }))
    expect(screen.getByRole('alert')).toHaveTextContent('召回数量必须为非负整数')
    expect(screen.getByRole('button', { name: i18n.t('records.deleteDraft') })).toBeInTheDocument()
  })

  it('retains rejected quantities and only clears the draft when the pending request succeeds', async () => {
    let finish!: () => void
    const onSubmit = vi.fn<() => Promise<void>>()
      .mockRejectedValueOnce(new Error('RECALL_BALANCE_NOT_MET'))
      .mockImplementationOnce(() => new Promise<void>((resolve) => { finish = resolve }))
    const first = render(<RecallPanel recall={recall} onSubmitQuantities={onSubmit} />)
    await userEvent.type(screen.getByLabelText('受影响数量'), '5')
    await fillRow(1, 'LOT-A', '5', 'DISPOSED')
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.saveDraft') }))
    await userEvent.click(screen.getByRole('button', { name: '提交数量核对' }))
    await waitFor(() => expect(onSubmit).toHaveBeenCalledTimes(1))
    first.unmount()
    const restored = render(<RecallPanel recall={recall} onSubmitQuantities={onSubmit} />)
    expect(screen.getByLabelText('受影响数量')).toHaveValue(5)
    await userEvent.click(screen.getByRole('button', { name: '提交数量核对' }))
    expect(screen.getByRole('button', { name: '提交数量核对' })).toBeDisabled()
    expect(screen.getByRole('button', { name: i18n.t('records.saveDraft') })).toBeDisabled()
    expect(screen.getByLabelText('批号 1')).toBeDisabled()
    await userEvent.click(screen.getByRole('button', { name: '提交数量核对' }))
    expect(onSubmit).toHaveBeenCalledTimes(2)
    await act(async () => { finish() })
    expect(screen.queryByRole('button', { name: i18n.t('records.deleteDraft') })).not.toBeInTheDocument()
    restored.unmount()
    render(<RecallPanel recall={recall} onSubmitQuantities={onSubmit} />)
    expect(screen.getByLabelText('受影响数量')).toHaveValue(null)
    expect(screen.getByLabelText('批号 1')).toHaveValue('')
  })
  it('switches existing validation and row labels and retains enum payloads', async () => {
    const onSubmit = vi.fn()
    render(<RecallPanel recall={recall} onSubmitQuantities={onSubmit} asOf="2026-12-05T01:00:00Z" />)
    await userEvent.click(screen.getByRole('button', { name: '提交数量核对' }))
    expect(screen.getByRole('alert')).toHaveTextContent('召回数量必须为非负整数')
    await act(async () => { await i18n.changeLanguage('en') })
    expect(screen.getByRole('alert')).toHaveTextContent('Recall quantities must be non-negative integers')
    expect(screen.getByRole('heading', { name: `Level 2 recall · ${recall.scope}` })).toBeInTheDocument()
    expect(screen.getByText(`Started: ${formatDateTime(recall.startedAt)}`)).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Remove lot 1' })).toBeDisabled()
    await userEvent.type(screen.getByLabelText('Affected quantity'), '1234')
    await userEvent.type(screen.getByLabelText('Lot number 1'), '原始批号-A')
    await userEvent.type(screen.getByLabelText('Quantity 1'), '1234')
    await userEvent.selectOptions(screen.getByLabelText('Destination 1'), 'DISPOSED')
    expect(screen.getByRole('option', { name: 'Disposed' })).toHaveValue('DISPOSED')
    expect(screen.getByText('Total 1,234')).toBeInTheDocument()
    expect(screen.getByText('Balanced')).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: 'Submit quantity reconciliation' }))
    expect(onSubmit).toHaveBeenCalledWith(expect.objectContaining({
      asOf: '2026-12-05T01:00:00Z',
      affectedQuantity: 1234,
      allocations: [{ lotRef: '原始批号-A', quantity: 1234, unit: 'kg', category: 'DISPOSED' }],
      explanations: [],
    }))
  })

  it('按批号分配且合计等于受影响数量时显示已平衡', async () => {
    const onSubmit = vi.fn()
    render(<RecallPanel recall={recall} onSubmitQuantities={onSubmit} asOf="2026-12-05T01:00:00Z" />)

    await userEvent.type(screen.getByLabelText('受影响数量'), '200')
    await fillRow(1, 'LOT-A', '100', 'INVENTORY_HELD')
    await userEvent.click(screen.getByRole('button', { name: '新增批号' }))
    await fillRow(2, 'LOT-B', '50', 'RECOVERED_PENDING_DISPOSAL')
    await userEvent.click(screen.getByRole('button', { name: '新增批号' }))
    await fillRow(3, 'LOT-C', '50', 'UNRECOVERED')

    expect(screen.getByText('已平衡')).toBeInTheDocument()
    expect(screen.getByText('合计 200')).toBeInTheDocument()

    await userEvent.click(screen.getByRole('button', { name: '提交数量核对' }))

    expect(onSubmit).toHaveBeenCalledWith({
      recallId: 'recall-1',
      asOf: '2026-12-05T01:00:00Z',
      affectedQuantity: 200,
      unit: 'kg',
      allocations: [
        { lotRef: 'LOT-A', quantity: 100, unit: 'kg', category: 'INVENTORY_HELD' },
        { lotRef: 'LOT-B', quantity: 50, unit: 'kg', category: 'RECOVERED_PENDING_DISPOSAL' },
        { lotRef: 'LOT-C', quantity: 50, unit: 'kg', category: 'UNRECOVERED' },
      ],
      explanations: [],
    })
  })

  it('存在差异时必须给出具名说明才能提交', async () => {
    const onSubmit = vi.fn()
    render(<RecallPanel recall={recall} onSubmitQuantities={onSubmit} asOf="2026-12-05T01:00:00Z" />)

    await userEvent.type(screen.getByLabelText('受影响数量'), '260')
    await fillRow(1, 'LOT-A', '100', 'INVENTORY_HELD')
    await userEvent.click(screen.getByRole('button', { name: '新增批号' }))
    await fillRow(2, 'LOT-B', '50', 'DISPOSED')

    expect(screen.getByText('差异 110')).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: '提交数量核对' }))

    expect(await screen.findByRole('alert')).toHaveTextContent('差异必须给出具名说明')
    expect(onSubmit).not.toHaveBeenCalled()

    await userEvent.type(screen.getByLabelText('差异说明'), '承运回执尚未与 WMS 对账')
    await userEvent.type(screen.getByLabelText('具名责任人'), 'warehouse-lead@example.test')
    await userEvent.click(screen.getByRole('button', { name: '提交数量核对' }))

    expect(onSubmit).toHaveBeenCalledWith({
      recallId: 'recall-1',
      asOf: '2026-12-05T01:00:00Z',
      affectedQuantity: 260,
      unit: 'kg',
      allocations: [
        { lotRef: 'LOT-A', quantity: 100, unit: 'kg', category: 'INVENTORY_HELD' },
        { lotRef: 'LOT-B', quantity: 50, unit: 'kg', category: 'DISPOSED' },
      ],
      explanations: [
        {
          difference: 110,
          reason: '承运回执尚未与 WMS 对账',
          namedOwner: 'warehouse-lead@example.test',
        },
      ],
    })
  })

  it('拒绝负数与非整数数量', async () => {
    const onSubmit = vi.fn()
    render(<RecallPanel recall={recall} onSubmitQuantities={onSubmit} />)

    await userEvent.type(screen.getByLabelText('受影响数量'), '10')
    await fillRow(1, 'LOT-A', '-3', 'DISPOSED')
    await userEvent.click(screen.getByRole('button', { name: '提交数量核对' }))

    expect(await screen.findByRole('alert')).toHaveTextContent('召回数量必须为非负整数')
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('同一批号重复分配时拒绝提交', async () => {
    const onSubmit = vi.fn()
    render(<RecallPanel recall={recall} onSubmitQuantities={onSubmit} />)

    await userEvent.type(screen.getByLabelText('受影响数量'), '200')
    await fillRow(1, 'LOT-A', '100', 'INVENTORY_HELD')
    await userEvent.click(screen.getByRole('button', { name: '新增批号' }))
    await fillRow(2, 'LOT-A', '100', 'DISPOSED')
    await userEvent.click(screen.getByRole('button', { name: '提交数量核对' }))

    expect(await screen.findByRole('alert')).toHaveTextContent('同一批号不能重复分配')
    expect(onSubmit).not.toHaveBeenCalled()
  })
})
