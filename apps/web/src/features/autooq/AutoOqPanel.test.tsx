import { describe, expect, it, vi } from 'vitest'
import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { AutoOqPanel } from '@/features/autooq/AutoOqPanel'

const report = {
  disclaimer: 'Auto-OQ 是测试证据，不是认证结论',
  cases: [
    { id: 'G3_BLOCK', title: 'G3 代理签署拦截', status: 'PASSED' as const, detail: '返回 403' },
    { id: 'TRAIT_SCHEMA', title: 'Trait Schema 校验', status: 'PASSED' as const, detail: '拒绝缺字段' },
    { id: 'SM3_SELF', title: 'SM3 摘要自检', status: 'FAILED' as const, detail: '摘要不一致' },
  ],
}

describe('Auto-OQ 报告面板', () => {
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

  it('存在失败用例时以告警呈现', () => {
    render(<AutoOqPanel pending={false} report={report} onRun={vi.fn()} />)

    expect(screen.getByRole('alert')).toHaveTextContent('存在失败用例')
  })

  it('全部通过时不出现告警', () => {
    render(
      <AutoOqPanel
        pending={false}
        report={{ ...report, cases: report.cases.slice(0, 2) }}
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
