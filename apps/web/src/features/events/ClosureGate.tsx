import { ShieldAlert, ShieldCheck } from 'lucide-react'
import { useTranslation } from '@/shared/i18n'
import { Button } from '@/components/ui/button'

export interface ClosureGateProps {
  blockers: string[]
  actionLabel: string
  disabled: boolean
  onConfirm: () => void
}

export function ClosureGate({ blockers, actionLabel, disabled, onConfirm }: ClosureGateProps) {
  const { t } = useTranslation()
  return (
    <section className="closure-gate flex flex-col gap-3">
      <h3 className="m-0 flex items-center gap-1.5 text-xs font-semibold">
        {blockers.length > 0 ? (
          <ShieldAlert aria-hidden="true" className="h-3.5 w-3.5 text-[var(--blocked)]" />
        ) : (
          <ShieldCheck aria-hidden="true" className="h-3.5 w-3.5 text-[var(--verified)]" />
        )}
        {t('events.closure.title')}
      </h3>
      {blockers.length > 0 ? (
        <ul className="closure-blockers !m-0">
          {blockers.map((blocker) => (
            <li key={blocker}>{blocker}</li>
          ))}
        </ul>
      ) : (
        <p className="m-0 text-xs text-[var(--verified)]">{t('events.closure.clear')}</p>
      )}
      <div className="flex justify-end pt-1">
        <Button type="button" size="sm" disabled={disabled} onClick={onConfirm}>
          {actionLabel}
        </Button>
      </div>
    </section>
  )
}
