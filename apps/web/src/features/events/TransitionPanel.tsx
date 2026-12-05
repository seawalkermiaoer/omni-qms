import { useState } from 'react'
import { eventStatuses, statusLabel } from '@/features/events/status'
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
  const targets = eventStatuses.filter((status) => status !== currentStatus)
  const [toState, setToState] = useState<EventStatus>(targets[0] ?? 'OPEN')
  const [reason, setReason] = useState('')
  const [error, setError] = useState<string | null>(null)

  const handleSubmit = () => {
    if (reason.trim() === '') {
      setError('必须填写流转原因')
      return
    }
    setError(null)
    onTransition({ toState, reason: reason.trim() })
  }

  return (
    <section className="transition-panel">
      <h3>状态流转</h3>
      <p>当前状态：{statusLabel(currentStatus)}</p>

      {error !== null && <p role="alert">{error}</p>}

      <label htmlFor="transition-target">目标状态</label>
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

      <label htmlFor="transition-reason">流转原因</label>
      <input
        id="transition-reason"
        type="text"
        value={reason}
        onChange={(event) => setReason(event.target.value)}
      />

      <button type="button" onClick={handleSubmit}>
        提交状态流转
      </button>
    </section>
  )
}
