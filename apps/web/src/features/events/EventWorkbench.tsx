import { useState } from 'react'
import { statusLabel } from '@/features/events/status'
import { translateError, useTranslation } from '@/shared/i18n'
import type { Citation, QualityEvent } from '@/shared/types'

export interface SaveEventInput {
  description: string
  reasonForChange: string
  version: number
}

export interface EventWorkbenchProps {
  event: QualityEvent
  onSave: (input: SaveEventInput) => void | Promise<void>
}

export function EventWorkbench({ event, onSave }: EventWorkbenchProps) {
  const { t } = useTranslation()
  const [description, setDescription] = useState(event.description)
  const [reasonForChange, setReasonForChange] = useState('')
  const [selectedCitation, setSelectedCitation] = useState<Citation | null>(null)
  const [error, setError] = useState<{ key: string; cause?: unknown } | null>(null)

  const save = async () => {
    if (!reasonForChange.trim()) {
      setError({ key: 'events.validation.changeReason' })
      return
    }
    setError(null)
    try {
      await onSave({ description, reasonForChange, version: event.version })
    } catch (cause) {
      setError({ key: 'events.saveFailed', cause })
    }
  }

  return (
    <article className="event-workbench">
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
        <label htmlFor={`description-${event.id}`}>{t('events.description')}</label>
        <textarea
          id={`description-${event.id}`}
          value={description}
          onChange={(change) => setDescription(change.target.value)}
        />
        <label htmlFor={`reason-${event.id}`}>{t('events.reasonForChange')}</label>
        <input
          id={`reason-${event.id}`}
          value={reasonForChange}
          onChange={(change) => setReasonForChange(change.target.value)}
        />
        <button type="button" onClick={() => void save()}>{t('events.saveRevision')}</button>
      </section>

      {error !== null && <p role="alert">{translateError(error.cause, error.key)}</p>}
    </article>
  )
}
