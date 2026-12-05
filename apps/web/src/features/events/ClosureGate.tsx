export interface ClosureGateProps {
  blockers: string[]
  actionLabel: string
  disabled: boolean
  onConfirm: () => void
}

export function ClosureGate({ blockers, actionLabel, disabled, onConfirm }: ClosureGateProps) {
  return (
    <section className="closure-gate">
      <h3>关闭闸门</h3>
      {blockers.length > 0 ? (
        <ul className="closure-blockers">
          {blockers.map((blocker) => (
            <li key={blocker}>{blocker}</li>
          ))}
        </ul>
      ) : (
        <p>无阻断项</p>
      )}
      <button type="button" disabled={disabled} onClick={onConfirm}>
        {actionLabel}
      </button>
    </section>
  )
}
