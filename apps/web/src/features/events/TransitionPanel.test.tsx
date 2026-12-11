import { describe, expect, it, vi } from 'vitest'
import { act, render, screen, waitFor } from '@testing-library/react'
import { i18n } from '@/shared/i18n'
import userEvent from '@testing-library/user-event'
import { TransitionPanel } from '@/features/events/TransitionPanel'

describe('状态流转', () => {
  it('流转草稿可不填原因，按事件版本隔离并恢复目标状态', async () => {
    const onTransition = vi.fn()
    const panel = (scope: string) => <TransitionPanel key={scope} currentStatus="OPEN" draftScope={scope} onTransition={onTransition} />
    const view = render(panel('event-1:v1:transition'))
    await userEvent.selectOptions(screen.getByLabelText('目标状态'), 'INVESTIGATION')
    await userEvent.click(screen.getByRole('button', { name: '保存草稿' }))
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
    expect(onTransition).not.toHaveBeenCalled()
    view.rerender(panel('event-2:v1:transition'))
    expect(screen.getByLabelText('目标状态')).not.toHaveValue('INVESTIGATION')
    view.rerender(panel('event-1:v2:transition'))
    expect(screen.getByLabelText('目标状态')).not.toHaveValue('INVESTIGATION')
    view.rerender(panel('event-1:v1:transition'))
    expect(screen.getByLabelText('目标状态')).toHaveValue('INVESTIGATION')
  })

  it('流转失败保留原因和草稿，成功才清除', async () => {
    const onTransition = vi.fn().mockRejectedValueOnce(new Error('GATE_DENIED')).mockResolvedValue(undefined)
    render(<TransitionPanel currentStatus="OPEN" draftScope="event-1:v1" onTransition={onTransition} />)
    await userEvent.type(screen.getByLabelText('流转原因'), '现场批准')
    await userEvent.click(screen.getByRole('button', { name: '保存草稿' }))
    await userEvent.click(screen.getByRole('button', { name: '提交状态流转' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('GATE_DENIED')
    expect(screen.getByLabelText('流转原因')).toHaveValue('现场批准')
    expect(screen.getByRole('button', { name: '删除已存草稿' })).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: '提交状态流转' }))
    await waitFor(() => expect(screen.queryByRole('button', { name: '删除已存草稿' })).not.toBeInTheDocument())
    expect(screen.getByLabelText('流转原因')).toHaveValue('')
  })

  it('switches visible validation and status labels without changing transition payloads', async () => {
    const onTransition = vi.fn()
    render(<TransitionPanel currentStatus="AI_DRAFTED" onTransition={onTransition} />)

    await userEvent.click(screen.getByRole('button', { name: '提交状态流转' }))
    expect(screen.getByRole('alert')).toHaveTextContent('必须填写流转原因')
    await act(async () => { await i18n.changeLanguage('en') })
    expect(screen.getByRole('alert')).toHaveTextContent('A transition reason is required')
    expect(screen.getByText('Current status: AI drafted')).toBeInTheDocument()
    expect(screen.getByRole('option', { name: 'Open' })).toHaveValue('OPEN')

    await userEvent.selectOptions(screen.getByLabelText('Target status'), 'OPEN')
    await userEvent.type(screen.getByLabelText('Transition reason'), ' 人工复核通过 ')
    await userEvent.click(screen.getByRole('button', { name: 'Submit state transition' }))
    expect(onTransition).toHaveBeenCalledWith({ toState: 'OPEN', reason: '人工复核通过' })
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
  })

  it('必须填写流转原因', async () => {
    const onTransition = vi.fn()
    render(<TransitionPanel currentStatus="AI_DRAFTED" onTransition={onTransition} />)

    await userEvent.click(screen.getByRole('button', { name: '提交状态流转' }))

    expect(await screen.findByRole('alert')).toHaveTextContent('必须填写流转原因')
    expect(onTransition).not.toHaveBeenCalled()
  })

  it('不提供当前状态作为目标', () => {
    render(<TransitionPanel currentStatus="OPEN" onTransition={vi.fn()} />)

    const options = screen.getAllByRole('option').map((option) => option.getAttribute('value'))
    expect(options).not.toContain('OPEN')
    expect(options).toContain('INVESTIGATION')
  })

  it('提交目标状态与原因', async () => {
    const onTransition = vi.fn()
    render(<TransitionPanel currentStatus="AI_DRAFTED" onTransition={onTransition} />)

    await userEvent.selectOptions(screen.getByLabelText('目标状态'), 'OPEN')
    await userEvent.type(screen.getByLabelText('流转原因'), '人工复核通过')
    await userEvent.click(screen.getByRole('button', { name: '提交状态流转' }))

    expect(onTransition).toHaveBeenCalledWith({ toState: 'OPEN', reason: '人工复核通过' })
  })
})
