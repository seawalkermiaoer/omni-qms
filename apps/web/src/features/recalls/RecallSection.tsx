import { useRef, useState } from 'react'
import { formatNumber, translateError, useTranslation } from '@/shared/i18n'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { RecordDrawer } from '@/shared/components/RecordDrawer'
import { DraftActions } from '@/shared/components/DraftActions'
import { useDraftState } from '@/shared/lib/useDraftState'
import { RecallPanel } from '@/features/recalls/RecallPanel'
import type { QmsDataApi } from '@/shared/api/data'
import type { CreateRecallInput, RecallBalanceResult, RecallCase, RecallQuantitiesInput } from '@/shared/types'

export interface RecallSectionProps {
  api: QmsDataApi
}

const recallLevels = ['LEVEL_1', 'LEVEL_2', 'LEVEL_3']
const initialValues: CreateRecallInput = { recallLevel: 'LEVEL_2', scope: '', startedAt: '' }

function RecallCreateForm({ onSubmit, busy }: {
  onSubmit: (input: CreateRecallInput) => Promise<void>
  busy: boolean
}) {
  const { t } = useTranslation()
  const [values, setValues, draft] = useDraftState('recalls:create:new:v1', initialValues)
  const pending = useRef(false)
  const handleSubmit = async () => {
    if (busy || pending.current) return
    pending.current = true
    try {
      await onSubmit({
        recallLevel: values.recallLevel,
        scope: values.scope.trim(),
        startedAt: values.startedAt.trim(),
      })
      draft.clear()
    } catch {
      // The section renders the server error; retain the draft for retry.
    } finally {
      pending.current = false
    }
  }
  return (
    <div className="recall-create" data-draft-form>
      <fieldset disabled={busy}>
        <label htmlFor="recall-level">{t('recalls.level')}</label>
        <select id="recall-level" value={values.recallLevel}
          onChange={(event) => setValues((current) => ({ ...current, recallLevel: event.target.value }))}>
          {recallLevels.map((level) => (
            <option key={level} value={level}>{t(`recalls.level.${level}`, { defaultValue: level })}</option>
          ))}
        </select>
        <label htmlFor="recall-scope">{t('recalls.scope')}</label>
        <input id="recall-scope" type="text" value={values.scope}
          onChange={(event) => setValues((current) => ({ ...current, scope: event.target.value }))} />
        <label htmlFor="recall-started-at">{t('recalls.startedAt')}</label>
        <input id="recall-started-at" type="text" value={values.startedAt}
          onChange={(event) => setValues((current) => ({ ...current, startedAt: event.target.value }))} />
        <button type="button" disabled={busy} onClick={handleSubmit}>{t('recalls.create')}</button>
      </fieldset>
      <DraftActions draft={draft} busy={busy} />
    </div>
  )
}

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
  const [creating, setCreating] = useState(false)
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [balances, setBalances] = useState<Record<string, RecallBalanceResult>>({})
  const [error, setError] = useState<{ cause: unknown } | null>(null)

  const recallsQuery = useQuery({ queryKey: ['recalls'], queryFn: () => api.listRecalls() })
  const recalls = recallsQuery.data ?? []
  const activeRecall = recalls.find((item) => item.id === selectedId) ?? null
  const balance = selectedId === null ? null : balances[selectedId] ?? null

  const createMutation = useMutation({
    mutationFn: (input: CreateRecallInput) => api.createRecall(input),
    onSuccess: (created) => {
      setCreating(false)
      setError(null)
      // Keep the server-returned record available even before the list refresh completes.
      queryClient.setQueryData<RecallCase[]>(['recalls'], (current = []) => [
        ...current.filter((item) => item.id !== created.id), created,
      ])
      void queryClient.invalidateQueries({ queryKey: ['recalls'] })
    },
    onError: (cause) => setError({ cause }),
  })

  const quantitiesMutation = useMutation({
    mutationFn: (input: RecallQuantitiesInput) => api.submitRecallQuantities(input),
    onSuccess: (result, input) => {
      setBalances((current) => ({ ...current, [input.recallId]: result }))
      setError(null)
    },
    onError: (cause) => setError({ cause }),
  })

  const busy = createMutation.isPending || quantitiesMutation.isPending
  const closeDrawer = () => {
    if (busy) return
    setCreating(false)
    setSelectedId(null)
    setError(null)
  }

  return (
    <section className="recall-section">
      <div className="record-list-toolbar">
        <h2>{t('recalls.heading')}</h2>
        <button type="button" disabled={busy} onClick={() => {
          setSelectedId(null)
          setError(null)
          setCreating(true)
        }}>
          {t('records.add')}
        </button>
      </div>

      {recallsQuery.isError && <p role="alert">{errorMessage(recallsQuery.error)}</p>}
      <nav className="recall-list" aria-label={t('recalls.cases')} aria-busy={recallsQuery.isFetching}>
        {recallsQuery.isSuccess && recalls.length === 0 && <div className="record-list-empty"><p>{t('records.empty')}</p></div>}
        {recalls.map((item) => (
          <button
            type="button"
            key={item.id}
            disabled={busy}
            aria-current={item.id === selectedId}
            onClick={() => {
              setCreating(false)
              setSelectedId(item.id)
              setError(null)
            }}
          >
            {t(`recalls.level.${item.recallLevel}`, { defaultValue: item.recallLevel })} · {item.scope}
          </button>
        ))}
      </nav>

      <RecordDrawer open={creating} onClose={closeDrawer} title={t('records.add')} busy={busy}>
        {creating && <>
          {error !== null && <p role="alert">{errorMessage(error.cause)}</p>}
          <RecallCreateForm busy={createMutation.isPending} onSubmit={async (input) => {
            setError(null)
            await createMutation.mutateAsync(input)
          }} />
        </>}
      </RecordDrawer>

      <RecordDrawer open={activeRecall !== null} onClose={closeDrawer} title={t('records.edit')} busy={busy}>
        {activeRecall !== null && <>
          {error !== null && <p role="alert">{errorMessage(error.cause)}</p>}
          <RecallPanel key={activeRecall.id} recall={activeRecall} busy={quantitiesMutation.isPending}
            onSubmitQuantities={async (input) => {
              setError(null)
              await quantitiesMutation.mutateAsync(input)
            }} />
          {balance !== null && (
            <p className="recall-balance-result" role="status">
              {balance.balanced
                ? t('recalls.serverBalanced')
                : t('recalls.serverDifference', { value: formatNumber(balance.difference) })}
              {balance.explanationsCount > 0 && t('recalls.explanationsCount', { value: formatNumber(balance.explanationsCount) })}
            </p>
          )}
        </>}
      </RecordDrawer>
    </section>
  )
}
