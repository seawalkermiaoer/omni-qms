import { ShieldAlert, ShieldCheck } from 'lucide-react'
import { formatDateTime, useTranslation } from '@/shared/i18n'
import type { ContainmentAction } from '@/shared/types'
import { Badge } from '@/components/ui/badge'

export interface ContainmentPanelProps {
  action: ContainmentAction
}

function containmentVariant(status: ContainmentAction['status']): 'success' | 'warning' | 'destructive' | 'info' | 'default' {
  switch (status) {
    case 'VERIFIED':
      return 'success'
    case 'PENDING':
      return 'warning'
    case 'FAILED':
      return 'destructive'
    case 'ACKNOWLEDGED':
      return 'info'
    default:
      return 'default'
  }
}

export function ContainmentPanel({ action }: ContainmentPanelProps) {
  const { t } = useTranslation()
  const isVerified = action.status === 'VERIFIED'
  return (
    <section
      className="containment-panel flex flex-col gap-3 !p-3.5 !mb-3"
      aria-labelledby={`containment-${action.id}`}
    >
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 id={`containment-${action.id}`} className="m-0 flex items-center gap-1.5 text-[13px] font-semibold text-[var(--ink)]">
          {isVerified ? (
            <ShieldCheck aria-hidden="true" className="h-3.5 w-3.5 text-[var(--verified)]" />
          ) : (
            <ShieldAlert aria-hidden="true" className="h-3.5 w-3.5 text-[var(--warning)]" />
          )}
          {action.instruction}
        </h3>
      </div>

      <dl className="m-0 grid grid-cols-1 gap-2 sm:grid-cols-2">
        <div className="rounded-md border border-[var(--rule)] bg-[var(--surface-subtle)] px-2.5 py-1.5">
          <dt className="mb-0.5 text-[11px] font-semibold text-[var(--subtle)]">{t('containment.status')}</dt>
          <dd className="m-0">
            <Badge variant={containmentVariant(action.status)}>
              {t(`containment.status.${action.status}`)}
            </Badge>
          </dd>
        </div>
        <div className="rounded-md border border-[var(--rule)] bg-[var(--surface-subtle)] px-2.5 py-1.5">
          <dt className="text-[11px] font-semibold text-[var(--subtle)]">{t('containment.command')}</dt>
          <dd className="m-0 font-mono text-xs text-[var(--ink)]">{action.commandId}</dd>
        </div>
        <div className="rounded-md border border-[var(--rule)] bg-[var(--surface-subtle)] px-2.5 py-1.5">
          <dt className="text-[11px] font-semibold text-[var(--subtle)]">{t('containment.sourceSystem')}</dt>
          <dd className="m-0 font-mono text-xs text-[var(--ink)]">{action.sourceSystem}</dd>
        </div>
        <div className="rounded-md border border-[var(--rule)] bg-[var(--surface-subtle)] px-2.5 py-1.5">
          <dt className="text-[11px] font-semibold text-[var(--subtle)]">{t('containment.actualState')}</dt>
          <dd className="m-0 text-xs font-medium text-[var(--ink)]">
            {action.actualState === null
              ? t('containment.noReceipt')
              : t(`containment.${action.verificationKind === 'MANUAL_FALLBACK' ? 'fallbackState' : 'actualState'}.${action.actualState}`, {
                  defaultValue: action.actualState,
                })}
          </dd>
        </div>
        {action.verifiedAt !== null && (
          <div className="rounded-md border border-[var(--rule)] bg-[var(--surface-subtle)] px-2.5 py-1.5">
            <dt className="text-[11px] font-semibold text-[var(--subtle)]">{t('containment.verifiedAt')}</dt>
            <dd className="m-0 font-mono text-xs tabular-nums text-[var(--ink)]">{formatDateTime(action.verifiedAt)}</dd>
          </div>
        )}
        {(action.escalation === 'OWNER' || action.escalation === 'DIRECTOR') && (
          <div className="rounded-md border border-[var(--danger-border)] bg-[var(--danger-tint)] px-2.5 py-1.5">
            <dt className="text-[11px] font-semibold text-[var(--blocked)]">{t('containment.escalation')}</dt>
            <dd className="m-0 text-xs font-semibold text-[var(--blocked)]">{t(`containment.escalation.${action.escalation}`)}</dd>
          </div>
        )}
      </dl>

      {action.evidence.length > 0 && (
        <ul className="containment-evidence m-0 flex flex-wrap gap-1.5 p-0 list-none">
          {action.evidence.map((item) => (
            <li
              key={item}
              className="rounded-md border border-[var(--rule)] bg-[var(--surface-subtle)] px-2 py-0.5 font-mono text-[11px] text-[var(--slate)]"
            >
              {item}
            </li>
          ))}
        </ul>
      )}
    </section>
  )
}
