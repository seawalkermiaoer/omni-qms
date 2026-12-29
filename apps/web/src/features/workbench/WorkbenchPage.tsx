import { useEffect, useRef, useState } from 'react'
import { Plus } from 'lucide-react'
import { useStandalone } from '@/shared/standalone'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { CustomSelect } from '@/components/ui/custom-select'
import { StructuredFields } from '@/components/ui/structured-fields'
import { formatDateTime, formatNumber, useTranslation } from '@/shared/i18n'
import { RecordDrawer } from '@/shared/components/RecordDrawer'
import { CapaSection } from '@/features/capa/CapaSection'
import { ContainmentPanel } from '@/features/containment/ContainmentPanel'
import { ContainmentForm } from '@/features/containment/ContainmentForm'
import { EventWorkbench, type EventWorkbenchDraft } from '@/features/events/EventWorkbench'
import { EventCreateForm } from '@/features/events/EventCreateForm'
import { SignaturePanel } from '@/features/events/SignaturePanel'
import { TransitionPanel } from '@/features/events/TransitionPanel'
import { blockerLabel } from '@/features/events/closure'
import { statusLabel } from '@/features/events/status'
import type { CreateEventFromSourceInput, QmsDataApi, ReviseEventInput, SignEventInput, TransitionEventInput } from '@/shared/api/data'
import type { ActorType, CreateContainmentInput, EventStatus } from '@/shared/types'

export interface WorkbenchPageProps {
  api: QmsDataApi
  actorType: ActorType
  mode?: 'workbench' | 'events'
}

type EventRibbonFilter = 'ALL' | 'BLOCKED' | 'AI_DRAFTED' | 'CAPA' | 'CLOSED'

function eventStageStep(status: EventStatus): number {
  switch (status) {
    case 'AI_DRAFTED':
    case 'OPEN':
      return 1
    case 'CONTAINMENT_IN_PROGRESS':
      return 2
    case 'INVESTIGATION':
      return 3
    case 'CAPA_IN_PROGRESS':
    case 'EFFECTIVENESS_REVIEW':
      return 4
    case 'CLOSED':
    case 'CANCELLED':
      return 5
  }
}

function severityStripeClass(severity: string): string {
  const upper = severity.trim().toUpperCase()
  if (upper === 'CRITICAL') return 'sev-stripe sev-stripe-critical'
  if (upper === 'MAJOR') return 'sev-stripe sev-stripe-major'
  if (upper === 'MINOR') return 'sev-stripe sev-stripe-minor'
  return 'sev-stripe'
}

