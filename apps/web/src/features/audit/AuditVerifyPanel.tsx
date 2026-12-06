import { formatNumber, useTranslation } from '@/shared/i18n'
import type { AuditVerifyResult } from '@/shared/types'

export interface AuditVerifyPanelProps {
  pending: boolean
  result: AuditVerifyResult | null
  onVerify: () => void
}

export function AuditVerifyPanel({ pending, result, onVerify }: AuditVerifyPanelProps) {
  const { t } = useTranslation()
  return (
    <section className="audit-verify-panel">
      <h3>{t('audit.heading')}</h3>
      <button type="button" disabled={pending} onClick={onVerify}>
        {t('audit.verify')}
      </button>

      {result === null ? (
        <p>{t('audit.notVerified')}</p>
      ) : (
        <>
          {result.valid ? (
            <div className="audit-valid">
              <span>{t('audit.valid')}</span>
              <span>{t('audit.checked', { value: formatNumber(result.checkedRows) })}</span>
              {result.tipHash !== null && <code>{result.tipHash}</code>}
            </div>
          ) : (
            <div role="alert" className="audit-broken">
              {t('audit.broken', { sequence: result.brokenSeqId ?? t('audit.unknown') })}
              <span>{t('audit.checked', { value: formatNumber(result.checkedRows) })}</span>
              {result.tipHash !== null && <code>{result.tipHash}</code>}
            </div>
          )}
          <p>{t('audit.originalText')}</p>
          <p className="audit-limitation">{result.limitation}</p>
        </>
      )}
    </section>
  )
}
