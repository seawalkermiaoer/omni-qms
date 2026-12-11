import { describe, expect, it, vi } from 'vitest'
import { act, render, screen, waitFor } from '@testing-library/react'
import { DraftScopeProvider } from '@/shared/lib/useDraftState'
import { i18n } from '@/shared/i18n'
import userEvent from '@testing-library/user-event'
import { EventWorkbench } from './EventWorkbench'
import type { QualityEvent } from '@/shared/types'

const event: QualityEvent = {
  id: 'event-1',
  bizCode: 'QE-001',
  title: '巴氏杀菌 CCP 越限',
  description: '杀菌温度持续低于关键限值。',
  severity: 'MAJOR',
  status: 'AI_DRAFTED',
  version: 1,
  origin: 'AI_DRAFTED',
  createdByKind: 'AGENT',
  traitRef: 'food.temperature_excursion',
  traitPayload: { measured_value: 92, limit_max: 90, unit: 'celsius' },
  citations: [
    {
      refType: 'CONTROLLED_DOCUMENT',
      refId: 'doc-1',
      version: '1.0',
      quote: '杀菌温度不得低于 72℃。',
    },
  ],
  sourceRefs: [
    {
      refType: 'SOURCE_RECORD_VERSION',
      refId: 'LIMS-100',
      version: '3',
    },
  ],
  closure: { isClear: false, blockers: [{ code: 'CONTAINMENT_PENDING', detail: null }] },
  closedAt: null,
}

