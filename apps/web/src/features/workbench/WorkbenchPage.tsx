import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { AuditVerifyPanel } from '@/features/audit/AuditVerifyPanel'
import { AutoOqPanel } from '@/features/autooq/AutoOqPanel'
import { CapaSection } from '@/features/capa/CapaSection'
import { ContainmentPanel } from '@/features/containment/ContainmentPanel'
import { ContainmentForm } from '@/features/containment/ContainmentForm'
import { EventWorkbench } from '@/features/events/EventWorkbench'
import { SignaturePanel } from '@/features/events/SignaturePanel'
import { TransitionPanel } from '@/features/events/TransitionPanel'
import { blockerLabel } from '@/features/events/closure'
import { RecallSection } from '@/features/recalls/RecallSection'
import type { QmsDataApi, ReviseEventInput, SignEventInput, TransitionEventInput } from '@/shared/api/data'
import type { ActorType, CreateContainmentInput } from '@/shared/types'

export interface WorkbenchPageProps {
  api: QmsDataApi
  actorType: ActorType
}

export function WorkbenchPage({ api, actorType }: WorkbenchPageProps) {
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

  const verifyMutation = useMutation({ mutationFn: () => api.verifyAuditChain() })
  const autoOqMutation = useMutation({ mutationFn: () => api.runAutoOq() })

  const event = detailQuery.data
  const containments = containmentQuery.data ?? []
  const blockers = event === undefined ? [] : event.closure.blockers.map(blockerLabel)

  return (
    <div className="workbench-page">
      <nav className="event-list" aria-label="质量事件">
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
        {eventsQuery.isPending && <p>正在载入事件</p>}
        {eventsQuery.isError && <p role="alert">事件列表载入失败</p>}
        {events.length === 0 && !eventsQuery.isPending && <p>暂无质量事件</p>}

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
              <h3>围堵动作</h3>
              {containments.length === 0 && <p>暂无围堵动作</p>}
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
                  {containmentMutation.error instanceof Error
                    ? containmentMutation.error.message
                    : '发起围堵失败'}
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
                {transitionMutation.error instanceof Error
                  ? transitionMutation.error.message
                  : '状态流转失败'}
              </p>
            )}

            <section className="audit-trail">
              <h3>审计轨迹</h3>
              {auditQuery.isError && <p role="alert">审计轨迹载入失败</p>}
              {(auditQuery.data ?? []).length === 0 && !auditQuery.isError && <p>暂无审计记录</p>}
              <ul>
                {(auditQuery.data ?? []).map((entry) => (
                  <li key={entry.id}>
                    <span>{entry.action}</span>
                    <span>{entry.actorKind}</span>
                    <span>{entry.occurredAt ?? ''}</span>
                    <code>{JSON.stringify(entry.payload)}</code>
                  </li>
                ))}
              </ul>
            </section>
          </>
        )}

        <AuditVerifyPanel
          pending={verifyMutation.isPending}
          result={verifyMutation.data ?? null}
          onVerify={() => verifyMutation.mutate()}
        />

        <AutoOqPanel
          pending={autoOqMutation.isPending}
          report={autoOqMutation.data ?? null}
          onRun={() => autoOqMutation.mutate()}
        />

        <CapaSection api={api} eventId={activeId} />

        <RecallSection api={api} />
      </div>
    </div>
  )
}
