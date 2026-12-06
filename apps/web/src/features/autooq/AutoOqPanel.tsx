import { formatNumber, useTranslation } from '@/shared/i18n'
import type { AutoOqReport } from '@/shared/types'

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
    <section className="auto-oq-panel">
      <h3>{t('autooq.heading')}</h3>
      <button type="button" disabled={pending} onClick={onRun}>
        {t('autooq.run')}
      </button>

      {report === null ? (
        <p>{t('autooq.notRun')}</p>
      ) : (
        <>
          <p>{t('autooq.originalText')}</p>
          {(failed > 0 || goldenFailed > 0) && (
            <div role="alert">
              {failed > 0 && <p>{t('autooq.failedCases')}</p>}
              {goldenFailed > 0 && <p>{t('autooq.failedSteps')}</p>}
            </div>
          )}
          <p>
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
            <>
              <h4>{t('autooq.goldenLoop')}</h4>
              <p>{t('autooq.goldenPassed', { passed: formatNumber(goldenPassed), total: formatNumber(report.goldenLoop.length) })}</p>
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
              <p className="auto-oq-golden-note">{report.goldenLoopNote}</p>
            </>
          )}

          <p className="auto-oq-disclaimer">{report.disclaimer}</p>
        </>
      )}
    </section>
  )
}