describe('EventWorkbench', () => {
  it('不完整编辑可保存草稿，按事件、版本、租户和人员隔离恢复', async () => {
    const onSave = vi.fn()
    const editor = (identity: string, record: QualityEvent) => (
      <DraftScopeProvider scope={identity}>
        <EventWorkbench key={`${identity}:${record.id}:${record.version}`} event={record} onSave={onSave} />
      </DraftScopeProvider>
    )
    const view = render(editor('tenant-1:actor-1', event))
    await userEvent.clear(screen.getByLabelText('描述'))
    await userEvent.type(screen.getByLabelText('描述'), '未完成的现场补充')
    await userEvent.click(screen.getByRole('button', { name: '保存草稿' }))
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
    expect(onSave).not.toHaveBeenCalled()
    for (const identity of ['tenant-2:actor-1', 'tenant-1:actor-2']) {
      view.rerender(editor(identity, event))
      expect(screen.getByLabelText('描述')).toHaveValue(event.description)
    }
    view.rerender(editor('tenant-1:actor-1', { ...event, id: 'event-2' }))
    expect(screen.getByLabelText('描述')).toHaveValue(event.description)
    view.rerender(editor('tenant-1:actor-1', { ...event, version: 2 }))
    expect(screen.getByLabelText('描述')).toHaveValue(event.description)
    view.rerender(editor('tenant-1:actor-1', event))
    expect(screen.getByLabelText('描述')).toHaveValue('未完成的现场补充')
    expect(screen.getByLabelText('修改原因')).toHaveValue('')
  })

  it('外部版本刷新不会迁移旧版本的草稿或未保存输入', async () => {
    const onSave = vi.fn()
    const view = render(<EventWorkbench event={event} onSave={onSave} />)
    await userEvent.type(screen.getByLabelText('修改原因'), '旧版本草稿')
    await userEvent.click(screen.getByRole('button', { name: '保存草稿' }))
    await userEvent.type(screen.getByLabelText('修改原因'), '未存补充')
    view.rerender(<EventWorkbench event={{ ...event, version: 2, description: '外部最新描述' }} onSave={onSave} />)
    expect(screen.getByLabelText('描述')).toHaveValue('外部最新描述')
    expect(screen.getByLabelText('修改原因')).toHaveValue('')
    expect(localStorage.getItem('qms.draft.v1:standalone:event:event-1:v1:edit')).not.toBeNull()
    expect(localStorage.getItem('qms.draft.v1:standalone:event:event-1:v2:edit')).toBeNull()
    expect(onSave).not.toHaveBeenCalled()
  })

  it('正式保存失败保留编辑和草稿，仅成功后清除草稿', async () => {
    const onSave = vi.fn().mockRejectedValueOnce(new Error('VERSION_CONFLICT')).mockResolvedValue(undefined)
    render(<EventWorkbench event={event} onSave={onSave} />)
    await userEvent.type(screen.getByLabelText('修改原因'), '现场复核')
    await userEvent.click(screen.getByRole('button', { name: '保存草稿' }))
    await userEvent.click(screen.getByRole('button', { name: '保存修订' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('VERSION_CONFLICT')
    expect(screen.getByLabelText('修改原因')).toHaveValue('现场复核')
    expect(screen.getByRole('button', { name: '删除已存草稿' })).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: '保存修订' }))
    await waitFor(() => expect(screen.queryByRole('button', { name: '删除已存草稿' })).not.toBeInTheDocument())
  })

  it('switches visible validation while leaving user data, citations and revision payloads intact', async () => {
    const onSave = vi.fn()
    const user = userEvent.setup()
    render(<EventWorkbench event={event} onSave={onSave} />)

    await user.click(screen.getByRole('button', { name: '查看引用 doc-1' }))
    await user.click(screen.getByRole('button', { name: '保存修订' }))
    await act(async () => { await i18n.changeLanguage('en') })
    expect(screen.getByRole('alert')).toHaveTextContent('A reason for change is required')
    expect(screen.getByText('AI drafted')).toBeInTheDocument()
    expect(screen.getByRole('heading', { name: 'Source facts' })).toBeInTheDocument()
    expect(screen.getByRole('heading', { name: event.title })).toBeInTheDocument()
    expect(screen.getByText('杀菌温度不得低于 72℃。')).toBeInTheDocument()
    expect(screen.getByLabelText('Description')).toHaveValue(event.description)
    expect(screen.getByText('SOURCE_RECORD_VERSION · LIMS-100 · v3')).toBeInTheDocument()

    await user.type(screen.getByLabelText('Reason for change'), '现场复核')
    await user.click(screen.getByRole('button', { name: 'Save revision' }))
    expect(onSave).toHaveBeenCalledWith({
      description: event.description, reasonForChange: '现场复核', version: 1,
    })
    await act(async () => { await i18n.changeLanguage('zh-CN') })
    expect(screen.getByRole('button', { name: '保存修订' })).toBeInTheDocument()
    expect(screen.getByLabelText('修改原因')).toHaveValue('现场复核')
  })

  it('retranslates a visible save failure after switching language', async () => {
    const user = userEvent.setup()
    render(<EventWorkbench event={event} onSave={vi.fn().mockRejectedValue(null)} />)
    await user.type(screen.getByLabelText('修改原因'), '现场复核')
    await user.click(screen.getByRole('button', { name: '保存修订' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('保存失败')
    await act(async () => { await i18n.changeLanguage('en') })
    expect(screen.getByRole('alert')).toHaveTextContent('Save failed')
  })

  it('展示状态、来源事实版本与引用原文', async () => {
    const user = userEvent.setup()
    render(<EventWorkbench event={event} onSave={vi.fn()} />)

    expect(screen.getByText('AI 起草')).toBeInTheDocument()
    expect(screen.getByText('SOURCE_RECORD_VERSION · LIMS-100 · v3')).toBeInTheDocument()

    await user.click(screen.getByRole('button', { name: '查看引用 doc-1' }))
    expect(screen.getByText('CONTROLLED_DOCUMENT · v1.0')).toBeInTheDocument()
    expect(screen.getByText('杀菌温度不得低于 72℃。')).toBeInTheDocument()
  })

  it('不在前端断言来源新鲜度', () => {
    render(<EventWorkbench event={event} onSave={vi.fn()} />)

    expect(screen.queryByText('来源新鲜')).not.toBeInTheDocument()
    expect(screen.queryByText('来源已过期')).not.toBeInTheDocument()
  })

  it('保存失败时展示后端错误', async () => {
    const onSave = vi.fn().mockRejectedValue(new Error('VERSION_CONFLICT'))
    const user = userEvent.setup()
    render(<EventWorkbench event={event} onSave={onSave} />)

    await user.type(screen.getByLabelText('修改原因'), '现场复核')
    await user.click(screen.getByRole('button', { name: '保存修订' }))

    expect(await screen.findByRole('alert')).toHaveTextContent('VERSION_CONFLICT')
  })

  it('requires a reason for change before saving', async () => {
    const onSave = vi.fn()
    const user = userEvent.setup()
    render(<EventWorkbench event={event} onSave={onSave} />)

    await user.clear(screen.getByLabelText('描述'))
    await user.type(screen.getByLabelText('描述'), '补充现场核实结果。')
    await user.click(screen.getByRole('button', { name: '保存修订' }))

    expect(await screen.findByText('必须填写修改原因')).toBeInTheDocument()
    expect(onSave).not.toHaveBeenCalled()
  })

  it('submits the revision with the current version', async () => {
    const onSave = vi.fn()
    const user = userEvent.setup()
    render(<EventWorkbench event={event} onSave={onSave} />)

    await user.clear(screen.getByLabelText('描述'))
    await user.type(screen.getByLabelText('描述'), '补充现场核实结果。')
    await user.type(screen.getByLabelText('修改原因'), '现场复核')
    await user.click(screen.getByRole('button', { name: '保存修订' }))

    expect(onSave).toHaveBeenCalledWith({
      description: '补充现场核实结果。',
      reasonForChange: '现场复核',
      version: 1,
    })
  })
})
