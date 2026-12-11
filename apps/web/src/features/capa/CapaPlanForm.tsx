import { useRef, useState } from 'react'
import { DraftActions } from '@/shared/components/DraftActions'
import { useDraftState } from '@/shared/lib/useDraftState'
import { useTranslation } from '@/shared/i18n'
import {
  EvidenceRefRows,
  emptyEvidenceDraft,
  toEvidenceRefs,
  type EvidenceDraft,
} from '@/shared/components/EvidenceRefRows'
import type { CapaPlanInput } from '@/shared/types'

export interface CapaPlanFormProps {
  eventId: string | null
  onSubmit: (input: CapaPlanInput) => void | Promise<void>
  busy?: boolean
}

const initialValues = {
  title: '', rootCause: '', criteria: '', metric: '', windowStart: '', windowEnd: '',
  ownerActorId: '', reviewerActorId: '', dueDate: '',
  evidence: [emptyEvidenceDraft()] as EvidenceDraft[],
}

export function CapaPlanForm({ eventId, onSubmit, busy = false }: CapaPlanFormProps) {
  const { t } = useTranslation()
  const [values, setValues, draft] = useDraftState(`capa:plan:${eventId ?? 'unlinked'}:new:v1`, initialValues)
  const { title, rootCause, criteria, metric, windowStart, windowEnd, ownerActorId,
    reviewerActorId, dueDate, evidence } = values
  const update = <K extends keyof typeof values>(key: K, value: typeof values[K]) =>
    setValues((current) => ({ ...current, [key]: value }))
  const [errors, setErrors] = useState<string[]>([])
  const [submitting, setSubmitting] = useState(false)
  const pending = useRef(false)
  const disabled = busy || submitting

  const handleSubmit = async () => {
    if (busy || pending.current) return
    const nextErrors: string[] = []
    if (title.trim() === '') nextErrors.push('capa.validation.title')
    if (rootCause.trim() === '') nextErrors.push('capa.validation.rootCause')
    if (criteria.trim() === '') nextErrors.push('capa.validation.criteria')
    if (metric.trim() === '') nextErrors.push('capa.validation.metric')

    const rootCauseEvidence = toEvidenceRefs(evidence)
    if (rootCauseEvidence === null) nextErrors.push('capa.validation.rootCauseEvidence')

    if (windowStart.trim() === '' || windowEnd.trim() === '') {
      nextErrors.push('capa.validation.window')
    } else if (Date.parse(windowEnd) <= Date.parse(windowStart)) {
      nextErrors.push('capa.validation.windowOrder')
    }

    if (ownerActorId.trim() === '') nextErrors.push('capa.validation.owner')
    if (reviewerActorId.trim() === '') nextErrors.push('capa.validation.reviewer')
    else if (reviewerActorId.trim() === ownerActorId.trim()) {
      nextErrors.push('capa.validation.independentReviewer')
    }
    if (dueDate.trim() === '') nextErrors.push('capa.validation.dueDate')

    setErrors(nextErrors)
    if (nextErrors.length > 0 || rootCauseEvidence === null) return

    pending.current = true
    setSubmitting(true)
    try {
      await onSubmit({
        eventId,
        title: title.trim(),
        rootCause: rootCause.trim(),
        rootCauseEvidence,
        criteria: criteria.trim(),
        metric: metric.trim(),
        observationWindowStart: windowStart.trim(),
        observationWindowEnd: windowEnd.trim(),
        ownerActorId: ownerActorId.trim(),
        reviewerActorId: reviewerActorId.trim(),
        dueDate: dueDate.trim(),
      })
      draft.clear()
    } catch {
      // The section renders the server error; retain the draft for retry.
    } finally {
      pending.current = false
      setSubmitting(false)
    }
  }

  return (
    <section className="capa-plan-form" data-draft-form>
      <h3>{t('capa.newPlan')}</h3>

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
      <label htmlFor="capa-title">{t('capa.title')}</label>
      <input
        id="capa-title"
        type="text"
        value={title}
        onChange={(event) => update('title', event.target.value)}
      />

      <label htmlFor="capa-root-cause">{t('capa.rootCause')}</label>
      <input
        id="capa-root-cause"
        type="text"
        value={rootCause}
        onChange={(event) => update('rootCause', event.target.value)}
      />

      <label htmlFor="capa-criteria">{t('capa.criteria')}</label>
      <input
        id="capa-criteria"
        type="text"
        value={criteria}
        onChange={(event) => update('criteria', event.target.value)}
      />

      <label htmlFor="capa-metric">{t('capa.metric')}</label>
      <input
        id="capa-metric"
        type="text"
        value={metric}
        onChange={(event) => update('metric', event.target.value)}
      />

      <label htmlFor="capa-window-start">{t('capa.windowStart')}</label>
      <input
        id="capa-window-start"
        type="text"
        value={windowStart}
        onChange={(event) => update('windowStart', event.target.value)}
      />

      <label htmlFor="capa-window-end">{t('capa.windowEnd')}</label>
      <input
        id="capa-window-end"
        type="text"
        value={windowEnd}
        onChange={(event) => update('windowEnd', event.target.value)}
      />

      <label htmlFor="capa-owner">{t('capa.owner')}</label>
      <input
        id="capa-owner"
        type="text"
        value={ownerActorId}
        onChange={(event) => update('ownerActorId', event.target.value)}
      />

      <label htmlFor="capa-reviewer">{t('capa.reviewer')}</label>
      <input
        id="capa-reviewer"
        type="text"
        value={reviewerActorId}
        onChange={(event) => update('reviewerActorId', event.target.value)}
      />

      <label htmlFor="capa-due-date">{t('capa.dueDate')}</label>
      <input
        id="capa-due-date"
        type="text"
        value={dueDate}
        onChange={(event) => update('dueDate', event.target.value)}
      />

      <h4>{t('capa.rootCauseEvidence')}</h4>
      <EvidenceRefRows labelPrefix={t('capa.rootCauseEvidence')} rows={evidence} onChange={(rows) => update('evidence', rows)} />

      <button type="button" disabled={disabled} onClick={handleSubmit}>
        {t('capa.submitPlan')}
      </button>
      </fieldset>
      <DraftActions draft={draft} busy={disabled} />
    </section>
  )
}
