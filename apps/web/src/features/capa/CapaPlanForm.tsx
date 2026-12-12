import { useRef, useState } from 'react'
import { Check } from 'lucide-react'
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
import { Button } from '@/components/ui/button'
import { Separator } from '@/components/ui/separator'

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
    <section className="capa-plan-form flex flex-col gap-4" data-draft-form>
      <h3 className="m-0 text-sm font-semibold">{t('capa.newPlan')}</h3>

      {errors.length > 0 && (
        <div role="alert">
          <ul className="m-0 pl-4">
            {errors.map((key) => (
              <li key={key}>{t(key)}</li>
            ))}
          </ul>
        </div>
      )}

      <fieldset disabled={disabled} className="grid gap-3">
        <div className="flex flex-col gap-1.5">
          <label htmlFor="capa-title" className="!m-0">{t('capa.title')}</label>
          <input id="capa-title" type="text" className="ui-compact-input" value={title}
            onChange={(event) => update('title', event.target.value)} />
        </div>

        <div className="flex flex-col gap-1.5">
          <label htmlFor="capa-root-cause" className="!m-0">{t('capa.rootCause')}</label>
          <input id="capa-root-cause" type="text" className="ui-compact-input" value={rootCause}
            onChange={(event) => update('rootCause', event.target.value)} />
        </div>

        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div className="flex flex-col gap-1.5">
            <label htmlFor="capa-criteria" className="!m-0">{t('capa.criteria')}</label>
            <input id="capa-criteria" type="text" className="ui-compact-input" value={criteria}
              onChange={(event) => update('criteria', event.target.value)} />
          </div>
          <div className="flex flex-col gap-1.5">
            <label htmlFor="capa-metric" className="!m-0">{t('capa.metric')}</label>
            <input id="capa-metric" type="text" className="ui-compact-input" value={metric}
              onChange={(event) => update('metric', event.target.value)} />
          </div>
        </div>

        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div className="flex flex-col gap-1.5">
            <label htmlFor="capa-window-start" className="!m-0">{t('capa.windowStart')}</label>
            <input id="capa-window-start" type="text" className="ui-compact-input" value={windowStart}
              onChange={(event) => update('windowStart', event.target.value)} />
          </div>
          <div className="flex flex-col gap-1.5">
            <label htmlFor="capa-window-end" className="!m-0">{t('capa.windowEnd')}</label>
            <input id="capa-window-end" type="text" className="ui-compact-input" value={windowEnd}
              onChange={(event) => update('windowEnd', event.target.value)} />
          </div>
        </div>

        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div className="flex flex-col gap-1.5">
            <label htmlFor="capa-owner" className="!m-0">{t('capa.owner')}</label>
            <input id="capa-owner" type="text" className="ui-compact-input" value={ownerActorId}
              onChange={(event) => update('ownerActorId', event.target.value)} />
          </div>
          <div className="flex flex-col gap-1.5">
            <label htmlFor="capa-reviewer" className="!m-0">{t('capa.reviewer')}</label>
            <input id="capa-reviewer" type="text" className="ui-compact-input" value={reviewerActorId}
              onChange={(event) => update('reviewerActorId', event.target.value)} />
          </div>
        </div>

        <div className="flex flex-col gap-1.5">
          <label htmlFor="capa-due-date" className="!m-0">{t('capa.dueDate')}</label>
          <input id="capa-due-date" type="text" className="ui-compact-input" value={dueDate}
            onChange={(event) => update('dueDate', event.target.value)} />
        </div>

        <Separator />

        <div className="flex flex-col gap-2">
          <h4 className="m-0 text-xs font-semibold text-[var(--slate)]">{t('capa.rootCauseEvidence')}</h4>
          <EvidenceRefRows labelPrefix={t('capa.rootCauseEvidence')} rows={evidence} onChange={(rows) => update('evidence', rows)} />
        </div>
      </fieldset>

      <div className="record-form-actions">
        <DraftActions draft={draft} busy={disabled} />
        <Button type="button" size="sm" disabled={disabled} onClick={handleSubmit}>
          <Check aria-hidden="true" className="h-3.5 w-3.5" />
          {t('capa.submitPlan')}
        </Button>
      </div>
    </section>
  )
}
