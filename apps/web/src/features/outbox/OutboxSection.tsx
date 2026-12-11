import { useRef, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { RecordDrawer } from '@/shared/components/RecordDrawer'
import { DraftActions } from '@/shared/components/DraftActions'
import { useDraftState } from '@/shared/lib/useDraftState'
import { formatDateTime, formatNumber, translateError, useTranslation } from '@/shared/i18n'
import type { QmsDataApi, ReplayOutboxInput } from '@/shared/api/data'
import type { OutboxMessage } from '@/shared/types'

export interface OutboxSectionProps {
  api: QmsDataApi
}

export function OutboxSection({ api }: OutboxSectionProps) {
  const { t } = useTranslation()
  const queryClient = useQueryClient()
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const outboxQuery = useQuery({ queryKey: ['outbox'], queryFn: () => api.listOutboxMessages() })
  // A published command is never replayed; no human-created commands are offered here.
  const undelivered = (outboxQuery.data ?? []).filter((message) => message.status !== 'PUBLISHED')
  const active = undelivered.find((message) => message.id === selectedId) ?? null
  const replayMutation = useMutation({
    mutationFn: (input: ReplayOutboxInput) => api.replayOutboxMessage(input),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: ['outbox'] })
    },
  })
  const messageLabel = (message: OutboxMessage) =>
    `${message.targetSystem ?? t('outbox.unknownSystem')} · ${message.targetRef ?? message.id}`

  return (
    <section className="outbox-section">
      <div className="record-list-toolbar"><h2>{t('outbox.heading')}</h2></div>
      {outboxQuery.isError && <p role="alert">{t('outbox.loadFailed')}</p>}
      <nav className="outbox-list" aria-label={t('outbox.heading')}>
        {undelivered.length === 0 && outboxQuery.isSuccess && <div className="record-list-empty"><p>{t('outbox.empty')}</p></div>}
        {undelivered.map((message) => (
          <button
            type="button"
            key={message.id}
            aria-current={message.id === selectedId}
            disabled={replayMutation.isPending}
            onClick={() => setSelectedId(message.id)}
          >
            {messageLabel(message)}
          </button>
        ))}
      </nav>
      <RecordDrawer
        open={active !== null}
        onClose={() => { if (!replayMutation.isPending) setSelectedId(null) }}
        title={active === null ? t('outbox.heading') : messageLabel(active)}
        busy={replayMutation.isPending}
      >
        {active !== null && (
          <OutboxDetail
            key={active.id}
            message={active}
            busy={replayMutation.isPending}
            onReplay={(input) => replayMutation.mutateAsync(input)}
          />
        )}
      </RecordDrawer>
    </section>
  )
}

interface OutboxDetailProps {
  message: OutboxMessage
  busy: boolean
  onReplay: (input: ReplayOutboxInput) => Promise<OutboxMessage>
}

function OutboxDetail({ message: active, busy, onReplay }: OutboxDetailProps) {
  const { t, i18n } = useTranslation()
  const formRef = useRef<HTMLDivElement>(null)
  // Outbox has no revision field: its immutable creation timestamp identifies the record generation.
  const [values, setValues, draft] = useDraftState(`outbox:${active.id}:${active.createdAt}:replay`, { reason: '' })
  const [error, setError] = useState<{ key: string } | { cause: unknown } | null>(null)
  const [replayed, setReplayed] = useState<OutboxMessage | null>(null)
  const statusLabel = (message: OutboxMessage) =>
    t(`outbox.status.${message.status}`, { defaultValue: message.status })

  function errorMessage(cause: unknown): string {
    const code = cause instanceof Error
      ? ('code' in cause && typeof cause.code === 'string' ? cause.code : cause.message)
      : ''
    const key = `outbox.errors.${code}`
    const detail = translateError(cause, 'outbox.replayFailed')
    return i18n.exists(key) ? `${t(key)} — ${detail}` : detail
  }

  async function submitReplay() {
    if (busy) return
    const reason = values.reason.trim()
    if (reason === '') {
      setError({ key: 'outbox.reasonRequired' })
      return
    }
    setError(null)
    setReplayed(null)
    try {
      const result = await onReplay({ outboxId: active.id, reason })
      draft.clear()
      formRef.current?.dispatchEvent(new CustomEvent('qms-form-submitted', { bubbles: true }))
      setValues({ reason: '' })
      setReplayed(result)
    } catch (cause) {
      setError({ cause })
    }
  }

  return (
    <div ref={formRef} className="outbox-detail" data-draft-form>
      {error !== null && <p role="alert">{'key' in error ? t(error.key) : errorMessage(error.cause)}</p>}
      <p className="outbox-status">{t('outbox.statusValue', { value: statusLabel(active) })}</p>
      <p className="outbox-attempts">
        {t('outbox.attempts', {
          attempts: formatNumber(active.attempts),
          maxAttempts: formatNumber(active.maxAttempts),
        })}
      </p>
      <dl className="outbox-checkpoint">
        {active.commandId !== null && (
          <><dt>{t('outbox.commandId')}</dt><dd>{active.commandId}</dd></>
        )}
        {active.lastError !== null && (
          <><dt>{t('outbox.lastError')}</dt><dd className="outbox-last-error">{active.lastError}</dd></>
        )}
        {active.claimedBy !== null && (
          <><dt>{t('outbox.claimedBy')}</dt><dd>{active.claimedBy}</dd></>
        )}
        {active.claimExpiresAt !== null && (
          <><dt>{t('outbox.claimExpiresAt')}</dt><dd>{formatDateTime(active.claimExpiresAt)}</dd></>
        )}
        {active.nextAttemptAt !== null && (
          <><dt>{t('outbox.nextAttemptAt')}</dt><dd>{formatDateTime(active.nextAttemptAt)}</dd></>
        )}
        {active.deadLetteredAt !== null && (
          <><dt>{t('outbox.deadLetteredAt')}</dt><dd>{formatDateTime(active.deadLetteredAt)}</dd></>
        )}
      </dl>
      <fieldset disabled={busy}>
      <label htmlFor="outbox-replay-reason">{t('outbox.reason')}</label>
      <input
        id="outbox-replay-reason"
        type="text"
        value={values.reason}
        onChange={(event) => setValues({ reason: event.target.value })}
      />
      <DraftActions draft={draft} busy={busy} />
      <button type="button" disabled={busy} onClick={() => void submitReplay()}>{t('outbox.replay')}</button>
      </fieldset>
      {replayed !== null && (
        <p className="outbox-replay-result">
          {t('outbox.replayed', {
            status: statusLabel(replayed),
            attempts: formatNumber(replayed.attempts),
            maxAttempts: formatNumber(replayed.maxAttempts),
          })}
        </p>
      )}
    </div>
  )
}
