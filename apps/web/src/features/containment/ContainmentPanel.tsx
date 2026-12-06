import { formatDateTime, useTranslation } from '@/shared/i18n'
import type { ContainmentAction } from '@/shared/types'

export interface ContainmentPanelProps {
  action: ContainmentAction
}

export function ContainmentPanel({ action }: ContainmentPanelProps) {
  const { t } = useTranslation()
  return (
    <section className="containment-panel" aria-labelledby={`containment-${action.id}`}>
      <h3 id={`containment-${action.id}`}>{action.instruction}</h3>
      <dl>
        <dt>{t('containment.status')}</dt>
        <dd>{t(`containment.status.${action.status}`)}</dd>
        <dt>{t('containment.command')}</dt>
        <dd>{action.commandId}</dd>
        <dt>{t('containment.sourceSystem')}</dt>
        <dd>{action.sourceSystem}</dd>
        <dt>{t('containment.actualState')}</dt>
        <dd>
          {action.actualState === null
            ? t('containment.noReceipt')
            : t(`containment.${action.verificationKind === 'MANUAL_FALLBACK' ? 'fallbackState' : 'actualState'}.${action.actualState}`, {
                defaultValue: action.actualState,
              })}
        </dd>
        {action.verifiedAt !== null && (
          <>
            <dt>{t('containment.verifiedAt')}</dt>
            <dd>{formatDateTime(action.verifiedAt)}</dd>
          </>
        )}
        {(action.escalation === 'OWNER' || action.escalation === 'DIRECTOR') && (
          <>
            <dt>{t('containment.escalation')}</dt>
            <dd>{t(`containment.escalation.${action.escalation}`)}</dd>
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
