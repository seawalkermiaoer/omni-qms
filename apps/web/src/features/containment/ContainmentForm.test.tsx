import { describe, expect, it, vi } from 'vitest'
import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { ContainmentForm } from '@/features/containment/ContainmentForm'

describe('发起围堵', () => {
  it('提交围堵动作、目标与期限', async () => {
    const onSubmit = vi.fn()
    render(<ContainmentForm onSubmit={onSubmit} />)

    await userEvent.selectOptions(screen.getByLabelText('动作类型'), 'LOT_HOLD')
    await userEvent.type(screen.getByLabelText('围堵原因'), 'MICROBIOLOGICAL')
    await userEvent.type(screen.getByLabelText('目标系统'), 'WMS')
    await userEvent.type(screen.getByLabelText('目标对象'), 'LOT-2026-0001')
    await userEvent.type(screen.getByLabelText('数量'), '100')
    await userEvent.type(screen.getByLabelText('截止时间'), '2027-01-01T00:00:00Z')
    await userEvent.click(screen.getByRole('button', { name: '发起围堵' }))

    expect(onSubmit).toHaveBeenCalledWith({
      actionType: 'LOT_HOLD',
      holdReason: 'MICROBIOLOGICAL',
      targetSourceSystem: 'WMS',
      targetRef: 'LOT-2026-0001',
      quantity: 100,
      unit: 'kg',
      deadlineAt: '2027-01-01T00:00:00Z',
    })
  })

  it('缺少目标对象时拒绝提交', async () => {
    const onSubmit = vi.fn()
    render(<ContainmentForm onSubmit={onSubmit} />)

    await userEvent.type(screen.getByLabelText('围堵原因'), 'MICROBIOLOGICAL')
    await userEvent.type(screen.getByLabelText('目标系统'), 'WMS')
    await userEvent.click(screen.getByRole('button', { name: '发起围堵' }))

    expect(screen.getByText('必须填写目标对象')).toBeInTheDocument()
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('数量必须为正数', async () => {
    const onSubmit = vi.fn()
    render(<ContainmentForm onSubmit={onSubmit} />)

    await userEvent.type(screen.getByLabelText('围堵原因'), 'MICROBIOLOGICAL')
    await userEvent.type(screen.getByLabelText('目标系统'), 'WMS')
    await userEvent.type(screen.getByLabelText('目标对象'), 'LOT-2026-0001')
    await userEvent.type(screen.getByLabelText('数量'), '0')
    await userEvent.click(screen.getByRole('button', { name: '发起围堵' }))

    expect(screen.getByText('数量必须为正数')).toBeInTheDocument()
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('缺少截止时间时拒绝提交', async () => {
    const onSubmit = vi.fn()
    render(<ContainmentForm onSubmit={onSubmit} />)

    await userEvent.type(screen.getByLabelText('围堵原因'), 'MICROBIOLOGICAL')
    await userEvent.type(screen.getByLabelText('目标系统'), 'WMS')
    await userEvent.type(screen.getByLabelText('目标对象'), 'LOT-2026-0001')
    await userEvent.type(screen.getByLabelText('数量'), '100')
    await userEvent.click(screen.getByRole('button', { name: '发起围堵' }))

    expect(screen.getByText('必须填写截止时间')).toBeInTheDocument()
    expect(onSubmit).not.toHaveBeenCalled()
  })
})
