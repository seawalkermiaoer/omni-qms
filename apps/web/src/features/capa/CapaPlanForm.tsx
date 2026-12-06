import { useState } from 'react'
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
  onSubmit: (input: CapaPlanInput) => void
}

export function CapaPlanForm({ eventId, onSubmit }: CapaPlanFormProps) {
  const { t } = useTranslation()
  const [title, setTitle] = useState('')
  const [rootCause, setRootCause] = useState('')
  const [criteria, setCriteria] = useState('')
  const [metric, setMetric] = useState('')
  const [windowStart, setWindowStart] = useState('')
  const [windowEnd, setWindowEnd] = useState('')
  const [ownerActorId, setOwnerActorId] = useState('')
  const [reviewerActorId, setReviewerActorId] = useState('')
  const [dueDate, setDueDate] = useState('')
  const [evidence, setEvidence] = useState<EvidenceDraft[]>([emptyEvidenceDraft()])
  const [errors, setErrors] = useState<string[]>([])

  const handleSubmit = () => {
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

    onSubmit({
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
  }

  return (
    <section className="capa-plan-form">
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

      <label htmlFor="capa-title">{t('capa.title')}</label>
      <input
        id="capa-title"
        type="text"
        value={title}
        onChange={(event) => setTitle(event.target.value)}
      />

      <label htmlFor="capa-root-cause">{t('capa.rootCause')}</label>
      <input
        id="capa-root-cause"
        type="text"
        value={rootCause}
        onChange={(event) => setRootCause(event.target.value)}
      />

      <label htmlFor="capa-criteria">{t('capa.criteria')}</label>
      <input
        id="capa-criteria"
        type="text"
        value={criteria}
        onChange={(event) => setCriteria(event.target.value)}
      />

      <label htmlFor="capa-metric">{t('capa.metric')}</label>
      <input
        id="capa-metric"
        type="text"
        value={metric}
        onChange={(event) => setMetric(event.target.value)}
      />

      <label htmlFor="capa-window-start">{t('capa.windowStart')}</label>
      <input
        id="capa-window-start"
        type="text"
        value={windowStart}
        onChange={(event) => setWindowStart(event.target.value)}
      />

      <label htmlFor="capa-window-end">{t('capa.windowEnd')}</label>
      <input
        id="capa-window-end"
        type="text"
        value={windowEnd}
        onChange={(event) => setWindowEnd(event.target.value)}
      />

      <label htmlFor="capa-owner">{t('capa.owner')}</label>
      <input
        id="capa-owner"
        type="text"
        value={ownerActorId}
        onChange={(event) => setOwnerActorId(event.target.value)}
      />

      <label htmlFor="capa-reviewer">{t('capa.reviewer')}</label>
      <input
        id="capa-reviewer"
        type="text"
        value={reviewerActorId}
        onChange={(event) => setReviewerActorId(event.target.value)}
      />

      <label htmlFor="capa-due-date">{t('capa.dueDate')}</label>
      <input
        id="capa-due-date"
        type="text"
        value={dueDate}
        onChange={(event) => setDueDate(event.target.value)}
      />

      <h4>{t('capa.rootCauseEvidence')}</h4>
      <EvidenceRefRows labelPrefix={t('capa.rootCauseEvidence')} rows={evidence} onChange={setEvidence} />

      <button type="button" onClick={handleSubmit}>
        {t('capa.submitPlan')}
      </button>
    </section>
  )
}
