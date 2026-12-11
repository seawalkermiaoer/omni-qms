import { useEffect, useRef, useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { formatDateTime, useTranslation } from '@/shared/i18n'
import { RecordDrawer } from '@/shared/components/RecordDrawer'
import { CapaSection } from '@/features/capa/CapaSection'
import { ContainmentPanel } from '@/features/containment/ContainmentPanel'
import { ContainmentForm } from '@/features/containment/ContainmentForm'
import { EventWorkbench, type EventWorkbenchDraft } from '@/features/events/EventWorkbench'
import { EventCreateForm } from '@/features/events/EventCreateForm'
import { SignaturePanel } from '@/features/events/SignaturePanel'
import { TransitionPanel } from '@/features/events/TransitionPanel'
import { blockerLabel } from '@/features/events/closure'
import type { CreateEventFromSourceInput, QmsDataApi, ReviseEventInput, SignEventInput, TransitionEventInput } from '@/shared/api/data'
import type { ActorType, CreateContainmentInput } from '@/shared/types'

export interface WorkbenchPageProps {
  api: QmsDataApi
  actorType: ActorType
}

export function WorkbenchPage({ api, actorType }: WorkbenchPageProps) {
  const { t } = useTranslation()
  const queryClient = useQueryClient()
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [addingEvent, setAddingEvent] = useState(false)
  const [addingContainment, setAddingContainment] = useState(false)
  const editorRef = useRef<EventWorkbenchDraft>(null)
  const mounted = useRef(true)
  useEffect(() => {
    mounted.current = true
    return () => { mounted.current = false }
  }, [])

  const eventsQuery = useQuery({ queryKey: ['events'], queryFn: () => api.listEvents() })
  const events = eventsQuery.data ?? []
  const activeId = selectedId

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

  async function refreshEvent(eventId: string, submitted = false) {
    if (!mounted.current) return
    await queryClient.cancelQueries({ queryKey: ['event', eventId] })
    if (!mounted.current) return
    const updated = await api.getEvent(eventId)
    if (!mounted.current) return
    editorRef.current?.rebase(updated, submitted)
    queryClient.setQueryData(['event', eventId], updated)
    await Promise.all([
      queryClient.invalidateQueries({ queryKey: ['events'] }),
      queryClient.invalidateQueries({ queryKey: ['audit', eventId] }),
    ])
  }

  const createMutation = useMutation({
    mutationFn: (input: CreateEventFromSourceInput) => api.createEventFromSource(input),
    onSuccess: async () => {
      await queryClient.cancelQueries({ queryKey: ['events'] })
      await queryClient.invalidateQueries({ queryKey: ['events'] })
    },
  })
  const reviseMutation = useMutation({
    mutationFn: (input: ReviseEventInput) => api.reviseEvent(input),
    onSuccess: (_, input) => refreshEvent(input.eventId, true),
  })
  const signMutation = useMutation({
    mutationFn: (input: SignEventInput) => api.signEvent(input),
    onSuccess: (_, input) => refreshEvent(input.eventId),
  })
  const transitionMutation = useMutation({
    mutationFn: (input: TransitionEventInput) => api.transitionEvent(input),
    onSuccess: (_, input) => refreshEvent(input.eventId),
  })
  const containmentMutation = useMutation({
    mutationFn: (input: CreateContainmentInput) => api.createContainmentAction(input),
    onSuccess: async (_, input) => {
      await Promise.all([
        queryClient.invalidateQueries({ queryKey: ['containment', input.eventId] }),
        refreshEvent(input.eventId),
      ])
    },
  })

  const event = detailQuery.data
  const containments = containmentQuery.data ?? []
  const blockers = event === undefined ? [] : event.closure.blockers.map(blockerLabel)
  const busy = createMutation.isPending || reviseMutation.isPending || signMutation.isPending
    || transitionMutation.isPending || containmentMutation.isPending
  const canCreateEvent = actorType === 'HUMAN' || actorType === 'SYSTEM'
  const eventKey = event === undefined ? activeId ?? 'none' : `${event.id}:v${event.version}`

  return (
    <div className="workbench-page">
      <section className="event-list-section" aria-label={t('nav.events')}>
        <div className="record-list-toolbar">
          <h2>{t('nav.events')}</h2>
          <button type="button" disabled={busy || !canCreateEvent || activeId !== null || addingEvent}
            title={!canCreateEvent ? t('events.create.agentDenied') : undefined}
            onClick={() => {
              if (!canCreateEvent || busy) return
              createMutation.reset()
              setAddingEvent(true)
            }}>
            {t('records.add')}
          </button>
        </div>
        {eventsQuery.isPending && <p role="status">{t('workbench.loading')}</p>}
        {eventsQuery.isError && <p role="alert">{t('workbench.loadFailed')}</p>}
        <nav className="event-list" aria-label={t('nav.events')}>
          {events.length === 0 && eventsQuery.isSuccess && <div className="record-list-empty"><p>{t('records.empty')}</p></div>}
          {events.map((item) => (
            <button
              type="button"
              key={item.id}
              aria-current={item.id === activeId}
              disabled={busy || addingEvent}
              onClick={() => {
                setAddingContainment(false)
                setSelectedId(item.id)
              }}
            >
              {item.title}
            </button>
          ))}
        </nav>
      </section>

      <div className="workbench-detail">
        <CapaSection api={api} eventId={null} />
      </div>

      <RecordDrawer
        open={addingEvent}
        title={`${t('records.add')} · ${t('nav.events')}`}
        busy={createMutation.isPending}
        onClose={() => {
          if (createMutation.isPending) return
          setAddingEvent(false)
          createMutation.reset()
        }}
      >
        {addingEvent && <EventCreateForm
          actorType={actorType}
          busy={createMutation.isPending}
          onSubmit={async (input) => {
            if (!canCreateEvent) return
            await createMutation.mutateAsync(input)
            setAddingEvent(false)
            setSelectedId(null)
            createMutation.reset()
          }}
        />}
      </RecordDrawer>

      <RecordDrawer
        open={activeId !== null}
        onClose={() => {
          if (busy) return
          setSelectedId(null)
        }}
        title={`${t('records.edit')} · ${event?.title ?? t('nav.events')}`}
        busy={busy}
      >
        {detailQuery.isPending && <p role="status">{t('workbench.loading')}</p>}
        {detailQuery.isError && <p role="alert">{t('workbench.detailFailed')}</p>}
        {event !== undefined && (
          <fieldset className="workbench-detail" key={event.id} disabled={busy}>
            <EventWorkbench
              ref={editorRef}
              event={event}
              onSave={async (input) => {
                await reviseMutation.mutateAsync({ eventId: event.id, ...input })
              }}
            />
            <section className="containment-list">
              <div className="record-list-toolbar">
                <h3>{t('workbench.containment')}</h3>
                <button type="button" disabled={busy} onClick={() => setAddingContainment(true)}>
                  {t('records.add')}
                </button>
              </div>
              {containmentQuery.isError && <p role="alert">{t('workbench.containmentLoadFailed')}</p>}
              {containments.length === 0 && containmentQuery.isSuccess && <p>{t('records.empty')}</p>}
              {containments.map((action) => <ContainmentPanel key={action.id} action={action} />)}
              <RecordDrawer open={addingContainment} onClose={() => setAddingContainment(false)}
                title={`${t('records.add')} · ${t('workbench.containment')}`} busy={containmentMutation.isPending}>
                {addingContainment && <ContainmentForm
                  key={`containment:${eventKey}`}
                  draftScope={`containment:event:${eventKey}:new`}
                  onSubmit={async (input) => {
                    await containmentMutation.mutateAsync({ eventId: event.id, ...input })
                    setAddingContainment(false)
                  }}
                />}
              </RecordDrawer>
            </section>
            <CapaSection api={api} eventId={event.id} />
            <SignaturePanel
              draftScope={`event:${event.id}:signature`}
              actorType={actorType}
              blockers={blockers}
              onSign={async (input) => {
                await signMutation.mutateAsync({ eventId: event.id, ...input })
              }}
            />
            <TransitionPanel
              currentStatus={event.status}
              draftScope={`event:${event.id}:transition:${event.status}`}
              onTransition={async (input) => {
                await transitionMutation.mutateAsync({ eventId: event.id, ...input })
              }}
            />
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
          </fieldset>
        )}
      </RecordDrawer>
    </div>
  )
}
