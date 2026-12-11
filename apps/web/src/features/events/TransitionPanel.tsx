import { useRef, useState } from 'react'
import { DraftActions } from '@/shared/components/DraftActions'
import { useDraftState } from '@/shared/lib/useDraftState'
import { eventStatuses, statusLabel } from '@/features/events/status'
import { translateError, useTranslation } from '@/shared/i18n'
import type { EventStatus } from '@/shared/types'

export interface TransitionInput {
  toState: EventStatus
  reason: string
}

export interface TransitionPanelProps {
  currentStatus: EventStatus
  draftScope?: string
  onTransition: (input: TransitionInput) => void | Promise<void>
}

export function TransitionPanel({ currentStatus, draftScope, onTransition }: TransitionPanelProps) {
  const { t } = useTranslation()
  const formRef = useRef<HTMLElement>(null)
  const targets = eventStatuses.filter((status) => status !== currentStatus)
  const [values, setValues, draft] = useDraftState(draftScope ?? `event:transition:${currentStatus}`, {
    toState: targets[0] ?? 'OPEN',
    reason: '',
  })
  const { toState, reason } = values
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<{ key: string; cause?: unknown } | null>(null)

  const handleSubmit = async () => {
    if (reason.trim() === '') {
      setError({ key: 'events.transition.reasonRequired' })
      return
    }
    if (busy) return
    setError(null)
    setBusy(true)
    try {
      await onTransition({ toState, reason: reason.trim() })
      draft.clear()
      formRef.current?.dispatchEvent(new CustomEvent('qms-form-submitted', { bubbles: true }))
      setValues({ ...values, reason: '' })
    } catch (cause) {
      setError({ key: 'workbench.transitionFailed', cause })
    } finally {
      setBusy(false)
    }
  }

  return (
    <section ref={formRef} className="transition-panel" data-draft-form>
      <h3>{t('events.transition.title')}</h3>
      <p>{t('events.transition.current', { status: statusLabel(currentStatus) })}</p>
      {error !== null && <p role="alert">{translateError(error.cause, error.key)}</p>}
      <fieldset disabled={busy}>
      <label htmlFor="transition-target">{t('events.transition.target')}</label>
      <select
        id="transition-target"
        value={toState}
        onChange={(event) => setValues({ ...values, toState: event.target.value as EventStatus })}
      >
        {targets.map((status) => (
          <option key={status} value={status}>{statusLabel(status)}</option>
        ))}
      </select>
      <label htmlFor="transition-reason">{t('events.transition.reason')}</label>
      <input
        id="transition-reason"
        type="text"
        value={reason}
        onChange={(event) => setValues({ ...values, reason: event.target.value })}
      />
      <DraftActions draft={draft} busy={busy} />
      <button type="button" disabled={busy} onClick={() => void handleSubmit()}>
        {t('events.transition.submit')}
      </button>
      </fieldset>
    </section>
  )
}
