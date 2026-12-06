import { useState } from 'react'
import { formatNumber, translateError, useTranslation } from '@/shared/i18n'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { RecallPanel } from '@/features/recalls/RecallPanel'
import type { QmsDataApi } from '@/shared/api/data'
import type { CreateRecallInput, RecallBalanceResult, RecallQuantitiesInput } from '@/shared/types'

export interface RecallSectionProps {
  api: QmsDataApi
}

const recallLevels = ['LEVEL_1', 'LEVEL_2', 'LEVEL_3']

export function RecallSection({ api }: RecallSectionProps) {
  const { t, i18n } = useTranslation()

  function errorMessage(cause: unknown): string {
    const code = cause instanceof Error
      ? ('code' in cause && typeof cause.code === 'string' ? cause.code : cause.message)
      : ''
    const key = `recalls.errors.${code}`
    const detail = translateError(cause, 'recalls.operationFailed')
    return i18n.exists(key) ? `${t(key)} — ${detail}` : detail
  }

  const queryClient = useQueryClient()
  const [recallLevel, setRecallLevel] = useState('LEVEL_2')
  const [scope, setScope] = useState('')
  const [startedAt, setStartedAt] = useState('')
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [balance, setBalance] = useState<RecallBalanceResult | null>(null)
  const [error, setError] = useState<{ cause: unknown } | null>(null)

  const recallsQuery = useQuery({ queryKey: ['recalls'], queryFn: () => api.listRecalls() })
  const recalls = recallsQuery.data ?? []
  const activeId = selectedId ?? recalls[0]?.id ?? null
  const activeRecall = recalls.find((item) => item.id === activeId) ?? null

  const createMutation = useMutation({
    mutationFn: (input: CreateRecallInput) => api.createRecall(input),
    onSuccess: async (created) => {
      setSelectedId(created.id)
      setBalance(null)
      setError(null)
      await queryClient.invalidateQueries({ queryKey: ['recalls'] })
    },
    onError: (cause) => setError({ cause }),
  })

  const quantitiesMutation = useMutation({
    mutationFn: (input: RecallQuantitiesInput) => api.submitRecallQuantities(input),
    onSuccess: (result) => {
      setBalance(result)
      setError(null)
    },
    onError: (cause) => setError({ cause }),
  })

  return (
    <section className="recall-section">
      <h2>{t('recalls.heading')}</h2>

      {error !== null && <p role="alert">{errorMessage(error.cause)}</p>}

      <div className="recall-create">
        <label htmlFor="recall-level">{t('recalls.level')}</label>
        <select
          id="recall-level"
          value={recallLevel}
          onChange={(event) => setRecallLevel(event.target.value)}
        >
          {recallLevels.map((level) => (
            <option key={level} value={level}>
              {t(`recalls.level.${level}`, { defaultValue: level })}
            </option>
          ))}
        </select>

        <label htmlFor="recall-scope">{t('recalls.scope')}</label>
        <input
          id="recall-scope"
          type="text"
          value={scope}
          onChange={(event) => setScope(event.target.value)}
        />

        <label htmlFor="recall-started-at">{t('recalls.startedAt')}</label>
        <input
          id="recall-started-at"
          type="text"
          value={startedAt}
          onChange={(event) => setStartedAt(event.target.value)}
        />

        <button
          type="button"
          onClick={() => {
            setError(null)
            createMutation.mutate({
              recallLevel,
              scope: scope.trim(),
              startedAt: startedAt.trim(),
            })
          }}
        >
          {t('recalls.create')}
        </button>
      </div>

      <nav className="recall-list" aria-label={t('recalls.cases')}>
        {recalls.map((item) => (
          <button
            type="button"
            key={item.id}
            aria-current={item.id === activeId}
            onClick={() => {
              setSelectedId(item.id)
              setBalance(null)
            }}
          >
            {t(`recalls.level.${item.recallLevel}`, { defaultValue: item.recallLevel })} · {item.scope}
          </button>
        ))}
      </nav>

      {activeRecall !== null && (
        <RecallPanel
          recall={activeRecall}
          onSubmitQuantities={(input) => {
            setError(null)
            quantitiesMutation.mutate(input)
          }}
        />
      )}

      {balance !== null && (
        <p className="recall-balance-result">
          {balance.balanced
            ? t('recalls.serverBalanced')
            : t('recalls.serverDifference', { value: formatNumber(balance.difference) })}
          {balance.explanationsCount > 0 && t('recalls.explanationsCount', { value: formatNumber(balance.explanationsCount) })}
        </p>
      )}
    </section>
  )
}
