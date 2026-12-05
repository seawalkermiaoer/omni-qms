import { describe, expect, it } from 'vitest'
import { render, screen } from '@testing-library/react'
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
  evidence: [],
  verifiedAt: null,
}

describe('围堵动作展示', () => {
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
})
