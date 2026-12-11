import { useRef, useState } from 'react'
import { DraftActions } from '@/shared/components/DraftActions'
import { useDraftState } from '@/shared/lib/useDraftState'
import { formatDateTime, formatNumber, useTranslation } from '@/shared/i18n'
import {
  EvidenceRefRows,
  emptyEvidenceDraft,
  toEvidenceRefs,
  type EvidenceDraft,
} from '@/shared/components/EvidenceRefRows'
import type { Capa, EffectivenessInput, EffectivenessResult } from '@/shared/types'

export interface CapaPanelProps {
  capa: Capa
  onSubmitEffectiveness: (input: EffectivenessInput) => void | Promise<void>
  result: EffectivenessResult | null
  busy?: boolean
}

const initialValues = {
  outcome: 'EFFECTIVE' as 'EFFECTIVE' | 'INEFFECTIVE',
  evidence: [emptyEvidenceDraft()] as EvidenceDraft[],
  reviewerActorId: '', reviewedAt: '', metricResult: '',
}

export function CapaPanel({ capa, onSubmitEffectiveness, result, busy = false }: CapaPanelProps) {
  const { t } = useTranslation()
  const formRef = useRef<HTMLElement>(null)
  const [values, setValues, draft] = useDraftState(`capa:effectiveness:${capa.id}:v1`, initialValues)
  const { outcome, evidence, reviewerActorId, reviewedAt, metricResult } = values
  const update = <K extends keyof typeof values>(key: K, value: typeof values[K]) =>
    setValues((current) => ({ ...current, [key]: value }))
  const [errors, setErrors] = useState<string[]>([])
  const [submitting, setSubmitting] = useState(false)
  const pending = useRef(false)
  const disabled = busy || submitting

  const handleSubmit = async () => {
    if (busy || pending.current) return
    const nextErrors: string[] = []
    const refs = toEvidenceRefs(evidence)
    if (refs === null) nextErrors.push('capa.validation.effectivenessEvidence')
    if (reviewerActorId.trim() === '') nextErrors.push('capa.validation.reviewer')
    if (reviewedAt.trim() === '') nextErrors.push('capa.validation.reviewedAt')
    else if (Date.parse(reviewedAt) < Date.parse(capa.observationWindowEnd)) {
      nextErrors.push('capa.validation.reviewWindow')
    }
    if (metricResult.trim() === '') nextErrors.push('capa.validation.metricResult')

    setErrors(nextErrors)
    if (nextErrors.length > 0 || refs === null) return

    pending.current = true
    setSubmitting(true)
    try {
      await onSubmitEffectiveness({
        capaId: capa.id,
        outcome,
        evidence: refs,
        reviewerActorId: reviewerActorId.trim(),
        reviewedAt: reviewedAt.trim(),
        metricResult: metricResult.trim(),
      })
      draft.clear()
      formRef.current?.dispatchEvent(new CustomEvent('qms-form-submitted', { bubbles: true }))
    } catch {
      // The section renders the server error; retain the draft for retry.
    } finally {
      pending.current = false
      setSubmitting(false)
    }
  }

  return (
    <section ref={formRef} className="capa-panel" data-draft-form>
      <h3>{capa.title}</h3>
      <p>{t('capa.rootCauseValue', { value: capa.rootCause })}</p>
      <p>{t('capa.criteriaValue', { value: capa.criteria })}</p>
      <p>{t('capa.metricValue', { value: capa.metric })}</p>
      <p>
        {t('capa.windowValue', {
          start: formatDateTime(capa.observationWindowStart),
          end: formatDateTime(capa.observationWindowEnd),
        })}
      </p>
      <p>{t('capa.ownerValue', { value: capa.ownerActorId })}</p>

      {result !== null && (
        <div className="capa-result">
          <p>{t(result.status === 'EFFECTIVE' ? 'capa.effectiveResult' : 'capa.reopenedResult')}</p>
          {result.reopen && <p>{t('capa.reopenedCount', { value: formatNumber(result.reopenedCount) })}</p>}
          {result.escalate && <p>{t('capa.escalate')}</p>}
        </div>
      )}

      {errors.length > 0 && (
        <div role="alert">
          <ul>
            {errors.map((key) => (
              <li key={key}>{t(key)}</li>
            ))}
          </ul>
        </div>
      )}

      <fieldset disabled={disabled}>
      <label htmlFor="capa-verdict">{t('capa.verdict')}</label>
      <select
        id="capa-verdict"
        value={outcome}
        onChange={(event) =>
          update('outcome', event.target.value === 'INEFFECTIVE' ? 'INEFFECTIVE' : 'EFFECTIVE')
        }
      >
        <option value="EFFECTIVE">{t('capa.effective')}</option>
        <option value="INEFFECTIVE">{t('capa.ineffective')}</option>
      </select>

      {outcome === 'INEFFECTIVE' && <p className="capa-reopen-notice">{t('capa.reopenNotice')}</p>}

      <h4>{t('capa.effectivenessEvidence')}</h4>
      <EvidenceRefRows labelPrefix={t('capa.effectivenessEvidence')} rows={evidence} onChange={(rows) => update('evidence', rows)} />

      <label htmlFor="capa-effectiveness-reviewer">{t('capa.reviewer')}</label>
      <input
        id="capa-effectiveness-reviewer"
        type="text"
        value={reviewerActorId}
        onChange={(event) => update('reviewerActorId', event.target.value)}
      />

      <label htmlFor="capa-reviewed-at">{t('capa.reviewedAt')}</label>
      <input
        id="capa-reviewed-at"
        type="text"
        value={reviewedAt}
        onChange={(event) => update('reviewedAt', event.target.value)}
      />

      <label htmlFor="capa-metric-result">{t('capa.metricResult')}</label>
      <input
        id="capa-metric-result"
        type="text"
        value={metricResult}
        onChange={(event) => update('metricResult', event.target.value)}
      />

      <button type="button" disabled={disabled} onClick={handleSubmit}>
        {t('capa.submitEffectiveness')}
      </button>
      </fieldset>
      <DraftActions draft={draft} busy={disabled} />
    </section>
  )
}
