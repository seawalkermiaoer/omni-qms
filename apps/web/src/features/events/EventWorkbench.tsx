import { useImperativeHandle, useRef, useState, type Ref } from 'react'
import { BookOpen, Check, Database, Layers } from 'lucide-react'
import { DraftActions } from '@/shared/components/DraftActions'
import { useDraftState } from '@/shared/lib/useDraftState'
import { statusLabel } from '@/features/events/status'
import { translateError, useTranslation } from '@/shared/i18n'
import type { Citation, QualityEvent } from '@/shared/types'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { StructuredFields } from '@/components/ui/structured-fields'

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
        <h3 className="flex items-center gap-1.5">
          <Database aria-hidden="true" className="h-3.5 w-3.5 text-[var(--signal-bright)]" />
          {t('events.sourceFacts')}
        </h3>
        {event.sourceRefs.length === 0 ? (
          <p className="m-0 text-xs text-[var(--subtle)]">—</p>
        ) : (
          <div className="flex flex-wrap gap-2">
            {event.sourceRefs.map((source) => (
              <Badge
                key={`${source.refType}-${source.refId}-${source.version}`}
                variant="info"
                className="font-mono text-[11px]"
              >
                {source.refType} · {source.refId} · v{source.version}
              </Badge>
            ))}
          </div>
        )}
      </section>

      {event.traitRef !== null && (
        <section className="flex flex-col gap-2.5">
          <div className="flex items-center justify-between gap-2">
            <h3 className="m-0 flex items-center gap-1.5">
              <Layers aria-hidden="true" className="h-3.5 w-3.5 text-[var(--signal-bright)]" />
              {t('events.industryTrait')}
            </h3>
            <Badge variant="accent" className="font-mono text-[11px]">{event.traitRef}</Badge>
          </div>
          <StructuredFields data={event.traitPayload ?? {}} compact />
        </section>
      )}

      <section>
        <h3 className="flex items-center gap-1.5">
          <BookOpen aria-hidden="true" className="h-3.5 w-3.5 text-[var(--signal-bright)]" />
          {t('events.citations')}
        </h3>
        <div className="flex flex-wrap gap-2">
          {event.citations.map((citation) => (
            <Button
              type="button"
              variant="outline"
              size="xs"
              key={`${citation.refType}-${citation.refId}-${citation.version}`}
              onClick={() => setSelectedCitation(citation)}
            >
              {t('events.viewCitation', { refId: citation.refId })}
            </Button>
          ))}
        </div>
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
        <fieldset disabled={busy} className="grid gap-3">
          <div className="flex flex-col gap-1.5">
            <label htmlFor={`description-${event.id}`}>{t('events.description')}</label>
            <textarea
              id={`description-${event.id}`}
              className="ui-compact-textarea"
              value={description}
              onChange={(change) => setValues({ ...values, description: change.target.value })}
            />
          </div>
          <div className="flex flex-col gap-1.5">
            <label htmlFor={`reason-${event.id}`}>{t('events.reasonForChange')}</label>
            <input
              id={`reason-${event.id}`}
              className="ui-compact-input"
              value={reasonForChange}
              onChange={(change) => setValues({ ...values, reasonForChange: change.target.value })}
            />
          </div>
          <div className="record-form-actions">
            <DraftActions draft={draft} busy={busy} />
            <Button type="button" size="sm" disabled={busy} onClick={() => void save()}>
              <Check aria-hidden="true" className="h-3.5 w-3.5" />
              {t('events.saveRevision')}
            </Button>
          </div>
        </fieldset>
      </section>

      {error !== null && <p role="alert">{translateError(error.cause, error.key)}</p>}
    </article>
  )
}
