import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { formatDateTime, translateError, useTranslation } from '@/shared/i18n'
import { CapaSection } from '@/features/capa/CapaSection'
import { ContainmentPanel } from '@/features/containment/ContainmentPanel'
import { ContainmentForm } from '@/features/containment/ContainmentForm'
import { EventWorkbench } from '@/features/events/EventWorkbench'
import { SignaturePanel } from '@/features/events/SignaturePanel'
import { TransitionPanel } from '@/features/events/TransitionPanel'
import { blockerLabel } from '@/features/events/closure'
import type { QmsDataApi, ReviseEventInput, SignEventInput, TransitionEventInput } from '@/shared/api/data'
import type { ActorType, CreateContainmentInput } from '@/shared/types'

export interface WorkbenchPageProps {
  api: QmsDataApi
  actorType: ActorType
}

export function WorkbenchPage({ api, actorType }: WorkbenchPageProps) {
  const { t } = useTranslation()
  const queryClient = useQueryClient()
  const [selectedId, setSelectedId] = useState<string | null>(null)

  const eventsQuery = useQuery({ queryKey: ['events'], queryFn: () => api.listEvents() })
  const events = eventsQuery.data ?? []
  const activeId = selectedId ?? events[0]?.id ?? null

  const detailQuery = useQuery({
    queryKey: ['event', activeId],
    queryFn: () => api.getEvent(activeId as string),
    enabled: activeId !== null,
  })

  const containmentQuery = useQuery({
    queryKey: ['containment', activeId],
    queryFn: () => api.listContainmentActions(activeId as string),
    enabled: activeId !== null,
  })

  const auditQuery = useQuery({
    queryKey: ['audit', activeId],
    queryFn: () => api.listAuditEntries(activeId as string),
    enabled: activeId !== null,
  })

  const reviseMutation = useMutation({
    mutationFn: (input: ReviseEventInput) => api.reviseEvent(input),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: ['event', activeId] })
      await queryClient.invalidateQueries({ queryKey: ['events'] })
      await queryClient.invalidateQueries({ queryKey: ['audit', activeId] })
    },
  })

  const signMutation = useMutation({
    mutationFn: (input: SignEventInput) => api.signEvent(input),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: ['event', activeId] })
      await queryClient.invalidateQueries({ queryKey: ['events'] })
      await queryClient.invalidateQueries({ queryKey: ['audit', activeId] })
    },
  })

  const transitionMutation = useMutation({
    mutationFn: (input: TransitionEventInput) => api.transitionEvent(input),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: ['event', activeId] })
      await queryClient.invalidateQueries({ queryKey: ['events'] })
      await queryClient.invalidateQueries({ queryKey: ['audit', activeId] })
    },
  })

  const containmentMutation = useMutation({
    mutationFn: (input: CreateContainmentInput) => api.createContainmentAction(input),
    onSuccess: async () => {
      await queryClient.invalidateQueries({ queryKey: ['containment', activeId] })
      await queryClient.invalidateQueries({ queryKey: ['event', activeId] })
      await queryClient.invalidateQueries({ queryKey: ['audit', activeId] })
    },
  })

  const event = detailQuery.data
  const containments = containmentQuery.data ?? []
  const blockers = event === undefined ? [] : event.closure.blockers.map(blockerLabel)

  return (
    <div className="workbench-page">
      <nav className="event-list" aria-label={t('nav.events')}>
        {events.map((item) => (
          <button
            type="button"
            key={item.id}
            aria-current={item.id === activeId}
            onClick={() => setSelectedId(item.id)}
          >
            {item.title}
          </button>
        ))}
      </nav>

      <div className="workbench-detail">
        {eventsQuery.isPending && <p role="status">{t('workbench.loading')}</p>}
        {eventsQuery.isError && <p role="alert">{t('workbench.loadFailed')}</p>}
        {detailQuery.isError && <p role="alert">{t('workbench.detailFailed')}</p>}
        {events.length === 0 && eventsQuery.isSuccess && <p>{t('workbench.empty')}</p>}

        {event !== undefined && (
          <>
            <EventWorkbench
              event={event}
              onSave={async (input) => {
                await reviseMutation.mutateAsync({
                  eventId: event.id,
                  version: input.version,
                  description: input.description,
                  reasonForChange: input.reasonForChange,
                })
              }}
            />

            <section className="containment-list">
              <h3>{t('workbench.containment')}</h3>
              {containmentQuery.isError && <p role="alert">{t('workbench.containmentLoadFailed')}</p>}
              {containments.length === 0 && containmentQuery.isSuccess && <p>{t('workbench.noContainment')}</p>}
              {containments.map((action) => (
                <ContainmentPanel key={action.id} action={action} />
              ))}
              <ContainmentForm
                onSubmit={(input) => {
                  containmentMutation.mutate({ eventId: event.id, ...input })
                }}
              />
              {containmentMutation.isError && (
                <p role="alert">
                  {translateError(containmentMutation.error, 'workbench.containmentFailed')}
                </p>
              )}
            </section>

            <SignaturePanel
              actorType={actorType}
              blockers={blockers}
              onSign={async (input) => {
                await signMutation.mutateAsync({ eventId: event.id, ...input })
              }}
            />

            <TransitionPanel
              currentStatus={event.status}
              onTransition={(input) => {
                transitionMutation.mutate({ eventId: event.id, ...input })
              }}
            />
            {transitionMutation.isError && (
              <p role="alert">
                {translateError(transitionMutation.error, 'workbench.transitionFailed')}
              </p>
            )}

            <section className="audit-trail">
              <h3>{t('workbench.audit')}</h3>
              {auditQuery.isError && <p role="alert">{t('workbench.auditFailed')}</p>}
              {(auditQuery.data ?? []).length === 0 && auditQuery.isSuccess && <p>{t('workbench.noAudit')}</p>}
              <ul>
                {(auditQuery.data ?? []).map((entry) => (
                  <li key={entry.id}>
                    <span>{entry.action}</span>
                    <span>{t(`actor.${entry.actorKind}`)}</span>
                    <time dateTime={entry.occurredAt ?? undefined}>{formatDateTime(entry.occurredAt)}</time>
                    <code>{JSON.stringify(entry.payload)}</code>
                  </li>
                ))}
              </ul>
            </section>
          </>
        )}

        <CapaSection api={api} eventId={activeId} />
      </div>
    </div>
  )
}
