import { describe, expect, it, vi } from 'vitest'
import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { ClosureGate } from '@/features/events/ClosureGate'

describe('关闭闸门', () => {
  it('存在阻断项时逐条列出', () => {
    render(
      <ClosureGate
        blockers={['围堵尚未核实实际状态', '存在不合格检验']}
        actionLabel="确认签署并关闭"
        disabled
        onConfirm={vi.fn()}
      />,
    )

    expect(screen.getByText('围堵尚未核实实际状态')).toBeInTheDocument()
    expect(screen.getByText('存在不合格检验')).toBeInTheDocument()
    expect(screen.queryByText('无阻断项')).not.toBeInTheDocument()
  })

  it('被禁用时不响应点击', async () => {
    const onConfirm = vi.fn()
    render(
      <ClosureGate
        blockers={['围堵尚未核实实际状态']}
        actionLabel="确认签署并关闭"
        disabled
        onConfirm={onConfirm}
      />,
    )

    const button = screen.getByRole('button', { name: '确认签署并关闭' })
    expect(button).toBeDisabled()
    await userEvent.click(button)
    expect(onConfirm).not.toHaveBeenCalled()
  })

  it('无阻断项且未被禁用时提交', async () => {
    const onConfirm = vi.fn()
    render(
      <ClosureGate
        blockers={[]}
        actionLabel="确认签署审阅"
        disabled={false}
        onConfirm={onConfirm}
      />,
    )

    expect(screen.getByText('无阻断项')).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: '确认签署审阅' }))

    expect(onConfirm).toHaveBeenCalledTimes(1)
  })
})
