import { describe, expect, it } from 'vitest'
import { act, render, screen } from '@testing-library/react'
import { formatDateTime, i18n } from '@/shared/i18n'
import { ContainmentPanel } from '@/features/containment/ContainmentPanel'
import type { ContainmentAction } from '@/shared/types'

const base: ContainmentAction = {
  id: 'ca-1',
  actionType: 'LOT_HOLD',
  instruction: '冻结 LOT-2026-0001',
  status: 'PENDING',
  commandId: 'CMD-001',
  sourceSystem: 'WMS',
  actualState: null,
  verificationKind: null,
  escalation: null,
  evidence: [],
  verifiedAt: null,
}

describe('围堵动作展示', () => {
  it('switches state and date labels but preserves source evidence and instructions', async () => {
    const verifiedAt = '2026-12-05T02:00:00Z'
    render(<ContainmentPanel action={{
      ...base, status: 'VERIFIED', actualState: 'HELD', verificationKind: 'MANUAL_FALLBACK',
      evidence: ['现场封条照片 #12'], verifiedAt, escalation: 'OWNER',
    }} />)
    expect(screen.getByText('现场兜底核实已冻结')).toBeInTheDocument()
    await act(async () => { await i18n.changeLanguage('en') })
    expect(screen.getByText('Verified')).toBeInTheDocument()
    expect(screen.getByText('On-site fallback verified held')).toBeInTheDocument()
    expect(screen.queryByText('Source system reports held')).not.toBeInTheDocument()
    expect(screen.getByText('Verification overdue, escalated to owner')).toBeInTheDocument()
    expect(screen.getByText(formatDateTime(verifiedAt))).toBeInTheDocument()
    expect(screen.getByText('现场封条照片 #12')).toBeInTheDocument()
    expect(screen.getByRole('heading', { name: base.instruction })).toBeInTheDocument()
  })

  it('keeps unknown source states verbatim in English', async () => {
    await i18n.changeLanguage('en')
    render(<ContainmentPanel action={{ ...base, actualState: 'SOURCE_CUSTOM_STATE', escalation: 'NONE' }} />)
    expect(screen.getByText('SOURCE_CUSTOM_STATE')).toBeInTheDocument()
    expect(screen.queryByText('Overdue escalation')).not.toBeInTheDocument()
  })

  it('未回执时明确标注尚未核实，且不提供人工核实入口', () => {
    render(<ContainmentPanel action={base} />)

    expect(screen.getByText('待执行')).toBeInTheDocument()
    expect(screen.getByText('尚未回执')).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: '核实实际状态' })).not.toBeInTheDocument()
    expect(screen.queryByText('已隔离')).not.toBeInTheDocument()
  })

  it('源系统仅接收时不得表述为已冻结', () => {
    render(<ContainmentPanel action={{ ...base, status: 'ACKNOWLEDGED' }} />)

    expect(screen.getByText('已接收，未核实')).toBeInTheDocument()
    expect(screen.queryByText('已隔离')).not.toBeInTheDocument()
  })

  it('核实后展示源系统实际状态与证据', () => {
    render(
      <ContainmentPanel
        action={{
          ...base,
          status: 'VERIFIED',
          actualState: 'HELD',
          evidence: ['WMS 库存冻结回执 #8821'],
          verifiedAt: '2026-12-05T02:00:00Z',
        }}
      />,
    )

    expect(screen.getByText('已核实')).toBeInTheDocument()
    expect(screen.getByText('源系统报告已冻结')).toBeInTheDocument()
    expect(screen.getByText('WMS 库存冻结回执 #8821')).toBeInTheDocument()
  })

  it('执行失败时展示失败状态', () => {
    render(<ContainmentPanel action={{ ...base, status: 'FAILED', actualState: 'NOT_HELD' }} />)

    expect(screen.getByText('执行失败')).toBeInTheDocument()
    expect(screen.getByText('源系统报告未冻结')).toBeInTheDocument()
  })

  it('现场兜底核实时不得表述为源系统回执', () => {
    render(
      <ContainmentPanel
        action={{
          ...base,
          status: 'VERIFIED',
          actualState: 'HELD',
          verificationKind: 'MANUAL_FALLBACK',
          evidence: ['现场封条照片 #12'],
          verifiedAt: '2026-12-05T02:00:00Z',
        }}
      />,
    )

    expect(screen.getByText('现场兜底核实已冻结')).toBeInTheDocument()
    expect(screen.queryByText('源系统报告已冻结')).not.toBeInTheDocument()
  })

  it('超时未核实必须显示升级对象，未超时不得显示升级', () => {
    const { rerender } = render(<ContainmentPanel action={{ ...base, escalation: 'DIRECTOR' }} />)

    expect(screen.getByText('超时未执行，已升级至质量总监')).toBeInTheDocument()

    rerender(<ContainmentPanel action={{ ...base, escalation: 'OWNER' }} />)
    expect(screen.getByText('超时未核实，已升级至责任人')).toBeInTheDocument()

    rerender(<ContainmentPanel action={{ ...base, escalation: 'NONE' }} />)
    expect(screen.queryByText('超时未执行，已升级至质量总监')).not.toBeInTheDocument()
    expect(screen.queryByText('超时未核实，已升级至责任人')).not.toBeInTheDocument()
  })
})
