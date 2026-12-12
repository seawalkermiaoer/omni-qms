import { useRef, useState } from 'react'
import { ArrowRight } from 'lucide-react'
import { DraftActions } from '@/shared/components/DraftActions'
import { useDraftState } from '@/shared/lib/useDraftState'
import { eventStatuses, statusLabel } from '@/features/events/status'
import { translateError, useTranslation } from '@/shared/i18n'
import type { EventStatus } from '@/shared/types'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { CustomSelect } from '@/components/ui/custom-select'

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
    <section ref={formRef} className="transition-panel flex flex-col gap-3.5" data-draft-form>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className="m-0 text-sm font-semibold">{t('events.transition.title')}</h3>
        <Badge variant="info">{t('events.transition.current', { status: statusLabel(currentStatus) })}</Badge>
      </div>
      {error !== null && <p role="alert">{translateError(error.cause, error.key)}</p>}
      <fieldset disabled={busy} className="grid gap-3">
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div className="flex flex-col gap-1.5">
            <label htmlFor="transition-target" className="!m-0">{t('events.transition.target')}</label>
            <CustomSelect
              id="transition-target"
              disabled={busy}
              value={toState}
              onChange={(next) => setValues({ ...values, toState: next as EventStatus })}
              options={targets.map((status) => ({ value: status, label: statusLabel(status) }))}
            />
          </div>
          <div className="flex flex-col gap-1.5">
            <label htmlFor="transition-reason" className="!m-0">{t('events.transition.reason')}</label>
            <input
              id="transition-reason"
              type="text"
              className="ui-compact-input"
              value={reason}
              onChange={(event) => setValues({ ...values, reason: event.target.value })}
            />
          </div>
        </div>
        <div className="record-form-actions">
          <DraftActions draft={draft} busy={busy} />
          <Button type="button" size="sm" disabled={busy} onClick={() => void handleSubmit()}>
            <ArrowRight aria-hidden="true" className="h-3.5 w-3.5" />
            {t('events.transition.submit')}
          </Button>
        </div>
      </fieldset>
    </section>
  )
}
