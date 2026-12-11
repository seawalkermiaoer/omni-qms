import { describe, expect, it, vi } from 'vitest'
import { act, render, screen, waitFor } from '@testing-library/react'
import { i18n } from '@/shared/i18n'
import userEvent from '@testing-library/user-event'
import { CapaPlanForm } from '@/features/capa/CapaPlanForm'

async function fillValidPlan() {
  await userEvent.type(screen.getByLabelText('CAPA 标题'), '冷链偏离 CAPA')
  await userEvent.type(screen.getByLabelText('根因'), '转运车保温失效')
  await userEvent.type(screen.getByLabelText('判定标准'), '观察窗口内无再次偏离')
  await userEvent.type(screen.getByLabelText('度量指标'), 'excursion_count')
  await userEvent.type(screen.getByLabelText('观察窗口开始'), '2026-11-01T00:00:00Z')
  await userEvent.type(screen.getByLabelText('观察窗口结束'), '2026-12-01T00:00:00Z')
  await userEvent.type(screen.getByLabelText('责任人'), 'actor-qa')
  await userEvent.type(screen.getByLabelText('审核人'), 'actor-director')
  await userEvent.type(screen.getByLabelText('到期日'), '2026-12-31T00:00:00Z')
  await userEvent.type(screen.getByLabelText('根因证据编号 1'), 'source-1')
  await userEvent.type(screen.getByLabelText('根因证据版本 1'), '1')
}

