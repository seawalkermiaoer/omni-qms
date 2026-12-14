import { useRef, useState } from 'react'
import { Check } from 'lucide-react'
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
import { Button } from '@/components/ui/button'
import { CustomSelect } from '@/components/ui/custom-select'
import { Separator } from '@/components/ui/separator'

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
    <section ref={formRef} className="capa-panel flex flex-col gap-4" data-draft-form>
      <div className="flex flex-col gap-2 rounded-lg border border-[var(--rule)] bg-[var(--surface-subtle)] p-3.5 text-xs">
        <h3 className="m-0 text-sm font-semibold text-[var(--ink)]">{capa.title}</h3>
        <div className="grid grid-cols-1 gap-1.5 text-[var(--slate)] sm:grid-cols-2">
          <p className="m-0 sm:col-span-2">{t('capa.rootCauseValue', { value: capa.rootCause })}</p>
          <p className="m-0">{t('capa.criteriaValue', { value: capa.criteria })}</p>
          <p className="m-0">{t('capa.metricValue', { value: capa.metric })}</p>
          <p className="m-0 font-mono text-[11px] text-[var(--muted)]">
            {t('capa.windowValue', {
              start: formatDateTime(capa.observationWindowStart),
              end: formatDateTime(capa.observationWindowEnd),
            })}
          </p>
          <p className="m-0 font-mono text-[11px] text-[var(--muted)]">
            {t('capa.ownerValue', { value: capa.ownerActorId })}
          </p>
        </div>
      </div>

      {result !== null && (
        <div className="capa-result rounded-lg border border-[var(--verified-border)] bg-[var(--verified-tint)] p-3 text-xs flex flex-col gap-1">
          <p className="m-0 font-semibold">{t(result.status === 'EFFECTIVE' ? 'capa.effectiveResult' : 'capa.reopenedResult')}</p>
          {result.reopen && <p className="m-0">{t('capa.reopenedCount', { value: formatNumber(result.reopenedCount) })}</p>}
          {result.escalate && <p className="m-0">{t('capa.escalate')}</p>}
        </div>
      )}

      {errors.length > 0 && (
        <div role="alert">
          <ul className="m-0 pl-4">
            {errors.map((key) => (
              <li key={key}>{t(key)}</li>
            ))}
          </ul>
        </div>
      )}

      <fieldset disabled={disabled} className="grid gap-3.5">
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div className="flex flex-col gap-1.5">
            <label htmlFor="capa-verdict" className="!m-0">{t('capa.verdict')}</label>
            <CustomSelect
              id="capa-verdict"
              disabled={disabled}
              value={outcome}
              onChange={(next) => update('outcome', next === 'INEFFECTIVE' ? 'INEFFECTIVE' : 'EFFECTIVE')}
              options={[
                { value: 'EFFECTIVE', label: t('capa.effective') },
                { value: 'INEFFECTIVE', label: t('capa.ineffective') },
              ]}
            />
          </div>
          <div className="flex flex-col gap-1.5">
            <label htmlFor="capa-effectiveness-reviewer" className="!m-0">{t('capa.reviewer')}</label>
            <input
              id="capa-effectiveness-reviewer"
              type="text"
              className="ui-compact-input"
              value={reviewerActorId}
              onChange={(event) => update('reviewerActorId', event.target.value)}
            />
          </div>
        </div>

        {outcome === 'INEFFECTIVE' && (
          <p className="capa-reopen-notice m-0 rounded-md border border-[var(--warning-border)] bg-[var(--warning-tint)] px-3 py-2 text-xs text-[var(--warning)]">
            {t('capa.reopenNotice')}
          </p>
        )}

        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div className="flex flex-col gap-1.5">
            <label htmlFor="capa-reviewed-at" className="!m-0">{t('capa.reviewedAt')}</label>
            <input
              id="capa-reviewed-at"
              type="text"
              className="ui-compact-input"
              value={reviewedAt}
              onChange={(event) => update('reviewedAt', event.target.value)}
            />
          </div>
          <div className="flex flex-col gap-1.5">
            <label htmlFor="capa-metric-result" className="!m-0">{t('capa.metricResult')}</label>
            <input
              id="capa-metric-result"
              type="text"
              className="ui-compact-input"
              value={metricResult}
              onChange={(event) => update('metricResult', event.target.value)}
            />
          </div>
        </div>

        <Separator />

        <div className="flex flex-col gap-2">
          <h4 className="m-0 text-xs font-semibold text-[var(--slate)]">{t('capa.effectivenessEvidence')}</h4>
          <EvidenceRefRows labelPrefix={t('capa.effectivenessEvidence')} rows={evidence} onChange={(rows) => update('evidence', rows)} />
        </div>
      </fieldset>

      <div className="record-form-actions">
        <DraftActions draft={draft} busy={disabled} />
        <Button type="button" size="sm" disabled={disabled} onClick={handleSubmit}>
          <Check aria-hidden="true" className="h-3.5 w-3.5" />
          {t('capa.submitEffectiveness')}
        </Button>
      </div>
    </section>
  )
}
