import { describe, expect, it, vi } from 'vitest'
import { act, render, screen } from '@testing-library/react'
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
