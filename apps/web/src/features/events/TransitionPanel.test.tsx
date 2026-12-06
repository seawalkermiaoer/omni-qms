import { describe, expect, it, vi } from 'vitest'
import { act, render, screen } from '@testing-library/react'
import { i18n } from '@/shared/i18n'
import userEvent from '@testing-library/user-event'
import { TransitionPanel } from '@/features/events/TransitionPanel'

describe('状态流转', () => {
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
