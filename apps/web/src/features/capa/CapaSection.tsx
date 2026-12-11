import { useState } from 'react'
import { translateError, useTranslation } from '@/shared/i18n'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { RecordDrawer } from '@/shared/components/RecordDrawer'
import { CapaPanel } from '@/features/capa/CapaPanel'
import { CapaPlanForm } from '@/features/capa/CapaPlanForm'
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
    <section className="capa-section">
      <div className="record-list-toolbar">
        <h2>{t('capa.heading')}</h2>
        <button type="button" disabled={busy} onClick={() => {
          setSelectedId(null)
          setError(null)
          setCreating(true)
        }}>
          {t('records.add')}
        </button>
      </div>
      {capasQuery.isPending && <p role="status">{t('records.loading')}</p>}
      {capasQuery.isError && <p role="alert">{errorMessage(capasQuery.error)}</p>}
      <nav className="capa-list" aria-label={t('capa.heading')} aria-busy={capasQuery.isFetching}>
        {capasQuery.isSuccess && records.length === 0 && <div className="record-list-empty"><p>{t('records.empty')}</p></div>}
        {records.map((item) => (
          <button type="button" key={item.id} disabled={busy} aria-current={item.id === selectedId}
            onClick={() => {
              setCreating(false)
              setSelectedId(item.id)
              setError(null)
            }}>
            {item.title}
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