describe('CAPA 计划', () => {
  it('saves all plan fields and incomplete evidence rows without validating, isolated by event', async () => {
    const onSubmit = vi.fn()
    const first = render(<CapaPlanForm eventId="event-1" onSubmit={onSubmit} />)
    await fillValidPlan()
    await userEvent.click(screen.getByRole('button', { name: '新增根因证据' }))
    await userEvent.selectOptions(screen.getByLabelText('根因证据类型 2'), 'CONTROLLED_DOCUMENT')
    await userEvent.type(screen.getByLabelText('根因证据编号 2'), 'unfinished-document')
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.saveDraft') }))
    expect(onSubmit).not.toHaveBeenCalled()
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
    first.unmount()

    const other = render(<CapaPlanForm eventId="event-2" onSubmit={onSubmit} />)
    expect(screen.getByLabelText('CAPA 标题')).toHaveValue('')
    expect(screen.queryByLabelText('根因证据编号 2')).not.toBeInTheDocument()
    other.unmount()

    const restored = render(<CapaPlanForm eventId="event-1" onSubmit={onSubmit} />)
    expect(screen.getByLabelText('CAPA 标题')).toHaveValue('冷链偏离 CAPA')
    expect(screen.getByLabelText('根因')).toHaveValue('转运车保温失效')
    expect(screen.getByLabelText('判定标准')).toHaveValue('观察窗口内无再次偏离')
    expect(screen.getByLabelText('度量指标')).toHaveValue('excursion_count')
    expect(screen.getByLabelText('观察窗口开始')).toHaveValue('2026-11-01T00:00:00Z')
    expect(screen.getByLabelText('观察窗口结束')).toHaveValue('2026-12-01T00:00:00Z')
    expect(screen.getByLabelText('责任人')).toHaveValue('actor-qa')
    expect(screen.getByLabelText('审核人')).toHaveValue('actor-director')
    expect(screen.getByLabelText('到期日')).toHaveValue('2026-12-31T00:00:00Z')
    expect(screen.getByLabelText('根因证据类型 2')).toHaveValue('CONTROLLED_DOCUMENT')
    expect(screen.getByLabelText('根因证据编号 2')).toHaveValue('unfinished-document')
    expect(screen.getByLabelText('根因证据版本 2')).toHaveValue('')
    await userEvent.click(screen.getByRole('button', { name: '提交 CAPA 计划' }))
    expect(screen.getByRole('alert')).toHaveTextContent('必须附根因证据')
    expect(screen.getByRole('button', { name: i18n.t('records.deleteDraft') })).toBeInTheDocument()
    restored.unmount()
    render(<CapaPlanForm eventId="event-1" onSubmit={onSubmit} />)
    expect(screen.getByLabelText('根因证据编号 2')).toHaveValue('unfinished-document')
  })

  it('retains a saved draft on server failure and clears it only after a successful pending submission', async () => {
    let finish!: () => void
    const onSubmit = vi.fn<() => Promise<void>>()
      .mockRejectedValueOnce(new Error('CAPA_PLAN_INVALID'))
      .mockImplementationOnce(() => new Promise<void>((resolve) => { finish = resolve }))
    const first = render(<CapaPlanForm eventId="event-1" onSubmit={onSubmit} />)
    await fillValidPlan()
    await userEvent.click(screen.getByRole('button', { name: i18n.t('records.saveDraft') }))
    await userEvent.click(screen.getByRole('button', { name: '提交 CAPA 计划' }))
    await waitFor(() => expect(onSubmit).toHaveBeenCalledTimes(1))
    expect(screen.getByRole('button', { name: i18n.t('records.deleteDraft') })).toBeInTheDocument()
    first.unmount()
    const restored = render(<CapaPlanForm eventId="event-1" onSubmit={onSubmit} />)
    expect(screen.getByLabelText('CAPA 标题')).toHaveValue('冷链偏离 CAPA')
    await userEvent.click(screen.getByRole('button', { name: '提交 CAPA 计划' }))
    expect(screen.getByRole('button', { name: '提交 CAPA 计划' })).toBeDisabled()
    expect(screen.getByRole('button', { name: i18n.t('records.saveDraft') })).toBeDisabled()
    expect(screen.getByLabelText('根因证据编号 1')).toBeDisabled()
    await userEvent.click(screen.getByRole('button', { name: '提交 CAPA 计划' }))
    expect(onSubmit).toHaveBeenCalledTimes(2)
    await act(async () => { finish() })
    expect(screen.queryByRole('button', { name: i18n.t('records.deleteDraft') })).not.toBeInTheDocument()
    restored.unmount()
    render(<CapaPlanForm eventId="event-1" onSubmit={onSubmit} />)
    expect(screen.getByLabelText('CAPA 标题')).toHaveValue('')
  })
  it('switches validation and labels without changing a drafted plan or ISO dates', async () => {
    const onSubmit = vi.fn()
    render(<CapaPlanForm eventId="event-1" onSubmit={onSubmit} />)
    await userEvent.click(screen.getByRole('button', { name: '提交 CAPA 计划' }))
    expect(screen.getByRole('alert')).toHaveTextContent('必须填写 CAPA 标题')

    await fillValidPlan()
    await act(async () => { await i18n.changeLanguage('en') })

    expect(screen.getByRole('heading', { name: 'New CAPA plan' })).toBeInTheDocument()
    expect(screen.getByRole('alert')).toHaveTextContent('A CAPA title is required')
    expect(screen.getByRole('alert')).not.toHaveTextContent('必须填写 CAPA 标题')
    expect(screen.getByLabelText('CAPA title')).toHaveValue('冷链偏离 CAPA')
    expect(screen.getByLabelText('Root cause evidence ID 1')).toHaveValue('source-1')
    expect(screen.getByLabelText('Root cause evidence version 1')).toHaveValue('1')
    expect(screen.getByLabelText('Observation window start')).toHaveValue('2026-11-01T00:00:00Z')
    await userEvent.click(screen.getByRole('button', { name: 'Submit CAPA plan' }))

    expect(onSubmit).toHaveBeenCalledWith(expect.objectContaining({
      title: '冷链偏离 CAPA',
      rootCause: '转运车保温失效',
      rootCauseEvidence: [{ refType: 'SOURCE_RECORD_VERSION', refId: 'source-1', version: '1' }],
      observationWindowStart: '2026-11-01T00:00:00Z',
      observationWindowEnd: '2026-12-01T00:00:00Z',
      dueDate: '2026-12-31T00:00:00Z',
    }))
  })

  it('缺少判定标准或根因证据时不可提交', async () => {
    const onSubmit = vi.fn()
    render(<CapaPlanForm eventId="event-1" onSubmit={onSubmit} />)

    await userEvent.click(screen.getByRole('button', { name: '提交 CAPA 计划' }))

    expect(await screen.findByRole('alert')).toHaveTextContent('缺少有效性判定标准')
    expect(screen.getByRole('alert')).toHaveTextContent('必须附根因证据')
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('审核人必须独立于责任人', async () => {
    const onSubmit = vi.fn()
    render(<CapaPlanForm eventId="event-1" onSubmit={onSubmit} />)

    await fillValidPlan()
    await userEvent.clear(screen.getByLabelText('审核人'))
    await userEvent.type(screen.getByLabelText('审核人'), 'actor-qa')
    await userEvent.click(screen.getByRole('button', { name: '提交 CAPA 计划' }))

    expect(await screen.findByRole('alert')).toHaveTextContent('审核人必须独立于责任人')
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('观察窗口必须有序', async () => {
    const onSubmit = vi.fn()
    render(<CapaPlanForm eventId="event-1" onSubmit={onSubmit} />)

    await fillValidPlan()
    await userEvent.clear(screen.getByLabelText('观察窗口结束'))
    await userEvent.type(screen.getByLabelText('观察窗口结束'), '2026-10-01T00:00:00Z')
    await userEvent.click(screen.getByRole('button', { name: '提交 CAPA 计划' }))

    expect(await screen.findByRole('alert')).toHaveTextContent('观察窗口必须有序')
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('完整计划提交给上层', async () => {
    const onSubmit = vi.fn()
    render(<CapaPlanForm eventId="event-1" onSubmit={onSubmit} />)

    await fillValidPlan()
    await userEvent.click(screen.getByRole('button', { name: '提交 CAPA 计划' }))

    expect(onSubmit).toHaveBeenCalledWith({
      eventId: 'event-1',
      title: '冷链偏离 CAPA',
      rootCause: '转运车保温失效',
      rootCauseEvidence: [{ refType: 'SOURCE_RECORD_VERSION', refId: 'source-1', version: '1' }],
      criteria: '观察窗口内无再次偏离',
      metric: 'excursion_count',
      observationWindowStart: '2026-11-01T00:00:00Z',
      observationWindowEnd: '2026-12-01T00:00:00Z',
      ownerActorId: 'actor-qa',
      reviewerActorId: 'actor-director',
      dueDate: '2026-12-31T00:00:00Z',
    })
  })
})
