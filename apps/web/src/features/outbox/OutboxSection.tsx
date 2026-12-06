import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { formatDateTime, formatNumber, translateError, useTranslation } from '@/shared/i18n'
import type { QmsDataApi, ReplayOutboxInput } from '@/shared/api/data'
import type { OutboxMessage } from '@/shared/types'

export interface OutboxSectionProps {
  api: QmsDataApi
}

export function OutboxSection({ api }: OutboxSectionProps) {
  const { t, i18n } = useTranslation()

  function errorMessage(cause: unknown): string {
    const code = cause instanceof Error
      ? ('code' in cause && typeof cause.code === 'string' ? cause.code : cause.message)
      : ''
    const key = `outbox.errors.${code}`
    const detail = translateError(cause, 'outbox.replayFailed')
    return i18n.exists(key) ? `${t(key)} — ${detail}` : detail
  }

  const queryClient = useQueryClient()
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [reason, setReason] = useState('')
  const [error, setError] = useState<{ key: string } | { cause: unknown } | null>(null)

  function messageLabel(message: OutboxMessage): string {
    return `${message.targetSystem ?? t('outbox.unknownSystem')} · ${message.targetRef ?? message.id}`
  }

  function statusLabel(message: OutboxMessage): string {
    return t(`outbox.status.${message.status}`, { defaultValue: message.status })
  }

  const outboxQuery = useQuery({ queryKey: ['outbox'], queryFn: () => api.listOutboxMessages() })
  // A delivered command is never replayed, so it never appears as work for a human.
  const undelivered = (outboxQuery.data ?? []).filter((message) => message.status !== 'PUBLISHED')
  const activeId =
    undelivered.some((message) => message.id === selectedId)
      ? selectedId
      : (undelivered[0]?.id ?? null)
  const active = undelivered.find((message) => message.id === activeId) ?? null

  const replayMutation = useMutation({
    mutationFn: (input: ReplayOutboxInput) => api.replayOutboxMessage(input),
    onSuccess: async () => {
      setError(null)
      setReason('')
      await queryClient.invalidateQueries({ queryKey: ['outbox'] })
    },
    onError: (cause) => setError({ cause }),
  })

  function submitReplay() {
    if (active === null) return
    const trimmed = reason.trim()
    if (trimmed === '') {
      setError({ key: 'outbox.reasonRequired' })
      return
    }
    setError(null)
    replayMutation.mutate({ outboxId: active.id, reason: trimmed })
  }

  const replayed = replayMutation.data

  return (
    <section className="outbox-section">
      <h2>{t('outbox.heading')}</h2>

      {error !== null && (
        <p role="alert">{'key' in error ? t(error.key) : errorMessage(error.cause)}</p>
      )}
      {outboxQuery.isError && <p role="alert">{t('outbox.loadFailed')}</p>}
      {undelivered.length === 0 && !outboxQuery.isPending && <p>{t('outbox.empty')}</p>}

      <nav className="outbox-list" aria-label={t('outbox.heading')}>
        {undelivered.map((message) => (
          <button
            type="button"
            key={message.id}
            aria-current={message.id === activeId}
            onClick={() => {
              setSelectedId(message.id)
              setError(null)
            }}
          >
            {messageLabel(message)}
          </button>
        ))}
      </nav>

      {active !== null && (
        <div className="outbox-detail">
          <h3>{messageLabel(active)}</h3>
          <p className="outbox-status">{t('outbox.statusValue', { value: statusLabel(active) })}</p>
          <p className="outbox-attempts">
            {t('outbox.attempts', {
              attempts: formatNumber(active.attempts),
              maxAttempts: formatNumber(active.maxAttempts),
            })}
          </p>

          <dl className="outbox-checkpoint">
            {active.commandId !== null && (
              <>
                <dt>{t('outbox.commandId')}</dt>
                <dd>{active.commandId}</dd>
              </>
            )}
            {active.lastError !== null && (
              <>
                <dt>{t('outbox.lastError')}</dt>
                <dd className="outbox-last-error">{active.lastError}</dd>
              </>
            )}
            {active.claimedBy !== null && (
              <>
                <dt>{t('outbox.claimedBy')}</dt>
                <dd>{active.claimedBy}</dd>
              </>
            )}
            {active.claimExpiresAt !== null && (
              <>
                <dt>{t('outbox.claimExpiresAt')}</dt>
                <dd>{formatDateTime(active.claimExpiresAt)}</dd>
              </>
            )}
            {active.nextAttemptAt !== null && (
              <>
                <dt>{t('outbox.nextAttemptAt')}</dt>
                <dd>{formatDateTime(active.nextAttemptAt)}</dd>
              </>
            )}
            {active.deadLetteredAt !== null && (
              <>
                <dt>{t('outbox.deadLetteredAt')}</dt>
                <dd>{formatDateTime(active.deadLetteredAt)}</dd>
              </>
            )}
          </dl>

          <label htmlFor="outbox-replay-reason">{t('outbox.reason')}</label>
          <input
            id="outbox-replay-reason"
            type="text"
            value={reason}
            onChange={(event) => setReason(event.target.value)}
          />
          <button type="button" disabled={replayMutation.isPending} onClick={submitReplay}>
            {t('outbox.replay')}
          </button>
        </div>
      )}

      {replayed !== undefined && (
        <p className="outbox-replay-result">
          {t('outbox.replayed', {
            status: statusLabel(replayed),
            attempts: formatNumber(replayed.attempts),
            maxAttempts: formatNumber(replayed.maxAttempts),
          })}
        </p>
      )}
    </section>
  )
}
