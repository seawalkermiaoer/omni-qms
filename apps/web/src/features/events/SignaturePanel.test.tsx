import { describe, expect, it, vi } from 'vitest'
import { act, render, screen } from '@testing-library/react'
import { i18n } from '@/shared/i18n'
import userEvent from '@testing-library/user-event'
import { SignaturePanel } from '@/features/events/SignaturePanel'

describe('电子签名面板', () => {
  it('switches password validation and closure labels while preserving signing inputs', async () => {
    const onSign = vi.fn()
    render(<SignaturePanel actorType="HUMAN" blockers={[]} onSign={onSign} />)

    await userEvent.click(screen.getByRole('button', { name: '确认签署审阅' }))
    await act(async () => { await i18n.changeLanguage('en') })
    expect(screen.getByRole('alert')).toHaveTextContent('A signing password is required')
    expect(screen.getByText('Current identity: Human')).toBeInTheDocument()
    expect(screen.getByRole('heading', { name: 'Closure gate' })).toBeInTheDocument()
    expect(screen.getByText('No blockers')).toBeInTheDocument()

    await userEvent.selectOptions(screen.getByLabelText('Signing meaning'), 'CLOSE')
    await userEvent.type(screen.getByLabelText('Signing password'), 'QaPass123!')
    await userEvent.click(screen.getByRole('button', { name: 'Confirm signature and close' }))
    expect(onSign).toHaveBeenCalledWith({ password: 'QaPass123!', signingMeaning: 'CLOSE' })
  })

  it('keeps closure blockers and review availability in English', async () => {
    await i18n.changeLanguage('en')
    const onSign = vi.fn()
    render(<SignaturePanel actorType="HUMAN" blockers={['现场核实尚未完成']} onSign={onSign} />)
    await userEvent.selectOptions(screen.getByLabelText('Signing meaning'), 'CLOSE')
    expect(screen.getByText('现场核实尚未完成')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Confirm signature and close' })).toBeDisabled()
    await userEvent.selectOptions(screen.getByLabelText('Signing meaning'), 'REVIEW')
    expect(screen.getByRole('button', { name: 'Confirm review signature' })).toBeEnabled()
  })

  it('关闭含义存在阻断项时禁止签署', async () => {
    render(
      <SignaturePanel
        actorType="HUMAN"
        blockers={['围堵尚未核实实际状态']}
        onSign={vi.fn()}
      />,
    )

    await userEvent.selectOptions(screen.getByLabelText('签名含义'), 'CLOSE')

    expect(screen.getByText('围堵尚未核实实际状态')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: '确认签署并关闭' })).toBeDisabled()
  })

  it('审阅含义不受关闭闸门限制', async () => {
    const onSign = vi.fn()
    render(
      <SignaturePanel
        actorType="HUMAN"
        blockers={['围堵尚未核实实际状态']}
        onSign={onSign}
      />,
    )

    await userEvent.selectOptions(screen.getByLabelText('签名含义'), 'REVIEW')
    await userEvent.type(screen.getByLabelText('签署密码'), 'QaPass123!')
    await userEvent.click(screen.getByRole('button', { name: '确认签署审阅' }))

    expect(onSign).toHaveBeenCalledWith({ password: 'QaPass123!', signingMeaning: 'REVIEW' })
  })

  it('必须输入签署密码', async () => {
    const onSign = vi.fn()
    render(<SignaturePanel actorType="HUMAN" blockers={[]} onSign={onSign} />)

    await userEvent.click(screen.getByRole('button', { name: '确认签署审阅' }))

    expect(await screen.findByRole('alert')).toHaveTextContent('必须输入签署密码')
    expect(onSign).not.toHaveBeenCalled()
  })

  it('提交密码与签名含义', async () => {
    const onSign = vi.fn()
    render(<SignaturePanel actorType="HUMAN" blockers={[]} onSign={onSign} />)

    await userEvent.selectOptions(screen.getByLabelText('签名含义'), 'CLOSE')
    await userEvent.type(screen.getByLabelText('签署密码'), 'QaPass123!')
    await userEvent.click(screen.getByRole('button', { name: '确认签署并关闭' }))

    expect(onSign).toHaveBeenCalledWith({ password: 'QaPass123!', signingMeaning: 'CLOSE' })
  })

  it('展示后端返回的 G3 拦截', async () => {
    const onSign = vi.fn().mockRejectedValue(new Error('AGENT_G3_REJECTED'))
    render(<SignaturePanel actorType="AGENT" blockers={[]} onSign={onSign} />)

    await userEvent.type(screen.getByLabelText('签署密码'), 'irrelevant')
    await userEvent.click(screen.getByRole('button', { name: '确认签署审阅' }))

    expect(await screen.findByRole('alert')).toHaveTextContent('AGENT_G3_REJECTED')
  })
})
