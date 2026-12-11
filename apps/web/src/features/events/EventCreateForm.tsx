import { useRef, useState } from 'react'
import { z } from 'zod'
import { ApiError } from '@/shared/api/client'
import type { CreateEventFromSourceInput } from '@/shared/api/data'
import { DraftActions } from '@/shared/components/DraftActions'
import { useDraftState } from '@/shared/lib/useDraftState'
import { useTranslation } from '@/shared/i18n'
import type { ActorType } from '@/shared/types'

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
    <form data-draft-form className="event-create-form" onSubmit={(event) => { event.preventDefault(); void handleSubmit() }}>
      <p id="event-create-source-hint">{t('events.create.sourceHint')}</p>
      <p id="event-create-rule-hint">{t('events.create.ruleHint')}</p>
      {!canCreate && <p role="alert">{t('events.create.agentDenied')}</p>}
      {errors.length > 0 && <ul role="alert">{errors.map((key) => <li key={key}>{t(key)}</li>)}</ul>}
      {failure && <p role="alert">{t(failure.key)}{failure.code ? t('events.create.errorCode', { code: failure.code }) : ''}</p>}
      <fieldset disabled={disabled}>
        <label htmlFor="event-create-source">{t('events.create.sourceRecordId')}</label>
        <input id="event-create-source" type="text" aria-describedby="event-create-source-hint"
          value={values.sourceRecordId} onChange={(event) => update('sourceRecordId', event.target.value)} />
        <label htmlFor="event-create-rule">{t('events.create.ruleId')}</label>
        <input id="event-create-rule" type="text" aria-describedby="event-create-rule-hint"
          value={values.ruleId} onChange={(event) => update('ruleId', event.target.value)} />
        <label htmlFor="event-create-title">{t('events.create.title')}</label>
        <input id="event-create-title" type="text"
          value={values.title} onChange={(event) => update('title', event.target.value)} />
        <label htmlFor="event-create-severity">{t('events.create.severity')}</label>
        <input id="event-create-severity" type="text"
          value={values.severity} onChange={(event) => update('severity', event.target.value)} />
        <label htmlFor="event-create-description">{t('events.description')}</label>
        <textarea id="event-create-description"
          value={values.description} onChange={(event) => update('description', event.target.value)} />
      </fieldset>
      <DraftActions draft={draft} busy={disabled} />
      <button type="submit" disabled={disabled}>{t('events.create.submit')}</button>
    </form>
  )
}
