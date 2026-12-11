import { describe, expect, it, vi } from 'vitest'
import { act, render, screen, waitFor } from '@testing-library/react'
import { i18n } from '@/shared/i18n'
import userEvent from '@testing-library/user-event'
import { ContainmentForm } from '@/features/containment/ContainmentForm'

describe('发起围堵', () => {
  it('所有围堵字段保存为未校验草稿，并按事件版本隔离', async () => {
    const onSubmit = vi.fn()
    const form = (scope: string) => <ContainmentForm key={scope} draftScope={scope} onSubmit={onSubmit} />
    const view = render(form('event-1:v1:new-containment'))
    await userEvent.selectOptions(screen.getByLabelText('动作类型'), 'LINE_STOP')
    await userEvent.selectOptions(screen.getByLabelText('授权依据种类'), 'POLICY')
    const fields = {
      围堵原因: '待补充', 目标系统: 'MES', 目标对象: 'LINE-1', 目标版本: 'v3',
      授权依据: 'policy-1', 数量: '-2', 单位: 'piece', 截止时间: '待确定',
    }
    for (const [label, value] of Object.entries(fields)) {
      await userEvent.clear(screen.getByLabelText(label))
      await userEvent.type(screen.getByLabelText(label), value)
    }
    await userEvent.click(screen.getByRole('button', { name: '保存草稿' }))
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
    expect(onSubmit).not.toHaveBeenCalled()
    view.rerender(form('event-2:v1:new-containment'))
    expect(screen.getByLabelText('围堵原因')).toHaveValue('')
    view.rerender(form('event-1:v2:new-containment'))
    expect(screen.getByLabelText('围堵原因')).toHaveValue('')
    view.rerender(form('event-1:v1:new-containment'))
    expect(screen.getByLabelText('动作类型')).toHaveValue('LINE_STOP')
    expect(screen.getByLabelText('授权依据种类')).toHaveValue('POLICY')
    for (const [label, value] of Object.entries(fields)) {
      expect(screen.getByLabelText(label)).toHaveValue(label === '数量' ? Number(value) : value)
    }
    await userEvent.click(screen.getByRole('button', { name: '发起围堵' }))
    expect(screen.getByRole('alert')).toHaveTextContent('数量必须为正数')
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('围堵创建失败不清字段和草稿，成功才清除', async () => {
    const onSubmit = vi.fn().mockRejectedValueOnce(new Error('AUTHORIZATION_REJECTED')).mockResolvedValue(undefined)
    render(<ContainmentForm draftScope="event-1:v1:new" onSubmit={onSubmit} />)
    const fields = { 围堵原因: '检查', 目标系统: 'WMS', 目标对象: 'LOT-1', 目标版本: '1', 授权依据: 'QA-1', 数量: '10', 截止时间: '2027-01-01T00:00:00Z' }
    for (const [label, value] of Object.entries(fields)) await userEvent.type(screen.getByLabelText(label), value)
    await userEvent.click(screen.getByRole('button', { name: '保存草稿' }))
    await userEvent.click(screen.getByRole('button', { name: '发起围堵' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('AUTHORIZATION_REJECTED')
    expect(screen.getByLabelText('目标对象')).toHaveValue('LOT-1')
    expect(screen.getByRole('button', { name: '删除已存草稿' })).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: '发起围堵' }))
    await waitFor(() => expect(screen.queryByRole('button', { name: '删除已存草稿' })).not.toBeInTheDocument())
  })

  it('switches visible validation and submits the same enum and numeric payload in English', async () => {
    const onSubmit = vi.fn()
    render(<ContainmentForm onSubmit={onSubmit} />)
    await userEvent.click(screen.getByRole('button', { name: '发起围堵' }))
    expect(screen.getByRole('alert')).toHaveTextContent('必须填写围堵原因')
    await act(async () => { await i18n.changeLanguage('en') })
    expect(screen.getByRole('alert')).toHaveTextContent('A containment reason is required')

    await userEvent.selectOptions(screen.getByLabelText('Action type'), 'LOT_HOLD')
    await userEvent.type(screen.getByLabelText('Containment reason'), 'MICROBIOLOGICAL')
    await userEvent.type(screen.getByLabelText('Target system'), 'WMS')
    await userEvent.type(screen.getByLabelText('Target object'), 'LOT-2026-0001')
    await userEvent.type(screen.getByLabelText('Target version'), '1')
    await userEvent.selectOptions(screen.getByLabelText('Authorization kind'), 'HUMAN_DECISION')
    await userEvent.type(screen.getByLabelText('Authorization reference'), 'QA-DECISION-0001')
    await userEvent.type(screen.getByLabelText('Quantity'), '100')
    await userEvent.type(screen.getByLabelText('Deadline'), '2027-01-01T00:00:00Z')
    await userEvent.click(screen.getByRole('button', { name: 'Initiate containment' }))
    expect(onSubmit).toHaveBeenCalledWith({
      actionType: 'LOT_HOLD', holdReason: 'MICROBIOLOGICAL', targetSourceSystem: 'WMS',
      targetRef: 'LOT-2026-0001', targetVersion: '1', authorizationKind: 'HUMAN_DECISION',
      authorizationReference: 'QA-DECISION-0001', quantity: 100, unit: 'kg',
      deadlineAt: '2027-01-01T00:00:00Z',
    })
  })

  it('提交围堵动作、目标、目标版本、授权依据与期限', async () => {
    const onSubmit = vi.fn()
    render(<ContainmentForm onSubmit={onSubmit} />)

    await userEvent.selectOptions(screen.getByLabelText('动作类型'), 'LOT_HOLD')
    await userEvent.type(screen.getByLabelText('围堵原因'), 'MICROBIOLOGICAL')
    await userEvent.type(screen.getByLabelText('目标系统'), 'WMS')
    await userEvent.type(screen.getByLabelText('目标对象'), 'LOT-2026-0001')
    await userEvent.type(screen.getByLabelText('目标版本'), '1')
    await userEvent.selectOptions(screen.getByLabelText('授权依据种类'), 'HUMAN_DECISION')
    await userEvent.type(screen.getByLabelText('授权依据'), 'QA-DECISION-0001')
    await userEvent.type(screen.getByLabelText('数量'), '100')
    await userEvent.type(screen.getByLabelText('截止时间'), '2027-01-01T00:00:00Z')
    await userEvent.click(screen.getByRole('button', { name: '发起围堵' }))

    expect(onSubmit).toHaveBeenCalledWith({
      actionType: 'LOT_HOLD',
      holdReason: 'MICROBIOLOGICAL',
      targetSourceSystem: 'WMS',
      targetRef: 'LOT-2026-0001',
      targetVersion: '1',
      authorizationKind: 'HUMAN_DECISION',
      authorizationReference: 'QA-DECISION-0001',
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

  it('缺少目标版本时拒绝提交', async () => {
    const onSubmit = vi.fn()
    render(<ContainmentForm onSubmit={onSubmit} />)

    await userEvent.type(screen.getByLabelText('围堵原因'), 'MICROBIOLOGICAL')
    await userEvent.type(screen.getByLabelText('目标系统'), 'WMS')
    await userEvent.type(screen.getByLabelText('目标对象'), 'LOT-2026-0001')
    await userEvent.click(screen.getByRole('button', { name: '发起围堵' }))

    expect(screen.getByText('必须填写目标版本')).toBeInTheDocument()
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('缺少授权依据时拒绝提交', async () => {
    const onSubmit = vi.fn()
    render(<ContainmentForm onSubmit={onSubmit} />)

    await userEvent.type(screen.getByLabelText('围堵原因'), 'MICROBIOLOGICAL')
    await userEvent.type(screen.getByLabelText('目标系统'), 'WMS')
    await userEvent.type(screen.getByLabelText('目标对象'), 'LOT-2026-0001')
    await userEvent.type(screen.getByLabelText('目标版本'), '1')
    await userEvent.click(screen.getByRole('button', { name: '发起围堵' }))

    expect(screen.getByText('必须填写授权依据')).toBeInTheDocument()
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('数量必须为正数', async () => {
    const onSubmit = vi.fn()
    render(<ContainmentForm onSubmit={onSubmit} />)

    await userEvent.type(screen.getByLabelText('围堵原因'), 'MICROBIOLOGICAL')
    await userEvent.type(screen.getByLabelText('目标系统'), 'WMS')
    await userEvent.type(screen.getByLabelText('目标对象'), 'LOT-2026-0001')
    await userEvent.type(screen.getByLabelText('目标版本'), '1')
    await userEvent.type(screen.getByLabelText('授权依据'), 'QA-DECISION-0001')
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
    await userEvent.type(screen.getByLabelText('目标版本'), '1')
    await userEvent.type(screen.getByLabelText('授权依据'), 'QA-DECISION-0001')
    await userEvent.type(screen.getByLabelText('数量'), '100')
    await userEvent.click(screen.getByRole('button', { name: '发起围堵' }))

    expect(screen.getByText('必须填写截止时间')).toBeInTheDocument()
    expect(onSubmit).not.toHaveBeenCalled()
  })
})
