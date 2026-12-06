import { describe, expect, it, vi } from 'vitest'
import { act, render, screen } from '@testing-library/react'
import { formatDateTime, i18n } from '@/shared/i18n'
import userEvent from '@testing-library/user-event'
import { CapaPanel } from '@/features/capa/CapaPanel'
import type { Capa } from '@/shared/types'

const capa: Capa = {
  id: 'capa-1',
  title: '冷链偏离 CAPA',
  rootCause: '转运车保温失效',
  criteria: '观察窗口内无再次偏离',
  metric: 'excursion_count',
  observationWindowStart: '2026-11-01T00:00:00Z',
  observationWindowEnd: '2026-12-01T00:00:00Z',
  ownerActorId: 'actor-qa',
  reviewerActorId: 'actor-director',
  dueDate: '2026-12-31T00:00:00Z',
}

async function fillEvidence(refId: string) {
  await userEvent.type(screen.getByLabelText('有效性证据编号 1'), refId)
  await userEvent.type(screen.getByLabelText('有效性证据版本 1'), '1')
}

describe('CAPA 有效性评审', () => {
  it('localizes review validation, dates and statuses but preserves evidence and enum payloads', async () => {
    const onSubmit = vi.fn()
    render(<CapaPanel capa={capa} onSubmitEffectiveness={onSubmit}
      result={{ status: 'REOPENED', reopen: true, escalate: true, reopenedCount: 1200 }} />)
    await userEvent.click(screen.getByRole('button', { name: '提交有效性结论' }))
    await fillEvidence('原始证据-1')
    await act(async () => { await i18n.changeLanguage('en') })

    expect(screen.getByRole('alert')).toHaveTextContent('Effectiveness evidence is required')
    expect(screen.getByText('Root cause: 转运车保温失效')).toBeInTheDocument()
    expect(screen.getByText(`Observation window: ${formatDateTime(capa.observationWindowStart)} to ${formatDateTime(capa.observationWindowEnd)}`)).toBeInTheDocument()
    expect(screen.getByText('Reopen count: 1,200')).toBeInTheDocument()
    expect(screen.getByText('Escalation required')).toBeInTheDocument()
    await userEvent.selectOptions(screen.getByLabelText('Effectiveness conclusion'), 'INEFFECTIVE')
    expect(screen.getByText('An ineffective conclusion will reopen the CAPA')).toBeInTheDocument()
    await userEvent.type(screen.getByLabelText('Reviewer'), 'actor-director')
    await userEvent.type(screen.getByLabelText('Review time'), '2026-12-02T00:00:00Z')
    await userEvent.type(screen.getByLabelText('Metric result'), '1 次偏离')
    await userEvent.click(screen.getByRole('button', { name: 'Submit effectiveness conclusion' }))
    expect(onSubmit).toHaveBeenCalledWith(expect.objectContaining({
      outcome: 'INEFFECTIVE',
      evidence: [{ refType: 'SOURCE_RECORD_VERSION', refId: '原始证据-1', version: '1' }],
      reviewedAt: '2026-12-02T00:00:00Z',
      metricResult: '1 次偏离',
    }))
  })

  it('必须附证据、指定审核人并给出指标结果', async () => {
    const onSubmit = vi.fn()
    render(<CapaPanel capa={capa} onSubmitEffectiveness={onSubmit} result={null} />)

    await userEvent.click(screen.getByRole('button', { name: '提交有效性结论' }))

    expect(await screen.findByRole('alert')).toHaveTextContent('必须附有效性证据')
    expect(screen.getByRole('alert')).toHaveTextContent('必须指定审核人')
    expect(screen.getByRole('alert')).toHaveTextContent('必须填写指标结果')
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('观察窗口结束前不得评审', async () => {
    const onSubmit = vi.fn()
    render(<CapaPanel capa={capa} onSubmitEffectiveness={onSubmit} result={null} />)

    await fillEvidence('source-1')
    await userEvent.type(screen.getByLabelText('审核人'), 'actor-director')
    await userEvent.type(screen.getByLabelText('评审时间'), '2026-11-20T00:00:00Z')
    await userEvent.type(screen.getByLabelText('指标结果'), '2 次偏离')
    await userEvent.click(screen.getByRole('button', { name: '提交有效性结论' }))

    expect(await screen.findByRole('alert')).toHaveTextContent('评审时间不得早于观察窗口结束')
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('判定有效时提交证据、审核人与指标结果', async () => {
    const onSubmit = vi.fn()
    render(<CapaPanel capa={capa} onSubmitEffectiveness={onSubmit} result={null} />)

    await fillEvidence('source-1')
    await userEvent.type(screen.getByLabelText('审核人'), 'actor-director')
    await userEvent.type(screen.getByLabelText('评审时间'), '2026-12-02T00:00:00Z')
    await userEvent.type(screen.getByLabelText('指标结果'), '0 次偏离')
    await userEvent.click(screen.getByRole('button', { name: '提交有效性结论' }))

    expect(onSubmit).toHaveBeenCalledWith({
      capaId: 'capa-1',
      outcome: 'EFFECTIVE',
      evidence: [{ refType: 'SOURCE_RECORD_VERSION', refId: 'source-1', version: '1' }],
      reviewerActorId: 'actor-director',
      reviewedAt: '2026-12-02T00:00:00Z',
      metricResult: '0 次偏离',
    })
  })

  it('判定无效时提示重新打开并展示后端结论', async () => {
    const onSubmit = vi.fn()
    render(
      <CapaPanel
        capa={capa}
        onSubmitEffectiveness={onSubmit}
        result={{ status: 'REOPENED', reopen: true, escalate: true, reopenedCount: 1 }}
      />,
    )

    await userEvent.selectOptions(screen.getByLabelText('有效性结论'), 'INEFFECTIVE')
    expect(screen.getByText('判定无效将重新打开 CAPA')).toBeInTheDocument()
    expect(screen.getByText('CAPA 已重新打开')).toBeInTheDocument()
    expect(screen.getByText('需要升级处理')).toBeInTheDocument()

    await fillEvidence('source-2')
    await userEvent.type(screen.getByLabelText('审核人'), 'actor-director')
    await userEvent.type(screen.getByLabelText('评审时间'), '2026-12-02T00:00:00Z')
    await userEvent.type(screen.getByLabelText('指标结果'), '1 次偏离')
    await userEvent.click(screen.getByRole('button', { name: '提交有效性结论' }))

    expect(onSubmit).toHaveBeenCalledWith({
      capaId: 'capa-1',
      outcome: 'INEFFECTIVE',
      evidence: [{ refType: 'SOURCE_RECORD_VERSION', refId: 'source-2', version: '1' }],
      reviewerActorId: 'actor-director',
      reviewedAt: '2026-12-02T00:00:00Z',
      metricResult: '1 次偏离',
    })
  })
})
