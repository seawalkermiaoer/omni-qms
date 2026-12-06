import { useState } from 'react'
import { eventStatuses, statusLabel } from '@/features/events/status'
import { useTranslation } from '@/shared/i18n'
import type { EventStatus } from '@/shared/types'

export interface TransitionInput {
  toState: EventStatus
  reason: string
}

export interface TransitionPanelProps {
  currentStatus: EventStatus
  onTransition: (input: TransitionInput) => void
}

export function TransitionPanel({ currentStatus, onTransition }: TransitionPanelProps) {
  const { t } = useTranslation()
  const targets = eventStatuses.filter((status) => status !== currentStatus)
  const [toState, setToState] = useState<EventStatus>(targets[0] ?? 'OPEN')
  const [reason, setReason] = useState('')
  const [error, setError] = useState<string | null>(null)

  const handleSubmit = () => {
    if (reason.trim() === '') {
      setError('events.transition.reasonRequired')
      return
    }
    setError(null)
    onTransition({ toState, reason: reason.trim() })
  }

  return (
    <section className="transition-panel">
      <h3>{t('events.transition.title')}</h3>
      <p>{t('events.transition.current', { status: statusLabel(currentStatus) })}</p>

      {error !== null && <p role="alert">{t(error)}</p>}

      <label htmlFor="transition-target">{t('events.transition.target')}</label>
      <select
        id="transition-target"
        value={toState}
        onChange={(event) => setToState(event.target.value as EventStatus)}
      >
        {targets.map((status) => (
          <option key={status} value={status}>
            {statusLabel(status)}
          </option>
        ))}
      </select>

      <label htmlFor="transition-reason">{t('events.transition.reason')}</label>
      <input
        id="transition-reason"
        type="text"
        value={reason}
        onChange={(event) => setReason(event.target.value)}
      />

      <button type="button" onClick={handleSubmit}>
        {t('events.transition.submit')}
      </button>
    </section>
  )
}
