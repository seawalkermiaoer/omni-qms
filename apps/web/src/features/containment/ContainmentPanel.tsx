import type { ContainmentAction } from '@/shared/types'

const statusLabels: Record<ContainmentAction['status'], string> = {
  PENDING: '待执行',
  ACKNOWLEDGED: '已接收，未核实',
  VERIFIED: '已核实',
  FAILED: '执行失败',
}

const actualStateLabels: Record<string, string> = {
  HELD: '源系统报告已冻结',
  NOT_HELD: '源系统报告未冻结',
  RELEASED: '源系统报告未冻结',
  UNKNOWN: '源系统状态未知',
}

export interface ContainmentPanelProps {
  action: ContainmentAction
}

export function ContainmentPanel({ action }: ContainmentPanelProps) {
  return (
    <section className="containment-panel" aria-labelledby={`containment-${action.id}`}>
      <h3 id={`containment-${action.id}`}>{action.instruction}</h3>
      <dl>
        <dt>状态</dt>
        <dd>{statusLabels[action.status]}</dd>
        <dt>命令</dt>
        <dd>{action.commandId}</dd>
        <dt>源系统</dt>
        <dd>{action.sourceSystem}</dd>
        <dt>实际状态</dt>
        <dd>
          {action.actualState === null
            ? '尚未回执'
            : (actualStateLabels[action.actualState] ?? action.actualState)}
        </dd>
        {action.verifiedAt !== null && (
          <>
            <dt>核实时间</dt>
            <dd>{action.verifiedAt}</dd>
          </>
        )}
      </dl>
      {action.evidence.length > 0 && (
        <ul className="containment-evidence">
          {action.evidence.map((item) => (
            <li key={item}>{item}</li>
          ))}
        </ul>
      )}
    </section>
  )
}