export function WorkbenchPage({ api, actorType, mode = 'workbench' }: WorkbenchPageProps) {
  const { t } = useTranslation()
  const queryClient = useQueryClient()
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [addingEvent, setAddingEvent] = useState(false)
  const [addingContainment, setAddingContainment] = useState(false)
  const [ribbonFilter, setRibbonFilter] = useState<EventRibbonFilter>('ALL')
  const [searchQuery, setSearchQuery] = useState('')
  const [severityFilter, setSeverityFilter] = useState('ALL')
  const editorRef = useRef<EventWorkbenchDraft>(null)
  const mounted = useRef(true)
  useEffect(() => {
    mounted.current = true
    return () => { mounted.current = false }
  }, [])

  const { siteId } = useStandalone()
  useEffect(() => { setSelectedId(null) }, [siteId])
  const eventsQuery = useQuery({ queryKey: siteId ? ['events', siteId] : ['events'], queryFn: () => siteId ? api.listEvents(siteId) : api.listEvents() })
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
  const openEventsCount = events.filter((item) => item.status !== 'CLOSED' && item.status !== 'CANCELLED').length
  const blockedEventsCount = events.filter((item) => item.status !== 'CLOSED' && item.status !== 'CANCELLED' && !item.closure.isClear).length
  const closedEventsCount = events.filter((item) => item.status === 'CLOSED').length
  const draftStageCount = events.filter((item) => item.status === 'AI_DRAFTED').length
  const capaStageCount = events.filter((item) => item.status === 'CAPA_IN_PROGRESS' || item.status === 'EFFECTIVENESS_REVIEW').length

  const isLedger = mode === 'events'
  const severities = [...new Set(events.map((item) => item.severity.trim()).filter((value) => value !== ''))]
  const visibleEvents = isLedger
    ? events.filter((item) => {
        if (ribbonFilter === 'BLOCKED' && (item.status === 'CLOSED' || item.status === 'CANCELLED' || item.closure.isClear)) return false
        if (ribbonFilter === 'AI_DRAFTED' && item.status !== 'AI_DRAFTED') return false
        if (ribbonFilter === 'CAPA' && item.status !== 'CAPA_IN_PROGRESS' && item.status !== 'EFFECTIVENESS_REVIEW') return false
        if (ribbonFilter === 'CLOSED' && item.status !== 'CLOSED') return false
        if (severityFilter !== 'ALL' && item.severity !== severityFilter) return false
        const needle = searchQuery.trim().toLowerCase()
        if (needle !== '') {
          const hay = `${item.bizCode ?? ''} ${item.title} ${item.severity}`.toLowerCase()
          if (!hay.includes(needle)) return false
        }
        return true
      })
    : events

  const jumpToSection = (sectionId: string) => {
    document.getElementById(sectionId)?.scrollIntoView({ behavior: 'smooth', block: 'start' })
  }

  const eventListSection = (
    <section className="event-list-section precision-panel" aria-label={t('nav.events')}>
      <div className="record-list-toolbar">
        <h2>{t('nav.events')}</h2>
        <div className="record-list-tools">
          {eventsQuery.isSuccess && <span className="record-list-count">{t('records.count', { count: visibleEvents.length })}</span>}
          <Button type="button" size="sm" disabled={busy || !canCreateEvent || activeId !== null || addingEvent}
            title={!canCreateEvent ? t('events.create.agentDenied') : undefined}
            onClick={() => {
              if (!canCreateEvent || busy) return
              createMutation.reset()
              setAddingEvent(true)
            }}>
            <Plus aria-hidden="true" className="h-3.5 w-3.5" />
            {t('records.add')}
          </Button>
        </div>
      </div>

      {isLedger && (
        <div className="ledger-filter-bar">
          <div className="ledger-filter-inputs">
            <input
              type="search"
              className="ledger-search"
              aria-label={t('events.filter.searchPlaceholder')}
              placeholder={t('events.filter.searchPlaceholder')}
              value={searchQuery}
              onChange={(change) => setSearchQuery(change.target.value)}
            />
            <CustomSelect
              className="w-auto min-w-[140px]"
              ariaLabel={t('events.filter.severityAll')}
              value={severityFilter}
              onChange={(next) => setSeverityFilter(next)}
              options={[
                { value: 'ALL', label: t('events.filter.severityAll') },
                ...severities.map((value) => ({ value, label: value })),
              ]}
            />
          </div>
          {eventsQuery.isSuccess && (
            <span className="ledger-showing">{t('events.filter.showing', { shown: visibleEvents.length, total: events.length })}</span>
          )}
        </div>
      )}

      {isLedger && visibleEvents.length > 0 && (
        <div className="ledger-head-row" aria-hidden="true">
          <span>{t('events.col.code')}</span>
          <span>{t('events.col.title')}</span>
          <span>{t('events.col.progress')}</span>
          <span>{t('events.col.gate')}</span>
          <span>{t('events.col.version')}</span>
          <span />
        </div>
      )}

      {eventsQuery.isPending && <p role="status" className="precision-panel-body">{t('workbench.loading')}</p>}
      {eventsQuery.isError && <p role="alert" className="precision-panel-body">{t('workbench.loadFailed')}</p>}
      <nav className={`event-list${isLedger ? ' ledger-mode' : ''}`} aria-label={t('nav.events')}>
        {visibleEvents.length === 0 && eventsQuery.isSuccess && (
          <div className="precision-panel-body">
            <div className="record-list-empty">
              <span className="empty-illustration" aria-hidden="true">
                <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round"><path d="M12 3 4 6v6c0 5 8 9 8 9s8-4 8-9V6l-8-3Z" /><path d="m9 12 2 2 4-4" /></svg>
              </span>
              <p>{events.length === 0 ? t('records.empty') : t('events.filter.noMatch')}</p>
              {events.length === 0 && <small>{t('workbench.emptyHint')}</small>}
            </div>
          </div>
        )}
        {visibleEvents.map((item) => {
          const step = eventStageStep(item.status)
          const gateBlocked = item.status !== 'CLOSED' && item.status !== 'CANCELLED' && !item.closure.isClear
          return (
            <button
              type="button"
              key={item.id}
              aria-label={item.title}
              aria-current={item.id === activeId}
              disabled={busy || addingEvent}
              onClick={() => {
                setAddingContainment(false)
                setSelectedId(item.id)
              }}
            >
              {isLedger ? (
                <>
                  <span className="sev-cell" aria-hidden="true">
                    <span className={severityStripeClass(item.severity)} />
                    <span>
                      <span className="sev-code">{item.bizCode ?? item.id.slice(0, 8)}</span>
                      <span className="sev-tag">{item.severity}</span>
                    </span>
                  </span>
                  <span className="record-row-main">
                    <span className="record-row-title">{item.title}</span>
                    {item.traitRef !== null && <span className="record-row-code" aria-hidden="true">{item.traitRef}</span>}
                  </span>
                  <span className="mini-progress" aria-hidden="true">
                    <span className="mini-progress-bars">
                      {[1, 2, 3, 4, 5].map((index) => (
                        <i key={index} className={index < step ? 'done' : index === step ? (step === 5 ? 'done' : 'now') : ''} />
                      ))}
                    </span>
                    <span className="mini-progress-text">{statusLabel(item.status)}</span>
                  </span>
                  <span aria-hidden="true">
                    <span className={`gate-pill ${gateBlocked ? 'gate-pill-blocked' : 'gate-pill-clear'}`}>
                      {gateBlocked
                        ? t('events.gate.blocked', { count: item.closure.blockers.length })
                        : t('events.gate.clear')}
                    </span>
                  </span>
                  <span className="record-row-meta" aria-hidden="true">v{formatNumber(item.version)}</span>
                  <svg className="record-row-chevron" aria-hidden="true" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round"><path d="m9 18 6-6-6-6" /></svg>
                </>
              ) : (
                <>
                  <span className="record-row-main">
                    <span className="record-row-title">{item.title}</span>
                    <span className="record-row-code" aria-hidden="true">
                      {item.bizCode ?? item.id.slice(0, 8)} · {item.severity} · v{formatNumber(item.version)}
                    </span>
                  </span>
                  <span className="record-row-end" aria-hidden="true">
                    {gateBlocked && (
                      <span className="gate-pill gate-pill-blocked">
                        {t('events.gate.blocked', { count: item.closure.blockers.length })}
                      </span>
                    )}
                    <span className={`status status-${item.status.toLowerCase()}`}>{statusLabel(item.status)}</span>
                    <svg className="record-row-chevron" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round"><path d="m9 18 6-6-6-6" /></svg>
                  </span>
                </>
              )}
            </button>
          )
        })}
      </nav>
    </section>
  )

  return (
    <div className="workbench-page">
      <p className="workbench-subtitle">
        {t(isLedger ? 'events.ledgerSubtitle' : 'workbench.cockpitSubtitle')}
      </p>

      {isLedger ? (
        <>
          <div className="status-ribbon" role="group" aria-label={t('workbench.kpi.summary')}>
            <button type="button" className="ribbon-tile" aria-pressed={ribbonFilter === 'ALL'} onClick={() => setRibbonFilter('ALL')}>
              <span>{t('events.filter.all')}</span><strong>{formatNumber(events.length)}</strong>
            </button>
            <button type="button" className="ribbon-tile" aria-pressed={ribbonFilter === 'BLOCKED'} onClick={() => setRibbonFilter('BLOCKED')}>
              <span>{t('events.filter.blocked')}</span><strong style={{ color: 'var(--blocked)' }}>{formatNumber(blockedEventsCount)}</strong>
            </button>
            <button type="button" className="ribbon-tile" aria-pressed={ribbonFilter === 'AI_DRAFTED'} onClick={() => setRibbonFilter('AI_DRAFTED')}>
              <span>{t('events.filter.draft')}</span><strong style={{ color: 'var(--warning)' }}>{formatNumber(draftStageCount)}</strong>
            </button>
            <button type="button" className="ribbon-tile" aria-pressed={ribbonFilter === 'CAPA'} onClick={() => setRibbonFilter('CAPA')}>
              <span>{t('events.filter.capa')}</span><strong style={{ color: 'var(--signal-text)' }}>{formatNumber(capaStageCount)}</strong>
            </button>
            <button type="button" className="ribbon-tile" aria-pressed={ribbonFilter === 'CLOSED'} onClick={() => setRibbonFilter('CLOSED')}>
              <span>{t('events.filter.closed')}</span><strong style={{ color: 'var(--verified)' }}>{formatNumber(closedEventsCount)}</strong>
            </button>
          </div>
          {eventListSection}
          <div className="workbench-detail">
            <CapaSection api={api} eventId={null} />
          </div>
        </>
      ) : (
        <>
          <section className="telemetry-grid" aria-label={t('workbench.kpi.summary')}>
            <div className="metric-card metric-card-blocked">
              <div className="metric-card-head">
                <span className="metric-label">{t('workbench.kpi.blockedEvents')}</span>
                <span className="gate-pill gate-pill-blocked" aria-hidden="true">{t('events.filter.blocked')}</span>
              </div>
              <span className="metric-val">{formatNumber(blockedEventsCount)}</span>
              <span className="metric-desc">{t('workbench.kpi.blockedEventsDesc')}</span>
            </div>
            <div className="metric-card metric-card-warning">
              <div className="metric-card-head">
                <span className="metric-label">{t('workbench.kpi.openEvents')}</span>
                <span className="status status-open" aria-hidden="true">{t('workbench.stage.active')}</span>
              </div>
              <span className="metric-val">{formatNumber(openEventsCount)}</span>
              <span className="metric-desc">{t('workbench.kpi.openEventsDesc')}</span>
            </div>
            <div className="metric-card">
              <div className="metric-card-head">
                <span className="metric-label">{t('workbench.kpi.totalEvents')}</span>
                <span className="record-list-count" aria-hidden="true">{formatNumber(draftStageCount)} {t('workbench.stage.draft')}</span>
              </div>
              <span className="metric-val">{formatNumber(events.length)}</span>
              <span className="metric-desc">{t('workbench.kpi.totalEventsDesc')}</span>
            </div>
            <div className="metric-card metric-card-verified">
              <div className="metric-card-head">
                <span className="metric-label">{t('workbench.kpi.closedEvents')}</span>
                <span className="gate-pill gate-pill-clear" aria-hidden="true">{t('workbench.stage.closed')}</span>
              </div>
              <span className="metric-val">{formatNumber(closedEventsCount)}</span>
              <span className="metric-desc">{t('workbench.kpi.closedEventsDesc')}</span>
            </div>
          </section>

          <div className="command-grid">
            {eventListSection}
            <div className="workbench-detail">
              <CapaSection api={api} eventId={null} />
            </div>
          </div>
        </>
      )}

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
            <div className="detail-stepper" aria-hidden="true">
              {([
                [1, 'events.step.draft'],
                [2, 'events.step.containment'],
                [3, 'events.step.investigation'],
                [4, 'events.step.capa'],
                [5, 'events.step.closed'],
              ] as const).map(([index, key]) => {
                const current = eventStageStep(event.status)
                const cls = index < current || (index === 5 && current === 5)
                  ? 'detail-step detail-step-done'
                  : index === current
                    ? 'detail-step detail-step-now'
                    : 'detail-step'
                return <div key={key} className={cls}>{t(key)}</div>
              })}
            </div>
            <div className="detail-jump-nav" aria-hidden="true">
              <button type="button" className="detail-jump-btn" onClick={() => jumpToSection('event-section-overview')}>{t('events.jump.overview')}</button>
              <button type="button" className="detail-jump-btn" onClick={() => jumpToSection('event-section-containment')}>{t('events.jump.containment')}</button>
              <button type="button" className="detail-jump-btn" onClick={() => jumpToSection('event-section-capa')}>{t('events.jump.capa')}</button>
              <button type="button" className="detail-jump-btn" onClick={() => jumpToSection('event-section-workflow')}>{t('events.jump.workflow')}</button>
              <button type="button" className="detail-jump-btn" onClick={() => jumpToSection('event-section-audit')}>{t('events.jump.audit')}</button>
            </div>
            <div id="event-section-overview">
              <EventWorkbench
                ref={editorRef}
                event={event}
                onSave={async (input) => {
                  await reviseMutation.mutateAsync({ eventId: event.id, ...input })
                }}
              />
            </div>
            <section id="event-section-containment" className="containment-list">
              <div className="record-list-toolbar">
                <h3>{t('workbench.containment')}</h3>
                <Button type="button" variant="outline" size="sm" disabled={busy} onClick={() => setAddingContainment(true)}>
                  <Plus aria-hidden="true" className="h-3.5 w-3.5" />
                  {t('records.add')}
                </Button>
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
            <div id="event-section-capa">
              <CapaSection api={api} eventId={event.id} />
            </div>
            <div id="event-section-workflow">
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
            </div>
            <section id="event-section-audit" className="audit-trail">
              <h3>{t('workbench.audit')}</h3>
              {auditQuery.isError && <p role="alert">{t('workbench.auditFailed')}</p>}
              {(auditQuery.data ?? []).length === 0 && auditQuery.isSuccess && <p>{t('workbench.noAudit')}</p>}
              <ul>
                {(auditQuery.data ?? []).map((entry) => {
                  const entries = Object.entries(entry.payload ?? {}).filter(
                    ([, value]) => value !== undefined && value !== null && value !== '',
                  )
                  return (
                    <li key={entry.id} className="flex flex-col gap-2">
                      <div className="flex w-full flex-wrap items-center justify-between gap-2">
                        <div className="flex flex-wrap items-center gap-2">
                          <Badge variant="accent" className="font-mono text-[11px]">{entry.action}</Badge>
                          <Badge variant="default" className="text-[11px]">{t(`actor.${entry.actorKind}`)}</Badge>
                        </div>
                        <time
                          dateTime={entry.occurredAt ?? undefined}
                          className="font-mono text-[11px] tabular-nums text-[var(--subtle)]"
                        >
                          {formatDateTime(entry.occurredAt)}
                        </time>
                      </div>
                      {entries.length > 0 && (
                        <div className="w-full">
                          <StructuredFields data={entry.payload ?? {}} compact showRawToggle />
                        </div>
                      )}
                    </li>
                  )
                })}
              </ul>
            </section>
          </fieldset>
        )}
      </RecordDrawer>
    </div>
  )
}
