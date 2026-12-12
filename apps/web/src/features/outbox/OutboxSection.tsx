import { useRef, useState } from 'react'
import { ChevronRight, Inbox, RotateCw } from 'lucide-react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { RecordDrawer } from '@/shared/components/RecordDrawer'
import { DraftActions } from '@/shared/components/DraftActions'
import { useDraftState } from '@/shared/lib/useDraftState'
import { formatDateTime, formatNumber, translateError, useTranslation } from '@/shared/i18n'
import type { QmsDataApi, ReplayOutboxInput } from '@/shared/api/data'
import type { OutboxMessage } from '@/shared/types'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'

export interface OutboxSectionProps {
  api: QmsDataApi
}

export function OutboxSection({ api }: OutboxSectionProps) {
  const { t } = useTranslation()
  const queryClient = useQueryClient()
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const outboxQuery = useQuery({ queryKey: ['outbox'], queryFn: () => api.listOutboxMessages() })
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
      <div className="record-list-toolbar">
        <h2>{t('outbox.heading')}</h2>
        {outboxQuery.isSuccess && <span className="record-list-count">{t('records.count', { count: undelivered.length })}</span>}
      </div>
      {outboxQuery.isError && <p role="alert">{t('outbox.loadFailed')}</p>}
      <nav className="outbox-list" aria-label={t('outbox.heading')}>
        {undelivered.length === 0 && outboxQuery.isSuccess && (
          <div className="record-list-empty">
            <Inbox aria-hidden="true" className="h-7 w-7 text-[var(--subtle)]" />
            <p>{t('outbox.empty')}</p>
          </div>
        )}
        {undelivered.map((message) => (
          <button
            type="button"
            key={message.id}
            aria-current={message.id === selectedId}
            disabled={replayMutation.isPending}
            onClick={() => setSelectedId(message.id)}
          >
            <span className="record-row-title">{messageLabel(message)}</span>
            <span className="record-row-end" aria-hidden="true">
              <Badge variant={message.status === 'DEAD_LETTER' ? 'destructive' : 'warning'}>
                {t(`outbox.status.${message.status}`, { defaultValue: message.status })}
              </Badge>
              <ChevronRight aria-hidden="true" className="record-row-chevron h-4 w-4" />
            </span>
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
    <div ref={formRef} className="outbox-detail flex flex-col gap-4" data-draft-form>
      {error !== null && <p role="alert">{'key' in error ? t(error.key) : errorMessage(error.cause)}</p>}

      <div className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[var(--rule)] bg-[var(--surface-subtle)] px-3 py-2.5 text-xs">
        <Badge variant={active.status === 'DEAD_LETTER' ? 'destructive' : 'warning'} className="outbox-status">
          {t('outbox.statusValue', { value: statusLabel(active) })}
        </Badge>
        <span className="outbox-attempts font-mono text-[11px] text-[var(--muted)]">
          {t('outbox.attempts', {
            attempts: formatNumber(active.attempts),
            maxAttempts: formatNumber(active.maxAttempts),
          })}
        </span>
      </div>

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

      <fieldset disabled={busy} className="grid gap-3">
        <div className="flex flex-col gap-1.5">
          <label htmlFor="outbox-replay-reason" className="!m-0">{t('outbox.reason')}</label>
          <input
            id="outbox-replay-reason"
            type="text"
            className="ui-compact-input"
            value={values.reason}
            onChange={(event) => setValues({ reason: event.target.value })}
          />
        </div>
      </fieldset>

      <div className="record-form-actions">
        <DraftActions draft={draft} busy={busy} />
        <Button type="button" size="sm" disabled={busy} onClick={() => void submitReplay()}>
          <RotateCw aria-hidden="true" className="h-3.5 w-3.5" />
          {t('outbox.replay')}
        </Button>
      </div>

      {replayed !== null && (
        <p className="outbox-replay-result rounded-lg border border-[var(--verified-border)] bg-[var(--verified-tint)] px-3 py-2 text-xs text-[var(--verified)]">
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
