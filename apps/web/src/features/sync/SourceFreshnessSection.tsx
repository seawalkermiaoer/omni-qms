import { useQuery } from '@tanstack/react-query'
import { formatDateTime, formatNumber, useTranslation } from '@/shared/i18n'
import type { QmsDataApi } from '@/shared/api/data'
import type { SourceFreshness } from '@/shared/types'

export interface SourceFreshnessSectionProps {
  api: QmsDataApi
}

export function SourceFreshnessSection({ api }: SourceFreshnessSectionProps) {
  const { t } = useTranslation()
  const freshnessQuery = useQuery({
    queryKey: ['source-freshness'],
    queryFn: () => api.listSourceFreshness(),
  })
  const items = freshnessQuery.data ?? []

  function limitLabel(item: SourceFreshness): string {
    const agreed = t('sync.seconds', { value: formatNumber(item.maxAgeSeconds) })
    return item.freshnessLimitAgreed ? agreed : t('sync.unagreedLimit', { value: agreed })
  }

  function escalationLabel(item: SourceFreshness): string {
    const escalation = item.escalation
    if (escalation === null) return t('sync.none')
    const reasons = escalation.reasons
      .map((reason) => t(`sync.reason.${reason.reason}`, { defaultValue: reason.reason }))
      .join(t('sync.listSeparator'))
    return t('sync.escalateTo', {
      businessOwner: escalation.businessOwner,
      interfaceOwner: escalation.interfaceOwner,
      reasons,
    })
  }

  return (
    <section className="source-freshness">
      <h2>{t('sync.heading')}</h2>

      {freshnessQuery.isPending && <p>{t('sync.loading')}</p>}
      {freshnessQuery.isError && <p role="alert">{t('sync.loadFailed')}</p>}
      {items.length === 0 && !freshnessQuery.isPending && !freshnessQuery.isError && (
        <p>{t('sync.empty')}</p>
      )}

      {items.length > 0 && (
        <div className="freshness-rows">
          <table>
            <thead>
              <tr>
                <th>{t('sync.sourceSystem')}</th>
                <th>{t('sync.status')}</th>
                <th>{t('sync.lastSync')}</th>
                <th>{t('sync.limit')}</th>
                <th>{t('sync.unreconciled')}</th>
                <th>{t('sync.risk')}</th>
                <th>{t('sync.owners')}</th>
                <th>{t('sync.escalation')}</th>
              </tr>
            </thead>
            <tbody>
              {items.map((item) => (
                <tr key={item.sourceSystem}>
                  <td>{item.sourceSystem}</td>
                  <td>{t(`sync.status.${item.status}`, { defaultValue: item.status })}</td>
                  <td>{item.lastIngestedAt === null ? t('sync.status.NEVER') : formatDateTime(item.lastIngestedAt)}</td>
                  <td>{limitLabel(item)}</td>
                  <td>{item.unreconciledRuns.length === 0 ? t('sync.none') : item.unreconciledRuns.join(t('sync.listSeparator'))}</td>
                  <td>{item.responsibility === null
                    ? t('sync.noResponsibility')
                    : t(`sync.risk.${item.responsibility.riskLevel}`, { defaultValue: item.responsibility.riskLevel })}</td>
                  <td>{item.responsibility === null ? '—' : `${item.responsibility.businessOwner} / ${item.responsibility.interfaceOwner}`}</td>
                  <td>{escalationLabel(item)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </section>
  )
}
