import { Play } from 'lucide-react'
import { formatNumber, useTranslation } from '@/shared/i18n'
import type { AutoOqReport } from '@/shared/types'
import { Button } from '@/components/ui/button'

export interface AutoOqPanelProps {
  pending: boolean
  report: AutoOqReport | null
  onRun: () => void
}

export function AutoOqPanel({ pending, report, onRun }: AutoOqPanelProps) {
  const { t } = useTranslation()
  const passed = report?.cases.filter((item) => item.status === 'PASSED').length ?? 0
  const failed = report?.cases.filter((item) => item.status === 'FAILED').length ?? 0
  const goldenPassed = report?.goldenLoop.filter((item) => item.status === 'PASSED').length ?? 0
  const goldenFailed = report?.goldenLoop.filter((item) => item.status === 'FAILED').length ?? 0

  return (
    <section className="auto-oq-panel flex flex-col gap-4">
      <div className="flex flex-wrap items-center justify-between gap-3 border-b border-[var(--rule)] pb-3">
        <h3 className="m-0 text-sm font-semibold text-[var(--ink)]">{t('autooq.heading')}</h3>
        <Button type="button" size="sm" disabled={pending} onClick={onRun}>
          <Play aria-hidden="true" className="h-3.5 w-3.5" />
          {t('autooq.run')}
        </Button>
      </div>

      {report === null ? (
        <p className="m-0 rounded-lg border border-dashed border-[var(--rule)] bg-[var(--surface-subtle)] px-4 py-6 text-center text-xs text-[var(--muted)]">
          {t('autooq.notRun')}
        </p>
      ) : (
        <div className="flex flex-col gap-3">
          <p className="m-0 text-xs text-[var(--muted)]">{t('autooq.originalText')}</p>
          {(failed > 0 || goldenFailed > 0) && (
            <div role="alert">
              {failed > 0 && <p>{t('autooq.failedCases')}</p>}
              {goldenFailed > 0 && <p>{t('autooq.failedSteps')}</p>}
            </div>
          )}
          <p className="m-0 flex flex-wrap gap-3 text-xs font-medium">
            <span>{t('autooq.passed', { value: formatNumber(passed) })}</span>
            <span>{t('autooq.failed', { value: formatNumber(failed) })}</span>
          </p>
          <ul className="auto-oq-cases">
            {report.cases.map((item) => (
              <li key={item.id}>
                <span>{item.title}</span>
                <span>{t(`autooq.status.${item.status}`, { defaultValue: item.status })}</span>
                <span>{item.detail}</span>
              </li>
            ))}
          </ul>

          {report.goldenLoop.length > 0 && (
            <div className="flex flex-col gap-2">
              <h4 className="m-0 text-xs font-semibold text-[var(--slate)]">{t('autooq.goldenLoop')}</h4>
              <p className="m-0 text-xs text-[var(--muted)]">
                {t('autooq.goldenPassed', { passed: formatNumber(goldenPassed), total: formatNumber(report.goldenLoop.length) })}
              </p>
              <ul className="auto-oq-golden-loop">
                {report.goldenLoop.map((step) => (
                  <li key={step.step}>
                    <span>{step.step}</span>
                    <span>{step.name}</span>
                    <span>{t(`autooq.status.${step.status}`, { defaultValue: step.status })}</span>
                    <span>{step.selfTest}</span>
                  </li>
                ))}
              </ul>
            </div>
          )}
          {report.goldenLoopNote && <p className="auto-oq-golden-note">{report.goldenLoopNote}</p>}
          <p className="auto-oq-disclaimer">{report.disclaimer}</p>
        </div>
      )}
    </section>
  )
}
