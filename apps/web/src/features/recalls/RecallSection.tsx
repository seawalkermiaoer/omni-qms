import { useRef, useState } from 'react'
import { ChevronRight, Inbox, Plus } from 'lucide-react'
import { formatNumber, translateError, useTranslation } from '@/shared/i18n'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { RecordDrawer } from '@/shared/components/RecordDrawer'
import { DraftActions } from '@/shared/components/DraftActions'
import { useDraftState } from '@/shared/lib/useDraftState'
import { RecallPanel } from '@/features/recalls/RecallPanel'
import type { QmsDataApi } from '@/shared/api/data'
import type { CreateRecallInput, RecallBalanceResult, RecallCase, RecallQuantitiesInput } from '@/shared/types'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { CustomSelect } from '@/components/ui/custom-select'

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
    <div className="recall-create flex flex-col gap-4" data-draft-form>
      <fieldset disabled={busy} className="grid gap-3">
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div className="flex flex-col gap-1.5">
            <label htmlFor="recall-level" className="!m-0">{t('recalls.level')}</label>
            <CustomSelect
              id="recall-level"
              disabled={busy}
              value={values.recallLevel}
              onChange={(next) => setValues((current) => ({ ...current, recallLevel: next }))}
              options={recallLevels.map((level) => ({
                value: level,
                label: t(`recalls.level.${level}`, { defaultValue: level }),
              }))}
            />
          </div>
          <div className="flex flex-col gap-1.5">
            <label htmlFor="recall-started-at" className="!m-0">{t('recalls.startedAt')}</label>
            <input id="recall-started-at" type="text" className="ui-compact-input" value={values.startedAt}
              onChange={(event) => setValues((current) => ({ ...current, startedAt: event.target.value }))} />
          </div>
        </div>
        <div className="flex flex-col gap-1.5">
          <label htmlFor="recall-scope" className="!m-0">{t('recalls.scope')}</label>
          <input id="recall-scope" type="text" className="ui-compact-input" value={values.scope}
            onChange={(event) => setValues((current) => ({ ...current, scope: event.target.value }))} />
        </div>
      </fieldset>
      <div className="record-form-actions">
        <DraftActions draft={draft} busy={busy} />
        <Button type="button" size="sm" disabled={busy} onClick={handleSubmit}>{t('recalls.create')}</Button>
      </div>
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
        <div className="record-list-tools">
          {recallsQuery.isSuccess && <span className="record-list-count">{t('records.count', { count: recalls.length })}</span>}
          <Button type="button" size="sm" disabled={busy} onClick={() => {
            setSelectedId(null)
            setError(null)
            setCreating(true)
          }}>
            <Plus aria-hidden="true" className="h-3.5 w-3.5" />
            {t('records.add')}
          </Button>
        </div>
      </div>

      {recallsQuery.isError && <p role="alert">{errorMessage(recallsQuery.error)}</p>}
      <nav className="recall-list" aria-label={t('recalls.cases')} aria-busy={recallsQuery.isFetching}>
        {recallsQuery.isSuccess && recalls.length === 0 && (
          <div className="record-list-empty">
            <Inbox aria-hidden="true" className="h-7 w-7 text-[var(--subtle)]" />
            <p>{t('records.empty')}</p>
          </div>
        )}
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
            <span className="record-row-title">
              {t(`recalls.level.${item.recallLevel}`, { defaultValue: item.recallLevel })} · {item.scope}
            </span>
            <span className="record-row-end" aria-hidden="true">
              <Badge variant={item.recallLevel === 'LEVEL_1' ? 'destructive' : 'warning'}>
                {t(`recalls.level.${item.recallLevel}`, { defaultValue: item.recallLevel })}
              </Badge>
              <ChevronRight aria-hidden="true" className="record-row-chevron h-4 w-4" />
            </span>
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
            <p className="recall-balance-result rounded-lg border border-[var(--verified-border)] bg-[var(--verified-tint)] px-3 py-2 text-xs font-medium text-[var(--verified)]" role="status">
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
