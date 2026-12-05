import { useState } from 'react'
import { useMutation } from '@tanstack/react-query'
import { CapaPanel } from '@/features/capa/CapaPanel'
import { CapaPlanForm } from '@/features/capa/CapaPlanForm'
import type { QmsDataApi } from '@/shared/api/data'
import type { Capa, CapaPlanInput, EffectivenessInput, EffectivenessResult } from '@/shared/types'

export interface CapaSectionProps {
  api: QmsDataApi
  eventId: string | null
}

function errorMessage(cause: unknown): string {
  return cause instanceof Error ? cause.message : 'CAPA 操作失败'
}

export function CapaSection({ api, eventId }: CapaSectionProps) {
  const [capa, setCapa] = useState<Capa | null>(null)
  const [result, setResult] = useState<EffectivenessResult | null>(null)
  const [error, setError] = useState<string | null>(null)

  const createMutation = useMutation({
    mutationFn: (input: CapaPlanInput) => api.createCapa(input),
    onSuccess: (created) => {
      setCapa(created)
      setResult(null)
      setError(null)
    },
    onError: (cause) => setError(errorMessage(cause)),
  })

  const effectivenessMutation = useMutation({
    mutationFn: (input: EffectivenessInput) => api.submitCapaEffectiveness(input),
    onSuccess: (submitted) => {
      setResult(submitted)
      setError(null)
    },
    onError: (cause) => setError(errorMessage(cause)),
  })

  return (
    <section className="capa-section">
      <h2>CAPA 与有效性评审</h2>

      {error !== null && <p role="alert">{error}</p>}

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
