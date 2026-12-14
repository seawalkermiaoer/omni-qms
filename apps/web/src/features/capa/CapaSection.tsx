import { useState } from 'react'
import { Plus } from 'lucide-react'
import { translateError, useTranslation } from '@/shared/i18n'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { RecordDrawer } from '@/shared/components/RecordDrawer'
import { CapaPanel } from '@/features/capa/CapaPanel'
import { CapaPlanForm } from '@/features/capa/CapaPlanForm'
import { Button } from '@/components/ui/button'
import type { QmsDataApi } from '@/shared/api/data'
import type { Capa, CapaPlanInput, EffectivenessInput, EffectivenessResult } from '@/shared/types'

export interface CapaSectionProps {
  api: QmsDataApi
  eventId: string | null
}

export function CapaSection({ api, eventId }: CapaSectionProps) {
  const { t, i18n } = useTranslation()

  function errorMessage(cause: unknown): string {
    const code = cause instanceof Error
      ? ('code' in cause && typeof cause.code === 'string' ? cause.code : cause.message)
      : ''
    const key = `capa.errors.${code}`
    const detail = translateError(cause, 'capa.operationFailed')
    return i18n.exists(key) ? `${t(key)} — ${detail}` : detail
  }

  const queryClient = useQueryClient()
  const capasQuery = useQuery({ queryKey: ['capas', eventId], queryFn: () => api.listCapas(eventId) })
  const records = capasQuery.data ?? []
  const [creating, setCreating] = useState(false)
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [results, setResults] = useState<Record<string, EffectivenessResult>>({})
  const [error, setError] = useState<{ cause: unknown } | null>(null)
  const activeCapa = records.find((item) => item.id === selectedId) ?? null

  const createMutation = useMutation({
    mutationFn: (input: CapaPlanInput) => api.createCapa(input),
    onSuccess: (created) => {
      queryClient.setQueryData<Capa[]>(['capas', eventId], (current = []) => [
        ...current.filter((item) => item.id !== created.id), created,
      ])
      void queryClient.invalidateQueries({ queryKey: ['capas'] })
      setCreating(false)
      setError(null)
    },
    onError: (cause) => setError({ cause }),
  })

  const effectivenessMutation = useMutation({
    mutationFn: (input: EffectivenessInput) => api.submitCapaEffectiveness(input),
    onSuccess: (submitted, input) => {
      setResults((current) => ({ ...current, [input.capaId]: submitted }))
      setError(null)
    },
    onError: (cause) => setError({ cause }),
  })

  const busy = createMutation.isPending || effectivenessMutation.isPending
  const closeDrawer = () => {
    if (busy) return
    setCreating(false)
    setSelectedId(null)
    setError(null)
  }

  return (
    <section className="capa-section precision-panel">
      <div className="record-list-toolbar">
        <h2>{t('capa.heading')}</h2>
        <div className="record-list-tools">
          {capasQuery.isSuccess && <span className="record-list-count">{t('records.count', { count: records.length })}</span>}
          <Button type="button" variant="outline" size="sm" disabled={busy} onClick={() => {
            setSelectedId(null)
            setError(null)
            setCreating(true)
          }}>
            <Plus aria-hidden="true" className="h-3.5 w-3.5" />
            {t('records.add')}
          </Button>
        </div>
      </div>
      {capasQuery.isPending && <p role="status" className="precision-panel-body">{t('records.loading')}</p>}
      {capasQuery.isError && <p role="alert" className="precision-panel-body">{errorMessage(capasQuery.error)}</p>}
      <nav className="capa-list" aria-label={t('capa.heading')} aria-busy={capasQuery.isFetching}>
        {capasQuery.isSuccess && records.length === 0 && (
          <div className="precision-panel-body">
            <div className="record-list-empty">
              <span className="empty-illustration" aria-hidden="true">
                <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round"><path d="M9 11l3 3L22 4" /><path d="M21 12v7a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h11" /></svg>
              </span>
              <p>{t('records.empty')}</p>
              <small>{t('capa.emptyHint')}</small>
            </div>
          </div>
        )}
        {records.map((item) => (
          <button type="button" key={item.id} aria-label={item.title} disabled={busy} aria-current={item.id === selectedId}
            onClick={() => {
              setCreating(false)
              setSelectedId(item.id)
              setError(null)
            }}>
            <span className="record-row-main">
              <span className="record-row-title">{item.title}</span>
              {item.metric && <span className="record-row-code" aria-hidden="true">{item.metric}</span>}
            </span>
            <span className="record-row-end" aria-hidden="true">
              {item.dueDate && (
                <span className="record-row-meta">
                  {item.dueDate.length >= 10 && item.dueDate.includes('T') ? item.dueDate.slice(0, 10) : item.dueDate}
                </span>
              )}
              <svg className="record-row-chevron" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round"><path d="m9 18 6-6-6-6" /></svg>
            </span>
          </button>
        ))}
      </nav>

      <RecordDrawer open={creating} onClose={closeDrawer} title={t('records.add')} busy={busy}>
        {creating && <>
          {error !== null && <p role="alert">{errorMessage(error.cause)}</p>}
          <CapaPlanForm key={eventId ?? 'unlinked'} eventId={eventId} busy={createMutation.isPending}
            onSubmit={async (input) => {
              setError(null)
              await createMutation.mutateAsync(input)
            }} />
        </>}
      </RecordDrawer>
      <RecordDrawer open={activeCapa !== null} onClose={closeDrawer} title={t('records.edit')} busy={busy}>
        {activeCapa !== null && <>
          {error !== null && <p role="alert">{errorMessage(error.cause)}</p>}
          <CapaPanel key={activeCapa.id} capa={activeCapa} result={results[activeCapa.id] ?? null}
            busy={effectivenessMutation.isPending} onSubmitEffectiveness={async (input) => {
              setError(null)
              await effectivenessMutation.mutateAsync(input)
            }} />
        </>}
      </RecordDrawer>
    </section>
  )
}
