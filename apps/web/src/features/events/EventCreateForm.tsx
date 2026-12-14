import { useRef, useState } from 'react'
import { Check } from 'lucide-react'
import { z } from 'zod'
import { ApiError } from '@/shared/api/client'
import type { CreateEventFromSourceInput } from '@/shared/api/data'
import { DraftActions } from '@/shared/components/DraftActions'
import { useDraftState } from '@/shared/lib/useDraftState'
import { useTranslation } from '@/shared/i18n'
import type { ActorType } from '@/shared/types'
import { Button } from '@/components/ui/button'

export interface EventCreateFormProps {
  actorType: ActorType
  onSubmit(input: CreateEventFromSourceInput): void | Promise<void>
  busy?: boolean
}

export function EventCreateForm({ actorType, onSubmit, busy = false }: EventCreateFormProps) {
  const { t, i18n } = useTranslation()
  const [values, setValues, draft] = useDraftState('events:from-source:new', {
    sourceRecordId: '', ruleId: '', title: '', severity: 'MAJOR', description: '',
  })
  const [errors, setErrors] = useState<string[]>([])
  const [failure, setFailure] = useState<{ key: string; code: string | undefined } | null>(null)
  const [submitting, setSubmitting] = useState(false)
  const pending = useRef(false)
  const canCreate = actorType === 'HUMAN' || actorType === 'SYSTEM'
  const disabled = busy || submitting || !canCreate
  const update = (key: keyof typeof values, value: string) =>
    setValues((current) => ({ ...current, [key]: value }))

  async function handleSubmit() {
    if (!canCreate || busy || pending.current) return
    const input = {
      sourceRecordId: values.sourceRecordId.trim(), ruleId: values.ruleId.trim(),
      title: values.title.trim(), severity: values.severity.trim(), description: values.description.trim(),
    }
    const nextErrors: string[] = []
    if (!z.uuid().safeParse(input.sourceRecordId).success) nextErrors.push('events.create.validation.sourceRecordId')
    if (!input.ruleId) nextErrors.push('events.create.validation.ruleId')
    if (!input.title) nextErrors.push('events.create.validation.title')
    if (!input.severity) nextErrors.push('events.create.validation.severity')
    setErrors(nextErrors)
    setFailure(null)
    if (nextErrors.length > 0) return

    pending.current = true
    setSubmitting(true)
    try {
      await onSubmit(input)
      draft.clear()
    } catch (cause) {
      const code = cause instanceof ApiError ? cause.code : undefined
      const key = `events.create.error.${code}`
      setFailure({ key: code && i18n.exists(key) ? key : 'events.create.failed', code })
    } finally {
      pending.current = false
      setSubmitting(false)
    }
  }

  return (
    <form data-draft-form className="event-create-form flex flex-col gap-4" onSubmit={(event) => { event.preventDefault(); void handleSubmit() }}>
      <div className="form-callout">
        <p id="event-create-source-hint">{t('events.create.sourceHint')}</p>
        <p id="event-create-rule-hint">{t('events.create.ruleHint')}</p>
      </div>
      {!canCreate && <p role="alert">{t('events.create.agentDenied')}</p>}
      {errors.length > 0 && <ul role="alert">{errors.map((key) => <li key={key}>{t(key)}</li>)}</ul>}
      {failure && <p role="alert">{t(failure.key)}{failure.code ? t('events.create.errorCode', { code: failure.code }) : ''}</p>}
      <fieldset disabled={disabled} className="grid gap-3">
        <div className="flex flex-col gap-1.5">
          <label htmlFor="event-create-source" className="!m-0">{t('events.create.sourceRecordId')}</label>
          <input id="event-create-source" type="text" className="ui-compact-input" aria-describedby="event-create-source-hint"
            value={values.sourceRecordId} onChange={(event) => update('sourceRecordId', event.target.value)} />
        </div>
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div className="flex flex-col gap-1.5">
            <label htmlFor="event-create-rule" className="!m-0">{t('events.create.ruleId')}</label>
            <input id="event-create-rule" type="text" className="ui-compact-input" aria-describedby="event-create-rule-hint"
              value={values.ruleId} onChange={(event) => update('ruleId', event.target.value)} />
          </div>
          <div className="flex flex-col gap-1.5">
            <label htmlFor="event-create-severity" className="!m-0">{t('events.create.severity')}</label>
            <input id="event-create-severity" type="text" className="ui-compact-input"
              value={values.severity} onChange={(event) => update('severity', event.target.value)} />
          </div>
        </div>
        <div className="flex flex-col gap-1.5">
          <label htmlFor="event-create-title" className="!m-0">{t('events.create.title')}</label>
          <input id="event-create-title" type="text" className="ui-compact-input"
            value={values.title} onChange={(event) => update('title', event.target.value)} />
        </div>
        <div className="flex flex-col gap-1.5">
          <label htmlFor="event-create-description" className="!m-0">{t('events.description')}</label>
          <textarea id="event-create-description" className="ui-compact-textarea"
            value={values.description} onChange={(event) => update('description', event.target.value)} />
        </div>
      </fieldset>
      <div className="record-form-actions">
        <DraftActions draft={draft} busy={disabled} />
        <Button type="submit" size="sm" disabled={disabled}>
          <Check aria-hidden="true" className="h-3.5 w-3.5" />
          {t('events.create.submit')}
        </Button>
      </div>
    </form>
  )
}
