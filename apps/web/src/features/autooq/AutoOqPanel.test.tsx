import { describe, expect, it, vi } from 'vitest'
import { act, render, screen, within } from '@testing-library/react'
import { i18n } from '@/shared/i18n'
import userEvent from '@testing-library/user-event'
import { AutoOqPanel } from '@/features/autooq/AutoOqPanel'

const report = {
  disclaimer: 'Auto-OQ 是测试证据，不是认证结论',
  cases: [
    { id: 'G3_BLOCK', title: 'G3 代理签署拦截', status: 'PASSED' as const, detail: '返回 403' },
    { id: 'TRAIT_SCHEMA', title: 'Trait Schema 校验', status: 'PASSED' as const, detail: '拒绝缺字段' },
    { id: 'SM3_SELF', title: 'SM3 摘要自检', status: 'FAILED' as const, detail: '摘要不一致' },
  ],
  goldenLoop: [
    {
      step: 'A',
      name: '引用拒收 citation rejection',
      selfTest: '无引用、引用不存在、版本不适用均拒收',
      status: 'PASSED' as const,
      measurements: { ai_drafted_events: 2, uncited_ai_drafts: 0 },
    },
    {
      step: 'B',
      name: '幂等 idempotency',
      selfTest: '同键同载荷可重放，同键异载荷拒绝',
      status: 'PASSED' as const,
      measurements: { idempotency_keys: 5 },
    },
    {
      step: 'D',
      name: '人签事务 human signature transaction',
      selfTest: '签署仅限人工并绑定记录版本摘要',
      status: 'FAILED' as const,
      measurements: { signatures: 1, non_human_signatures: 1 },
    },
  ],
  goldenLoopNote: '技术黄金闭环不替代第五道真实数据验收门。',
  substitutesForCustomerAcceptance: false,
}

describe('Auto-OQ 报告面板', () => {
  it('switches summary and statuses but preserves all original report evidence and disclaimers', async () => {
    render(<AutoOqPanel pending={false} report={report} onRun={vi.fn()} />)
    expect(screen.getByText('通过 2')).toBeInTheDocument()
    await act(async () => { await i18n.changeLanguage('en') })
    expect(screen.getByRole('button', { name: 'Run Auto-OQ verification report' })).toBeInTheDocument()
    expect(screen.getByText('Passed 2')).toBeInTheDocument()
    expect(screen.getByText('Failed 1')).toBeInTheDocument()
    expect(screen.getByText('Golden loop passed 2 / 3')).toBeInTheDocument()
    expect(screen.getByRole('alert')).toHaveTextContent('Some technical golden-loop steps failed')
    for (const item of report.cases) {
      const row = screen.getByText(item.title).closest('li')!
      expect(within(row).getByText(item.status === 'PASSED' ? 'Passed' : 'Failed')).toBeInTheDocument()
      expect(within(row).getByText(item.detail)).toBeInTheDocument()
    }
    for (const step of report.goldenLoop) {
      expect(screen.getByText(step.name)).toBeInTheDocument()
      expect(screen.getByText(step.selfTest)).toBeInTheDocument()
    }
    expect(screen.getByText(report.disclaimer)).toBeInTheDocument()
    expect(screen.getByText(report.goldenLoopNote)).toBeInTheDocument()
    expect(screen.getByText('Report content, test evidence and disclaimers are shown in their original language.')).toBeInTheDocument()
  })

  it('点击运行并汇总通过与失败数量', async () => {
    const onRun = vi.fn()
    render(<AutoOqPanel pending={false} report={report} onRun={onRun} />)

    await userEvent.click(screen.getByRole('button', { name: '运行 Auto-OQ 验证报告' }))

    expect(onRun).toHaveBeenCalledTimes(1)
    expect(screen.getByText('通过 2')).toBeInTheDocument()
    expect(screen.getByText('失败 1')).toBeInTheDocument()
    expect(screen.getByText('G3 代理签署拦截')).toBeInTheDocument()
    expect(screen.getByText('SM3 摘要自检')).toBeInTheDocument()
  })

  it('始终展示非认证声明', () => {
    render(<AutoOqPanel pending={false} report={report} onRun={vi.fn()} />)

    expect(screen.getByText('Auto-OQ 是测试证据，不是认证结论')).toBeInTheDocument()
  })

  it('展示技术黄金闭环每一步及其证据边界', () => {
    render(<AutoOqPanel pending={false} report={report} onRun={vi.fn()} />)

    expect(screen.getByText('引用拒收 citation rejection')).toBeInTheDocument()
    expect(screen.getByText('幂等 idempotency')).toBeInTheDocument()
    expect(screen.getByText('人签事务 human signature transaction')).toBeInTheDocument()
    expect(screen.getByText('无引用、引用不存在、版本不适用均拒收')).toBeInTheDocument()
    expect(screen.getByText('闭环通过 2 / 3')).toBeInTheDocument()
    expect(screen.getByText('技术黄金闭环不替代第五道真实数据验收门。')).toBeInTheDocument()
  })

  it('闭环存在失败步骤时以告警呈现', () => {
    render(<AutoOqPanel pending={false} report={report} onRun={vi.fn()} />)

    expect(screen.getByRole('alert')).toHaveTextContent('技术黄金闭环存在失败步骤')
  })

  it('存在失败用例时以告警呈现', () => {
    render(<AutoOqPanel pending={false} report={report} onRun={vi.fn()} />)

    expect(screen.getByRole('alert')).toHaveTextContent('存在失败用例')
  })

  it('全部通过时不出现告警', () => {
    render(
      <AutoOqPanel
        pending={false}
        report={{
          ...report,
          cases: report.cases.slice(0, 2),
          goldenLoop: report.goldenLoop.filter((step) => step.status === 'PASSED'),
        }}
        onRun={vi.fn()}
      />,
    )

    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
  })

  it('运行中禁用按钮', () => {
    render(<AutoOqPanel pending report={null} onRun={vi.fn()} />)

    expect(screen.getByRole('button', { name: '运行 Auto-OQ 验证报告' })).toBeDisabled()
    expect(screen.getByText('尚未运行')).toBeInTheDocument()
  })
})
