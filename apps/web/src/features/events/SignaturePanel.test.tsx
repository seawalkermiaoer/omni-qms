import { describe, expect, it, vi } from 'vitest'
import { act, render, screen, waitFor } from '@testing-library/react'
import { i18n } from '@/shared/i18n'
import userEvent from '@testing-library/user-event'
import { SignaturePanel } from '@/features/events/SignaturePanel'
import { RecordDrawer } from '@/shared/components/RecordDrawer'

describe('电子签名面板', () => {
  it('签署中冻结输入，成功后不遗留关闭保护或密码草稿', async () => {
    let finish!: () => void
    const onSign = vi.fn(() => new Promise<void>((resolve) => { finish = resolve }))
    const close = vi.fn()
    render(<RecordDrawer open onClose={close} title="事件"><SignaturePanel actorType="HUMAN" blockers={[]} onSign={onSign} /></RecordDrawer>)
    await userEvent.type(screen.getByLabelText('签署密码'), 'OneTimePass!')
    await userEvent.click(screen.getByRole('button', { name: '确认签署审阅' }))
    expect(screen.getByLabelText('签署密码')).toBeDisabled()
    expect(screen.getByLabelText('签名含义')).toBeDisabled()
    await userEvent.click(screen.getByRole('button', { name: '确认签署审阅' }))
    expect(onSign).toHaveBeenCalledTimes(1)
    await act(async () => { finish() })
    expect(screen.getByLabelText('签署密码')).toHaveValue('')
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(close).toHaveBeenCalledOnce()
    expect(Object.keys(localStorage)).toHaveLength(0)
  })

  it('签署成功清空当次密码，再次签署必须重新填写', async () => {
    const onSign = vi.fn().mockResolvedValue(undefined)
    render(<SignaturePanel actorType="HUMAN" blockers={[]} onSign={onSign} />)
    await userEvent.type(screen.getByLabelText('签署密码'), 'OneTimePass!')
    await userEvent.click(screen.getByRole('button', { name: '确认签署审阅' }))
    await waitFor(() => expect(screen.getByLabelText('签署密码')).toHaveValue(''))
    await userEvent.click(screen.getByRole('button', { name: '确认签署审阅' }))
    expect(screen.getByRole('alert')).toHaveTextContent('必须输入签署密码')
    expect(onSign).toHaveBeenCalledTimes(1)
    expect(screen.getByRole('button', { name: '保存草稿' })).toBeInTheDocument()
  })

  it('签名含义可保存并按记录恢复，但密码从不落盘或恢复', async () => {
    const onSign = vi.fn()
    const first = render(<SignaturePanel actorType="HUMAN" blockers={[]} draftScope="event:one:signature" onSign={onSign} />)
    await userEvent.selectOptions(screen.getByLabelText('签名含义'), 'CLOSE')
    await userEvent.type(screen.getByLabelText('签署密码'), 'OneTimePass!')
    await userEvent.click(screen.getByRole('button', { name: '保存草稿' }))
    expect(onSign).not.toHaveBeenCalled()
    expect(JSON.parse(localStorage.getItem('qms.draft.v1:standalone:event:one:signature')!)).toEqual({ value: { signingMeaning: 'CLOSE' } })
    expect(JSON.stringify(Object.values(localStorage))).not.toContain('OneTimePass!')
    first.unmount()
    const other = render(<SignaturePanel actorType="HUMAN" blockers={[]} draftScope="event:two:signature" onSign={onSign} />)
    expect(screen.getByLabelText('签名含义')).toHaveValue('REVIEW')
    other.unmount()
    render(<SignaturePanel actorType="HUMAN" blockers={[]} draftScope="event:one:signature" onSign={onSign} />)
    expect(screen.getByLabelText('签名含义')).toHaveValue('CLOSE')
    expect(screen.getByLabelText('签署密码')).toHaveValue('')
    expect(screen.getByText('仅保存签名含义，不保存签署密码；正式签署仍需输入密码。')).toBeInTheDocument()
  })

  it('签署失败保留含义草稿，成功仅清除当前签署草稿', async () => {
    const onSign = vi.fn().mockRejectedValueOnce(new Error('GATE_DENIED')).mockResolvedValue(undefined)
    localStorage.setItem('qms.draft.v1:standalone:event:other:signature', JSON.stringify({ value: { signingMeaning: 'CLOSE' } }))
    render(<SignaturePanel actorType="HUMAN" blockers={[]} draftScope="event:one:signature" onSign={onSign} />)
    await userEvent.click(screen.getByRole('button', { name: '保存草稿' }))
    await userEvent.type(screen.getByLabelText('签署密码'), 'OneTimePass!')
    await userEvent.click(screen.getByRole('button', { name: '确认签署审阅' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('GATE_DENIED')
    expect(screen.getByRole('button', { name: '删除已存草稿' })).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: '确认签署审阅' }))
    await waitFor(() => expect(localStorage.getItem('qms.draft.v1:standalone:event:one:signature')).toBeNull())
    expect(localStorage.getItem('qms.draft.v1:standalone:event:other:signature')).not.toBeNull()
    expect(screen.getByLabelText('签署密码')).toHaveValue('')
  })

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
