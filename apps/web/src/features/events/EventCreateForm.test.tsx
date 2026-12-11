import { describe, expect, it, vi } from 'vitest'
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { EventCreateForm } from '@/features/events/EventCreateForm'
import { ApiError } from '@/shared/api/client'
import { i18n } from '@/shared/i18n'

const sourceRecordId = '11111111-1111-4111-8111-111111111111'

async function fillForm() {
  await userEvent.type(screen.getByLabelText('源记录 ID（UUID）'), ` ${sourceRecordId} `)
  await userEvent.type(screen.getByLabelText('确定性规则 ID'), ' registered-rule ')
  await userEvent.type(screen.getByLabelText('事件标题'), ' 质量异常 ')
}

describe('事件新增表单', () => {
  it('说明真实源事实边界，提交裁剪后的引用与默认严重度，成功清除草稿', async () => {
    const onSubmit = vi.fn(async () => undefined)
    render(<EventCreateForm actorType="HUMAN" onSubmit={onSubmit} />)
    expect(screen.getByText(/只引用已摄入的真实源记录/)).toBeInTheDocument()
    expect(screen.getByText(/API 核查注册规则与源记录最新版本是否匹配/)).toBeInTheDocument()
    await fillForm()
    await userEvent.type(screen.getByLabelText('描述'), ' 现场复核 ')
    await userEvent.click(screen.getByRole('button', { name: '保存草稿' }))
    await userEvent.click(screen.getByRole('button', { name: '创建事件' }))
    await waitFor(() => expect(onSubmit).toHaveBeenCalledWith({
      sourceRecordId, ruleId: 'registered-rule', title: '质量异常', severity: 'MAJOR', description: '现场复核',
    }))
    await waitFor(() => expect(screen.queryByRole('button', { name: '删除已存草稿' })).not.toBeInTheDocument())
    expect(Object.keys(localStorage)).toHaveLength(0)
  })

  it('校验 UUID 和必填字段，但不要求草稿完整或描述必填', async () => {
    const onSubmit = vi.fn()
    render(<EventCreateForm actorType="SYSTEM" onSubmit={onSubmit} />)
    await userEvent.type(screen.getByLabelText('源记录 ID（UUID）'), 'not-a-uuid')
    await userEvent.clear(screen.getByLabelText('严重度'))
    await userEvent.click(screen.getByRole('button', { name: '创建事件' }))
    expect(screen.getByText('必须填写有效的源记录 UUID')).toBeInTheDocument()
    expect(screen.getByText('必须填写注册的确定性规则 ID')).toBeInTheDocument()
    expect(screen.getByText('必须填写事件标题')).toBeInTheDocument()
    expect(screen.getByText('必须填写严重度')).toBeInTheDocument()
    expect(onSubmit).not.toHaveBeenCalled()
    await userEvent.click(screen.getByRole('button', { name: '保存草稿' }))
    expect(screen.getByText('草稿已保存到本机，重新打开可继续编辑。')).toBeInTheDocument()
  })

  it('失败时显示本地化规则错误并保留输入与已保存草稿', async () => {
    const onSubmit = vi.fn(async () => { throw new ApiError(422, {
      code: 'RULE_NOT_MATCHED', message: 'backend message', request_id: 'request-1',
    }) })
    render(<EventCreateForm actorType="HUMAN" onSubmit={onSubmit} />)
    await fillForm()
    await userEvent.click(screen.getByRole('button', { name: '保存草稿' }))
    await userEvent.click(screen.getByRole('button', { name: '创建事件' }))
    expect(await screen.findByText('规则与源记录最新版本不匹配（RULE_NOT_MATCHED）')).toBeInTheDocument()
    expect(screen.getByLabelText('事件标题')).toHaveValue(' 质量异常 ')
    expect(screen.getByRole('button', { name: '删除已存草稿' })).toBeInTheDocument()
    expect(Object.keys(localStorage)).toHaveLength(1)
  })

  it('pending 时禁止字段、草稿操作和重复提交', async () => {
    let finish!: () => void
    const onSubmit = vi.fn(() => new Promise<void>((resolve) => { finish = resolve }))
    render(<EventCreateForm actorType="HUMAN" onSubmit={onSubmit} />)
    await fillForm()
    const button = screen.getByRole('button', { name: '创建事件' })
    fireEvent.submit(button.closest('form')!)
    fireEvent.submit(button.closest('form')!)
    expect(onSubmit).toHaveBeenCalledTimes(1)
    expect(button).toBeDisabled()
    expect(screen.getByLabelText('事件标题')).toBeDisabled()
    expect(screen.getByRole('button', { name: '保存草稿' })).toBeDisabled()
    await act(async () => finish())
    expect(button).toBeEnabled()
  })

  it('未完整填写的草稿在卸载重开后恢复，未保存的更改不恢复', async () => {
    const onSubmit = vi.fn()
    const view = render(<EventCreateForm actorType="HUMAN" onSubmit={onSubmit} />)
    await userEvent.type(screen.getByLabelText('事件标题'), '未完整的草稿')
    await userEvent.click(screen.getByRole('button', { name: '保存草稿' }))
    await userEvent.type(screen.getByLabelText('事件标题'), '未保存')
    view.unmount()
    render(<EventCreateForm actorType="HUMAN" onSubmit={onSubmit} />)
    expect(screen.getByLabelText('事件标题')).toHaveValue('未完整的草稿')
    expect(screen.getByLabelText('源记录 ID（UUID）')).toHaveValue('')
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('AGENT 不能创建，即使直接派发表单 submit 也不调用 API', async () => {
    const onSubmit = vi.fn()
    render(<EventCreateForm actorType="AGENT" onSubmit={onSubmit} />)
    expect(screen.getByText('智能代理不能从源记录创建事件；该操作仅供人员或系统使用。')).toBeInTheDocument()
    const button = screen.getByRole('button', { name: '创建事件' })
    expect(button).toBeDisabled()
    fireEvent.submit(button.closest('form')!)
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('英文展示字段、说明、校验与未知服务端错误', async () => {
    await i18n.changeLanguage('en')
    const onSubmit = vi.fn(async () => { throw new Error('server detail') })
    render(<EventCreateForm actorType="HUMAN" onSubmit={onSubmit} />)
    expect(screen.getByText(/Only references real source records already ingested/)).toBeInTheDocument()
    expect(screen.getByText(/The API checks the registered rule against the latest source record version/)).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: 'Create event' }))
    expect(screen.getByText('A valid source record UUID is required')).toBeInTheDocument()
    await userEvent.type(screen.getByLabelText('Source record ID (UUID)'), sourceRecordId)
    await userEvent.type(screen.getByLabelText('Deterministic rule ID'), 'registered-rule')
    await userEvent.type(screen.getByLabelText('Event title'), 'Finding')
    expect(screen.getByLabelText('Severity')).toHaveValue('MAJOR')
    expect(screen.getByLabelText('Description')).toHaveValue('')
    await userEvent.click(screen.getByRole('button', { name: 'Create event' }))
    expect(await screen.findByText('Event creation failed. Your input and saved draft are retained; retry after checking the source record, rule and permissions.')).toBeInTheDocument()
  })
})
