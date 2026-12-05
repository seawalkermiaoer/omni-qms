import { describe, expect, it, vi } from 'vitest'
import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { AuditVerifyPanel } from '@/features/audit/AuditVerifyPanel'

describe('审计哈希链验真面板', () => {
  it('点击后触发验真并展示完整链结果与局限说明', async () => {
    const onVerify = vi.fn()
    render(
      <AuditVerifyPanel
        pending={false}
        result={{
          valid: true,
          checkedRows: 42,
          brokenSeqId: null,
          tipHash: 'a1b2c3',
          limitation: '仅能发现未同步的篡改，需外部锚点',
        }}
        onVerify={onVerify}
      />,
    )

    await userEvent.click(screen.getByRole('button', { name: 'SM3 哈希链一键验真' }))

    expect(onVerify).toHaveBeenCalledTimes(1)
    expect(screen.getByText('哈希链完整')).toBeInTheDocument()
    expect(screen.getByText('已校验 42 条')).toBeInTheDocument()
    expect(screen.getByText('a1b2c3')).toBeInTheDocument()
    expect(screen.getByText('仅能发现未同步的篡改，需外部锚点')).toBeInTheDocument()
  })

  it('检出篡改时标出断裂位置', () => {
    render(
      <AuditVerifyPanel
        pending={false}
        result={{
          valid: false,
          checkedRows: 42,
          brokenSeqId: 17,
          tipHash: null,
          limitation: '仅能发现未同步的篡改，需外部锚点',
        }}
        onVerify={vi.fn()}
      />,
    )

    expect(screen.getByRole('alert')).toHaveTextContent('检测到篡改')
    expect(screen.getByRole('alert')).toHaveTextContent('17')
  })

  it('尚未验真时不展示结论', () => {
    render(<AuditVerifyPanel pending={false} result={null} onVerify={vi.fn()} />)

    expect(screen.getByText('尚未验真')).toBeInTheDocument()
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
  })
})
