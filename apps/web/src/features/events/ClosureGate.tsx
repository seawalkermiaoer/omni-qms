import { useTranslation } from '@/shared/i18n'

export interface ClosureGateProps {
  blockers: string[]
  actionLabel: string
  disabled: boolean
  onConfirm: () => void
}

export function ClosureGate({ blockers, actionLabel, disabled, onConfirm }: ClosureGateProps) {
  const { t } = useTranslation()
  return (
    <section className="closure-gate">
      <h3>{t('events.closure.title')}</h3>
      {blockers.length > 0 ? (
        <ul className="closure-blockers">
          {blockers.map((blocker) => (
            <li key={blocker}>{blocker}</li>
          ))}
        </ul>
      ) : (
        <p>{t('events.closure.clear')}</p>
      )}
      <button type="button" disabled={disabled} onClick={onConfirm}>
        {actionLabel}
      </button>
    </section>
  )
}
