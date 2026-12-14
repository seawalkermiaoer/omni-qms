import { ShieldCheck } from 'lucide-react'
import { formatNumber, useTranslation } from '@/shared/i18n'
import type { AuditVerifyResult } from '@/shared/types'
import { Button } from '@/components/ui/button'

export interface AuditVerifyPanelProps {
  pending: boolean
  result: AuditVerifyResult | null
  onVerify: () => void
}

export function AuditVerifyPanel({ pending, result, onVerify }: AuditVerifyPanelProps) {
  const { t } = useTranslation()
  return (
    <section className="audit-verify-panel flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-3 border-b border-[var(--rule)] pb-3">
        <h3 className="m-0 text-sm font-semibold text-[var(--ink)]">{t('audit.heading')}</h3>
        <Button type="button" size="sm" disabled={pending} onClick={onVerify}>
          <ShieldCheck aria-hidden="true" className="h-3.5 w-3.5" />
          {t('audit.verify')}
        </Button>
      </div>

      {result === null ? (
        <p className="m-0 rounded-lg border border-dashed border-[var(--rule)] bg-[var(--surface-subtle)] px-4 py-6 text-center text-xs text-[var(--muted)]">
          {t('audit.notVerified')}
        </p>
      ) : (
        <div className="flex flex-col gap-3">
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
          <p className="m-0 text-xs text-[var(--muted)]">{t('audit.originalText')}</p>
          <p className="audit-limitation m-0">{result.limitation}</p>
        </div>
      )}
    </section>
  )
}
