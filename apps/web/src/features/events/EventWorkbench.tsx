import { useImperativeHandle, useRef, useState, type Ref } from 'react'
import { DraftActions } from '@/shared/components/DraftActions'
import { useDraftState } from '@/shared/lib/useDraftState'
import { statusLabel } from '@/features/events/status'
import { translateError, useTranslation } from '@/shared/i18n'
import type { Citation, QualityEvent } from '@/shared/types'

export interface SaveEventInput {
  description: string
  reasonForChange: string
  version: number
}

export interface EventWorkbenchDraft {
  rebase(record: QualityEvent, submitted: boolean): void
}

export interface EventWorkbenchProps {
  event: QualityEvent
  onSave: (input: SaveEventInput) => void | Promise<void>
  ref?: Ref<EventWorkbenchDraft>
}

export function EventWorkbench({ event, onSave, ref }: EventWorkbenchProps) {
  const { t } = useTranslation()
  const formRef = useRef<HTMLElement>(null)
  const [values, setValues, draft] = useDraftState(`event:${event.id}:v${event.version}:edit`, {
    description: event.description,
    reasonForChange: '',
  })
  const { description, reasonForChange } = values
  useImperativeHandle(ref, () => ({
    rebase(record, submitted) {
      if (record.id !== event.id) return
      if (submitted) draft.clear()
      draft.rebase(`event:${record.id}:v${record.version}:edit`, submitted
        ? { description: record.description, reasonForChange: '' } : values)
    },
  }))
  const [busy, setBusy] = useState(false)
  const [selectedCitation, setSelectedCitation] = useState<Citation | null>(null)
  const [error, setError] = useState<{ key: string; cause?: unknown } | null>(null)

  const save = async () => {
    if (!reasonForChange.trim()) {
      setError({ key: 'events.validation.changeReason' })
      return
    }
    if (busy) return
    setError(null)
    setBusy(true)
    try {
      await onSave({ description, reasonForChange, version: event.version })
      draft.clear()
      formRef.current?.dispatchEvent(new CustomEvent('qms-form-submitted', { bubbles: true }))
    } catch (cause) {
      setError({ key: 'events.saveFailed', cause })
    } finally {
      setBusy(false)
    }
  }

  return (
    <article ref={formRef} className="event-workbench" data-draft-form>
      <header>
        <span className={`status status-${event.status.toLowerCase()}`}>{statusLabel(event.status)}</span>
        <h2>{event.title}</h2>
        <p>{event.bizCode ?? event.id}</p>
      </header>

      <section>
        <h3>{t('events.sourceFacts')}</h3>
        {event.sourceRefs.map((source) => (
          <p key={`${source.refType}-${source.refId}-${source.version}`}>
            {source.refType} · {source.refId} · v{source.version}
          </p>
        ))}
      </section>

      {event.traitRef !== null && (
        <section>
          <h3>{t('events.industryTrait')}</h3>
          <p>{event.traitRef}</p>
          <pre>{JSON.stringify(event.traitPayload, null, 2)}</pre>
        </section>
      )}

      <section>
        <h3>{t('events.citations')}</h3>
        {event.citations.map((citation) => (
          <button
            type="button"
            key={`${citation.refType}-${citation.refId}-${citation.version}`}
            onClick={() => setSelectedCitation(citation)}
          >
            {t('events.viewCitation', { refId: citation.refId })}
          </button>
        ))}
        {selectedCitation && (
          <blockquote>
            <strong>
              {selectedCitation.refType} · v{selectedCitation.version}
            </strong>
            <p>{selectedCitation.quote}</p>
          </blockquote>
        )}
      </section>

      <section>
        <fieldset disabled={busy}>
        <label htmlFor={`description-${event.id}`}>{t('events.description')}</label>
        <textarea
          id={`description-${event.id}`}
          value={description}
          onChange={(change) => setValues({ ...values, description: change.target.value })}
        />
        <label htmlFor={`reason-${event.id}`}>{t('events.reasonForChange')}</label>
        <input
          id={`reason-${event.id}`}
          value={reasonForChange}
          onChange={(change) => setValues({ ...values, reasonForChange: change.target.value })}
        />
        <DraftActions draft={draft} busy={busy} />
        <button type="button" disabled={busy} onClick={() => void save()}>{t('events.saveRevision')}</button>
        </fieldset>
      </section>

      {error !== null && <p role="alert">{translateError(error.cause, error.key)}</p>}
    </article>
  )
}
