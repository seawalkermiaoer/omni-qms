import { useState } from 'react'
import { statusLabel } from '@/features/events/status'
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
  const [description, setDescription] = useState(event.description)
  const [reasonForChange, setReasonForChange] = useState('')
  const [selectedCitation, setSelectedCitation] = useState<Citation | null>(null)
  const [error, setError] = useState('')

  const save = async () => {
    if (!reasonForChange.trim()) {
      setError('必须填写修改原因')
      return
    }
    setError('')
    try {
      await onSave({ description, reasonForChange, version: event.version })
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : '保存失败')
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
        <h3>来源事实</h3>
        {event.sourceRefs.map((source) => (
          <p key={`${source.refType}-${source.refId}-${source.version}`}>
            {source.refType} · {source.refId} · v{source.version}
          </p>
        ))}
      </section>

      {event.traitRef !== null && (
        <section>
          <h3>行业 Trait</h3>
          <p>{event.traitRef}</p>
          <pre>{JSON.stringify(event.traitPayload, null, 2)}</pre>
        </section>
      )}

      <section>
        <h3>引用证据</h3>
        {event.citations.map((citation) => (
          <button
            type="button"
            key={`${citation.refType}-${citation.refId}-${citation.version}`}
            onClick={() => setSelectedCitation(citation)}
          >
            查看引用 {citation.refId}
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
        <label htmlFor={`description-${event.id}`}>描述</label>
        <textarea
          id={`description-${event.id}`}
          value={description}
          onChange={(change) => setDescription(change.target.value)}
        />
        <label htmlFor={`reason-${event.id}`}>修改原因</label>
        <input
          id={`reason-${event.id}`}
          value={reasonForChange}
          onChange={(change) => setReasonForChange(change.target.value)}
        />
        <button type="button" onClick={() => void save()}>保存修订</button>
      </section>

      {error && <p role="alert">{error}</p>}
    </article>
  )
}
