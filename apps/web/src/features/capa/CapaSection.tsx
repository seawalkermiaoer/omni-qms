import { useState } from 'react'
import { translateError, useTranslation } from '@/shared/i18n'
import { useMutation } from '@tanstack/react-query'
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

  const [capa, setCapa] = useState<Capa | null>(null)
  const [result, setResult] = useState<EffectivenessResult | null>(null)
  const [error, setError] = useState<{ cause: unknown } | null>(null)

  const createMutation = useMutation({
    mutationFn: (input: CapaPlanInput) => api.createCapa(input),
    onSuccess: (created) => {
      setCapa(created)
      setResult(null)
      setError(null)
    },
    onError: (cause) => setError({ cause }),
  })

  const effectivenessMutation = useMutation({
    mutationFn: (input: EffectivenessInput) => api.submitCapaEffectiveness(input),
    onSuccess: (submitted) => {
      setResult(submitted)
      setError(null)
    },
    onError: (cause) => setError({ cause }),
  })

  return (
    <section className="capa-section">
      <h2>{t('capa.heading')}</h2>

      {error !== null && <p role="alert">{errorMessage(error.cause)}</p>}

      {capa === null ? (
        <CapaPlanForm
          eventId={eventId}
          onSubmit={(input) => {
            setError(null)
            createMutation.mutate(input)
          }}
        />
      ) : (
        <CapaPanel
          capa={capa}
          result={result}
          onSubmitEffectiveness={(input) => {
            setError(null)
            effectivenessMutation.mutate(input)
          }}
        />
      )}
    </section>
  )
}
