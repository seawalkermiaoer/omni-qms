import { useEffect, useRef, useState } from 'react'
import { useStandalone } from '@/shared/standalone'
import {
  ArrowRight,
  ChevronRight,
  Clock,
  Database,
  FileCheck2,
  GitCommitHorizontal,
  Inbox,
  KeyRound,
  Link2,
  PenTool,
  Plus,
  RefreshCw,
  ShieldCheck,
} from 'lucide-react'
import { RecordDrawer } from '@/shared/components/RecordDrawer'
import { DraftActions } from '@/shared/components/DraftActions'
import { useDraftState } from '@/shared/lib/useDraftState'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { formatNumber, translateError, useTranslation } from '@/shared/i18n'
import {
  availableTransitions,
  parsePayloadPatch,
  PayloadPatchError,
  recordLabel,
} from '@/features/objects/objects'
import type {
  ObjectLinkedRef,
  ObjectRecord,
  ObjectTransition,
  ObjectsApi,
} from '@/shared/api/objects'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Card, CardContent, CardHeader, CardTitle } from '@/components/ui/card'
import { CustomSelect } from '@/components/ui/custom-select'
import { KeyValuePatchEditor } from '@/components/ui/key-value-patch-editor'
import { Separator } from '@/components/ui/separator'
import { StructuredFields } from '@/components/ui/structured-fields'

export interface ObjectsSectionProps {
  api: ObjectsApi
  objectType?: string
}

function statusBadgeVariant(status: string): 'success' | 'warning' | 'destructive' | 'info' | 'default' {
  switch (status) {
    case 'EFFECTIVE':
    case 'QUALIFIED':
    case 'VERIFIED':
    case 'CLOSED':
    case 'ACTIVE':
    case 'APPROVED':
    case 'MITIGATED':
    case 'ACCEPTED':
      return 'success'
    case 'EXPIRED':
    case 'OBSOLETE':
    case 'REVOKED':
    case 'FAILED':
    case 'INEFFECTIVE':
      return 'destructive'
    case 'DRAFT':
    case 'UNDER_REVIEW':
    case 'ASSESSED':
    case 'PLANNED':
    case 'PENDING':
    case 'ASSIGNED':
    case 'AI_DRAFTED':
      return 'warning'
    case 'IN_PROGRESS':
    case 'REPORTED':
    case 'OPEN':
    case 'INVESTIGATION':
    case 'CAPTURED':
      return 'info'
    default:
      return 'default'
  }
}

export function ObjectsSection({ api, objectType: boundType }: ObjectsSectionProps) {
  const { t } = useTranslation()
  const { siteId } = useStandalone()
  const typeLabel = (name: string) => t(`objectTypes.${name}`, { defaultValue: name })
  const statusLabel = (status: string) => t(`objects.status.${status}`, { defaultValue: status })
  const meaningLabel = (meaning: string) => t(`objects.meaning.${meaning}`, { defaultValue: meaning })
  const actorLabel = (kind: string) => t(`objects.actor.${kind}`, { defaultValue: kind })
  const queryClient = useQueryClient()
  const [selectedType, setSelectedType] = useState<string | null>(null)
  const [selectedRecordId, setSelectedRecordId] = useState<string | null>(null)
  const [createOpen, setCreateOpen] = useState(false)
  useEffect(() => { setSelectedRecordId(null) }, [siteId])
  const [password, setPassword] = useState('')
  const [pendingSignature, setPendingSignature] = useState<ObjectTransition | null>(null)

  // Keep the cause, not translated text, so language changes update an existing error.
  const [error, setError] = useState<{ cause: unknown } | null>(null)

  const contractsQuery = useQuery({
    queryKey: ['object-contracts'],
    queryFn: () => api.listContracts(),
  })
  const contracts = contractsQuery.data ?? []
  // A bound business page must never silently display a different contract.
  const contract = boundType !== undefined
    ? contracts.find((item) => item.name === boundType) ?? null
    : contracts.find((item) => item.name === selectedType) ?? contracts[0] ?? null
  const objectType = contract?.name ?? null
  const [createValues, setCreateValues, createDraft] = useDraftState<Record<string, string>>(`objects:${objectType}:create`, {})

  const recordsQuery = useQuery({
    queryKey: siteId ? ['object-records', objectType, siteId] : ['object-records', objectType],
    queryFn: () => siteId ? api.listRecords(objectType as string, siteId) : api.listRecords(objectType as string),
    enabled: objectType !== null,
  })
  const records = recordsQuery.data ?? []
  const recordId =
    selectedRecordId !== null && records.some((item) => item.id === selectedRecordId)
      ? selectedRecordId
      : null

  const detailQuery = useQuery({
    queryKey: ['object-record', objectType, recordId],
    queryFn: () => api.getRecord(objectType as string, recordId as string),
    enabled: objectType !== null && recordId !== null,
  })
  const record = detailQuery.data
  const [operationValues, setOperationValues, operationDraft] = useDraftState(
    `objects:${objectType}:${recordId}:v${record?.version}:edit`,
    { reason: '', patchText: '' },
  )
  // Link selections are record-scoped; edits remain tied to the exact revision they modify.
  const [linkValues, setLinkValues, linkDraft] = useDraftState(
    `objects:${objectType}:${recordId}:link`,
    { linkType: '', linkRecordId: '' },
  )
  const { reason, patchText } = operationValues
  const { linkType, linkRecordId } = linkValues
  const setReason = (value: string) => setOperationValues((current) => ({ ...current, reason: value }))
  const setPatchText = (value: string) => setOperationValues((current) => ({ ...current, patchText: value }))
  const setLinkType = (value: string) => setLinkValues((current) => ({ ...current, linkType: value }))
  const setLinkRecordId = (value: string) => setLinkValues((current) => ({ ...current, linkRecordId: value }))
  const editForm = useRef<HTMLDivElement>(null)
  const linkForm = useRef<HTMLDivElement>(null)
  const signatureForm = useRef<HTMLDivElement>(null)
  function markClean(form: HTMLDivElement | null) {
    form?.dispatchEvent(new CustomEvent('qms-form-submitted', { bubbles: true }))
  }
  function cacheWrittenRecord(updated: ObjectRecord) {
    queryClient.setQueryData(['object-record', updated.objectType, updated.id], updated)
  }

  const linkRecordsQuery = useQuery({
    queryKey: ['object-records', linkType],
    queryFn: () => api.listRecords(linkType),
    enabled: linkType !== '',
  })
  const linkRecords = linkRecordsQuery.data ?? []

  async function refresh() {
    await queryClient.invalidateQueries({ queryKey: ['object-records'] })
    await queryClient.invalidateQueries({ queryKey: ['object-record'] })
  }

  const createMutation = useMutation({
    mutationFn: (payload: Record<string, unknown>) =>
      api.createRecord({ objectType: objectType as string, payload: siteId ? { ...payload, site_id: siteId } : payload }),
    onSuccess: async () => {
      setError(null)
      createDraft.clear()
      setCreateValues({})
      setCreateOpen(false)
      setSelectedRecordId(null)
      await refresh()
    },
    onError: (cause) => setError({ cause }),
  })

  const transitionMutation = useMutation({
    mutationFn: (transition: ObjectTransition) => {
      const payloadPatch = parsePayloadPatch(patchText)
      return api.transitionRecord({
        objectType: objectType as string,
        recordId: recordId as string,
        toState: transition.to,
        reason: reason.trim() === '' ? 'transition' : reason.trim(),
        ...(payloadPatch === undefined ? {} : { payloadPatch }),
      })
    },
    onSuccess: async (updated) => {
      if (updated.objectType !== objectType || updated.id !== recordId) return
      setError(null)
      operationDraft.clear()
      setOperationValues({ reason: '', patchText: '' })
      markClean(editForm.current)
      cacheWrittenRecord(updated)
      await refresh()
    },
    onError: (cause) => setError({ cause }),
  })

  const esignMutation = useMutation({
    mutationFn: (transition: ObjectTransition) => {
      const payloadPatch = parsePayloadPatch(patchText)
      return api.esignRecord({
        objectType: objectType as string,
        recordId: recordId as string,
        password,
        signingMeaning: transition.signingMeaning as string,
        toState: transition.to,
        reason: reason.trim() === '' ? 'signed' : reason.trim(),
        ...(payloadPatch === undefined ? {} : { payloadPatch }),
      })
    },
    onSuccess: async (updated) => {
      if (updated.objectType !== objectType || updated.id !== recordId) return
      setError(null)
      setPendingSignature(null)
      setPassword('')
      operationDraft.clear()
      setOperationValues({ reason: '', patchText: '' })
      markClean(editForm.current)
      markClean(signatureForm.current)
      cacheWrittenRecord(updated)
      await refresh()
    },
    onError: (cause) => setError({ cause }),
  })

  const linkMutation = useMutation({
    mutationFn: (refs: ObjectLinkedRef[]) =>
      api.reviseRecord({
        objectType: objectType as string,
        recordId: recordId as string,
        version: record?.version ?? 1,
        reason: 'link a related record',
        linkedRefs: refs,
      }),
    onMutate: () => ({ editDraft: operationDraft, links: linkDraft }),
    onSuccess: async (updated, _refs, context) => {
      if (updated.objectType !== objectType || updated.id !== recordId) return
      setError(null)
      // Only this successful link response authorizes preserving edits at a new revision.
      context.editDraft.rebase(`objects:${updated.objectType}:${updated.id}:v${updated.version}:edit`)
      context.links.clear()
      setLinkValues({ linkType: '', linkRecordId: '' })
      markClean(linkForm.current)
      cacheWrittenRecord(updated)
      await refresh()
    },
    onError: (cause) => setError({ cause }),
  })

  const busy = createMutation.isPending || transitionMutation.isPending || esignMutation.isPending || linkMutation.isPending

  function submitCreate() {
    if (busy || contract === null) return
    const payload: Record<string, unknown> = {}
    for (const field of createFields) {
      payload[field] = (createValues[field] ?? '').trim()
    }
    setError(null)
    createMutation.mutate(payload)
  }

  function submitLink() {
    if (busy || record === undefined || linkType === '' || linkRecordId === '') return
    const existing = record.linkedRefs
    if (existing.some((ref) => ref.objectType === linkType && ref.id === linkRecordId)) return
    setError(null)
    linkMutation.mutate([...existing, { objectType: linkType, id: linkRecordId }])
  }

  function submitTransition(transition: ObjectTransition) {
    if (busy) return
    setError(null)
    transitionMutation.mutate(transition)
  }

  function submitSignature() {
    if (busy || pendingSignature === null) return
    setError(null)
    esignMutation.mutate(pendingSignature)
  }

  const transitions =
    contract !== null && record !== undefined
      ? availableTransitions(contract, record.status)
      : []

  // The workflow owns the state, so a human never writes `status` into the payload.
  const createFields = contract?.requiredFields.filter((field) => field !== 'status') ?? []
  const isReadOnlySource = contract?.ownership === 'SOURCE_OWNED' && transitions.length === 0

  return (
    <section className="objects-section">
      <h2>{boundType === undefined ? t('objects.title') : typeLabel(boundType)}</h2>

      {contractsQuery.isPending && <p role="status">{t('objects.contractsLoading')}</p>}
      {contractsQuery.isError && (
        <div role="alert" className="flex flex-col gap-2">
          <p>{t('objects.contractsError')}</p>
          <p>{translateError(contractsQuery.error, 'objects.contractsError')}</p>
          <Button type="button" variant="outline" size="sm" disabled={busy} onClick={() => void contractsQuery.refetch()}>
            <RefreshCw aria-hidden="true" className="h-3.5 w-3.5" />
            {t('objects.retry')}
          </Button>
        </div>
      )}
      {contractsQuery.isSuccess && contract === null && (
        <p role="status">
          {boundType === undefined
            ? t('objects.noContracts')
            : t('objects.contractUnavailable', { type: typeLabel(boundType) })}
        </p>
      )}

      {boundType === undefined && <nav className="object-types" aria-label={t('objects.types')}>
        {contracts.map((item) => (
          <Button
            type="button"
            variant={item.name === objectType ? 'default' : 'outline'}
            size="xs"
            key={item.name}
            aria-current={item.name === objectType}
            disabled={busy}
            onClick={() => {
              setSelectedType(item.name)
              setSelectedRecordId(null)
              setCreateOpen(false)
              setPassword('')
              setPendingSignature(null)
              setError(null)
            }}
          >
            {typeLabel(item.name)}
          </Button>
        ))}
      </nav>}

      {contract !== null && (
        <>
          <p className="object-contract-description">
            {t(`objects.description.${contract.name}`, { defaultValue: t('objects.description.default') })}
          </p>

          <div className="record-list-toolbar">
            <span className="record-list-count">{t('records.count', { count: records.length })}</span>
            {contract.ownership === 'QMS_OWNED' && <div className="record-list-tools">
              {createDraft.hasDraft && <span className="draft-badge">{t('records.savedDraft')}</span>}
              <Button type="button" size="sm" disabled={busy} onClick={() => { setError(null); setCreateOpen(true) }}>
                <Plus aria-hidden="true" className="h-3.5 w-3.5" />
                {t('records.add')}
              </Button>
            </div>}
          </div>
          {contract.ownership === 'QMS_OWNED' ? (
            <RecordDrawer open={createOpen} onClose={() => { if (busy) return; createDraft.reset(); setCreateOpen(false) }}
              title={t('objects.createTitle', { type: typeLabel(contract.name) })} busy={busy}>
              <form className="object-create flex flex-col gap-4" data-draft-form onSubmit={(event) => { event.preventDefault(); submitCreate() }}>
                {error !== null && <p role="alert">{translateError(error.cause, 'objects.operationError')}</p>}
                <fieldset disabled={busy} className="grid gap-3">
                  {createFields.map((field) => (
                    <div key={field} className="flex flex-col gap-1.5">
                      <label htmlFor={`object-field-${field}`} className="block text-xs font-semibold text-[var(--slate)]">
                        {t(`objects.fields.${field}`, { defaultValue: field })}
                      </label>
                      <input
                        id={`object-field-${field}`}
                        type="text"
                        required
                        className="ui-compact-input"
                        value={createValues[field] ?? ''}
                        onChange={(event) => setCreateValues((current) => ({ ...current, [field]: event.target.value }))}
                      />
                    </div>
                  ))}
                </fieldset>
                <div className="record-form-actions">
                  <DraftActions draft={createDraft} busy={busy} />
                  <Button type="submit" size="sm" disabled={busy}>{t('objects.create')}</Button>
                </div>
              </form>
            </RecordDrawer>
          ) : (
            <div className="object-source-note flex items-center gap-2">
              <Database aria-hidden="true" className="h-3.5 w-3.5 shrink-0" />
              <span>{t('objects.sourceNote', { systems: contract.sourceSystems.join(', ') })}</span>
            </div>
          )}

          {recordsQuery.isPending && <p role="status">{t('objects.recordsLoading')}</p>}
          {recordsQuery.isError && (
            <div role="alert" className="flex flex-col gap-2">
              <p>{t('objects.recordsError')}</p>
              <p>{translateError(recordsQuery.error, 'objects.recordsError')}</p>
              <Button type="button" variant="outline" size="sm" disabled={busy} onClick={() => void recordsQuery.refetch()}>
                <RefreshCw aria-hidden="true" className="h-3.5 w-3.5" />
                {t('objects.retry')}
              </Button>
            </div>
          )}
          <nav className="object-records" aria-label={t('objects.records', { type: typeLabel(contract.name) })}>
            {records.length === 0 && recordsQuery.isSuccess && (
              <div className="record-list-empty">
                <Inbox aria-hidden="true" className="h-7 w-7 text-[var(--subtle)]" />
                <p>{t('objects.noRecords')}</p>
              </div>
            )}
            {records.map((item) => (
              <button
                type="button"
                key={item.id}
                aria-current={item.id === recordId}
                disabled={busy}
                onClick={() => {
                  setSelectedRecordId(item.id)
                  setPassword('')
                  setPendingSignature(null)
                  setError(null)
                }}
              >
                <span className="record-row-title">{recordLabel(item)}</span>
                <span className="record-row-end" aria-hidden="true">
                  <Badge variant={statusBadgeVariant(item.status)}>{statusLabel(item.status)}</Badge>
                  <span className="record-row-meta">{t('objects.version', { version: formatNumber(item.version) })}</span>
                  <ChevronRight aria-hidden="true" className="record-row-chevron h-4 w-4" />
                </span>
              </button>
            ))}
          </nav>

          <RecordDrawer open={recordId !== null} title={record ? recordLabel(record) : t('records.open')}
            busy={busy}
            onClose={() => { if (busy) return; operationDraft.reset(); linkDraft.reset(); setSelectedRecordId(null); setPendingSignature(null); setPassword(''); setError(null) }}>
            {detailQuery.isPending && <p role="status">{t('objects.detailLoading')}</p>}
            {detailQuery.isError && <div role="alert" className="flex flex-col gap-2">
              <p>{t('objects.detailError')}</p>
              <p>{translateError(detailQuery.error, 'objects.detailError')}</p>
              <Button type="button" variant="outline" size="sm" disabled={busy} onClick={() => void detailQuery.refetch()}>
                <RefreshCw aria-hidden="true" className="h-3.5 w-3.5" />
                {t('objects.retry')}
              </Button>
            </div>}
            {error !== null && <p role="alert" className="mb-3">{error.cause instanceof PayloadPatchError ? t(error.cause.translationKey) : translateError(error.cause, 'objects.operationError')}</p>}
          {record !== undefined && (
            <div className="object-record-detail flex flex-col gap-4">
              {/* Compact Header Meta Strip */}
              <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-[var(--rule)] bg-[var(--surface-subtle)] px-3.5 py-2.5">
                <Badge variant={statusBadgeVariant(record.status)} className="object-record-status text-xs">
                  {t('objects.recordStatus', { status: statusLabel(record.status), version: formatNumber(record.version) })}
                </Badge>
                {record.sourceSystem !== null && (
                  <Badge variant="info" className="object-record-source font-mono text-[11px]">
                    <Database aria-hidden="true" className="h-3 w-3" />
                    {t('objects.recordSource', { system: record.sourceSystem, ref: record.sourceRecordRef ?? '' })}
                  </Badge>
                )}
              </div>

              {/* Card 1: Structured Business Fields + Collapsed Raw JSON */}
              <Card>
                <CardHeader>
                  <CardTitle className="flex items-center gap-1.5">
                    <FileCheck2 aria-hidden="true" className="h-3.5 w-3.5 text-[var(--signal-bright)]" />
                    {t('objects.sectionDetails')}
                  </CardTitle>
                </CardHeader>
                <CardContent>
                  <StructuredFields
                    data={record.payload}
                    excludeKeys={['source_system', 'source_record_ref']}
                    rawClassName="object-record-payload"
                    disabled={busy}
                  />
                </CardContent>
              </Card>

              {/* Card 2: Workflow Transitions & Actions */}
              <Card>
                <CardHeader>
                  <CardTitle className="flex items-center gap-1.5">
                    <GitCommitHorizontal aria-hidden="true" className="h-3.5 w-3.5 text-[var(--signal-bright)]" />
                    {t('objects.sectionWorkflow')}
                  </CardTitle>
                  {isReadOnlySource && (
                    <Badge variant="outline" className="text-[10px]">
                      <ShieldCheck aria-hidden="true" className="h-3 w-3" />
                      {record.sourceSystem ?? 'SOURCE'}
                    </Badge>
                  )}
                </CardHeader>
                <CardContent className="flex flex-col gap-3.5">
                  {isReadOnlySource && (
                    <p className="m-0 rounded-lg border border-[var(--info-border)] bg-[var(--info-tint)] px-3 py-2 text-xs text-[var(--info)]">
                      {t('objects.readOnlySourceNotice')}
                    </p>
                  )}

                  <div className="object-actions flex flex-col gap-3" data-draft-form ref={editForm}>
                    <div className="flex flex-col gap-1.5">
                      <label htmlFor="object-reason" className="block text-xs font-semibold text-[var(--slate)]">
                        {t('objects.reason')}
                      </label>
                      <input
                        id="object-reason"
                        type="text"
                        disabled={busy}
                        placeholder={t('objects.reasonPlaceholder')}
                        className="ui-compact-input"
                        value={reason}
                        onChange={(event) => setReason(event.target.value)}
                      />
                    </div>

                    <KeyValuePatchEditor
                      id="object-patch"
                      value={patchText}
                      disabled={busy}
                      onChange={setPatchText}
                    />

                    <div className="record-form-actions">
                      <DraftActions draft={operationDraft} busy={busy} />
                      {transitions.length > 0 && (
                        <div className="flex flex-wrap items-center gap-2">
                          {transitions.map((transition) =>
                            transition.requiresSignature ? (
                              <Button
                                type="button"
                                size="sm"
                                key={`${transition.from}-${transition.to}`}
                                disabled={busy}
                                onClick={() => {
                                  setError(null)
                                  setPendingSignature(transition)
                                }}
                              >
                                <PenTool aria-hidden="true" className="h-3.5 w-3.5" />
                                {t('objects.signTransition', { status: statusLabel(transition.to) })}
                              </Button>
                            ) : (
                              <Button
                                type="button"
                                size="sm"
                                variant="secondary"
                                key={`${transition.from}-${transition.to}`}
                                disabled={busy}
                                onClick={() => submitTransition(transition)}
                              >
                                <ArrowRight aria-hidden="true" className="h-3.5 w-3.5" />
                                {t('objects.transition', { status: statusLabel(transition.to) })}
                              </Button>
                            ),
                          )}
                        </div>
                      )}
                    </div>
                  </div>

                  {pendingSignature !== null && (
                    <div className="object-esign flex flex-col gap-3" data-draft-form ref={signatureForm}>
                      <div className="flex items-center gap-2 text-xs font-semibold text-[var(--signal-text)]">
                        <KeyRound aria-hidden="true" className="h-3.5 w-3.5 shrink-0" />
                        <p className="m-0">
                          {t('objects.signPrompt', {
                            meaning: meaningLabel(pendingSignature.signingMeaning ?? ''),
                            status: statusLabel(pendingSignature.to),
                          })}
                        </p>
                      </div>
                      <div className="flex flex-col gap-1.5">
                        <label htmlFor="object-password" className="!m-0">
                          {t('objects.password')}
                        </label>
                        <input
                          id="object-password"
                          type="password"
                          disabled={busy}
                          className="ui-compact-input"
                          value={password}
                          onChange={(event) => setPassword(event.target.value)}
                        />
                      </div>
                      <div className="flex flex-wrap items-center justify-end gap-2 pt-1">
                        <Button type="button" variant="outline" size="sm" disabled={busy} onClick={() => { setPassword(''); setPendingSignature(null) }}>
                          {t('objects.cancelSignature')}
                        </Button>
                        <Button type="button" size="sm" disabled={busy} onClick={submitSignature}>
                          {t('objects.confirmSignature')}
                        </Button>
                      </div>
                    </div>
                  )}
                </CardContent>
              </Card>

              {/* Card 3: Linked Records */}
              <Card>
                <CardHeader>
                  <CardTitle className="flex items-center gap-1.5">
                    <Link2 aria-hidden="true" className="h-3.5 w-3.5 text-[var(--signal-bright)]" />
                    {t('objects.sectionLinks')}
                  </CardTitle>
                  <Badge variant="outline">{record.linkedRefs.length}</Badge>
                </CardHeader>
                <CardContent>
                  <div className="object-links flex flex-col gap-3" data-draft-form ref={linkForm}>
                    <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2">
                      <div className="flex flex-col gap-1.5">
                        <label htmlFor="object-link-type" className="block text-xs font-semibold text-[var(--slate)]">
                          {t('objects.linkType')}
                        </label>
                        <CustomSelect
                          id="object-link-type"
                          disabled={busy}
                          value={linkType}
                          onChange={(next) => {
                            setLinkType(next)
                            setLinkRecordId('')
                          }}
                          options={[
                            { value: '', label: t('objects.choose') },
                            ...contracts.map((item) => ({ value: item.name, label: typeLabel(item.name) })),
                          ]}
                        />
                      </div>

                      <div className="flex flex-col gap-1.5">
                        <label htmlFor="object-link-record" className="block text-xs font-semibold text-[var(--slate)]">
                          {t('objects.linkRecord')}
                        </label>
                        <CustomSelect
                          id="object-link-record"
                          disabled={busy}
                          value={linkRecordId}
                          onChange={(next) => setLinkRecordId(next)}
                          options={[
                            { value: '', label: t('objects.choose') },
                            ...linkRecords.map((item) => ({ value: item.id, label: recordLabel(item) })),
                          ]}
                        />
                      </div>
                    </div>

                    {linkType !== '' && linkRecordsQuery.isPending && (
                      <p role="status" className="text-xs text-[var(--muted)]">{t('objects.linkRecordsLoading')}</p>
                    )}
                    {linkType !== '' && linkRecordsQuery.isError && (
                      <div role="alert" className="flex flex-col gap-2">
                        <p>{t('objects.linkRecordsError')}</p>
                        <p>{translateError(linkRecordsQuery.error, 'objects.linkRecordsError')}</p>
                        <Button type="button" variant="outline" size="xs" disabled={busy} onClick={() => void linkRecordsQuery.refetch()}>
                          {t('objects.retry')}
                        </Button>
                      </div>
                    )}
                    {linkType !== '' && linkRecordsQuery.isSuccess && linkRecords.length === 0 && (
                      <p className="text-xs text-[var(--subtle)]">{t('objects.noLinkRecords')}</p>
                    )}

                    {record.linkedRefs.length > 0 ? (
                      <ul aria-label={t('objects.linkedRecords')} className="m-0 flex flex-wrap gap-2 p-0 list-none">
                        {record.linkedRefs.map((ref) => (
                          <li
                            key={`${ref.objectType}-${ref.id}`}
                            className="inline-flex items-center gap-1.5 rounded-md border border-[var(--rule)] bg-[var(--surface-subtle)] px-2.5 py-1 text-xs"
                          >
                            <Link2 aria-hidden="true" className="h-3 w-3 text-[var(--signal-bright)]" />
                            <span className="font-semibold text-[var(--ink)]">{typeLabel(ref.objectType)}</span>
                            <span className="font-mono text-[11px] text-[var(--subtle)]">· {ref.id}</span>
                          </li>
                        ))}
                      </ul>
                    ) : (
                      <p className="m-0 text-xs text-[var(--subtle)]">{t('objects.noLinkedRecords')}</p>
                    )}

                    <div className="record-form-actions">
                      <DraftActions draft={linkDraft} busy={busy} />
                      <Button type="button" variant="outline" size="sm" disabled={busy} onClick={submitLink}>
                        <Link2 aria-hidden="true" className="h-3.5 w-3.5" />
                        {t('objects.addLink')}
                      </Button>
                    </div>
                  </div>
                </CardContent>
              </Card>

              {/* Card 4: Revision Timeline & Electronic Signatures */}
              <Card>
                <CardHeader>
                  <CardTitle className="flex items-center gap-1.5">
                    <Clock aria-hidden="true" className="h-3.5 w-3.5 text-[var(--signal-bright)]" />
                    {t('objects.sectionHistory')}
                  </CardTitle>
                </CardHeader>
                <CardContent className="flex flex-col gap-4">
                  <div className="flex flex-col gap-2">
                    <h4 className="m-0 text-[11px] font-bold uppercase tracking-wider text-[var(--subtle)]">
                      {t('objects.revisions')}
                    </h4>
                    <ul aria-label={t('objects.revisions')} className="m-0 flex flex-col gap-2 p-0 list-none">
                      {record.revisions.map((revision) => (
                        <li
                          key={revision.version}
                          className="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-[var(--rule)] bg-[var(--surface-subtle)] px-3 py-2 text-xs"
                        >
                          <div className="flex flex-wrap items-center gap-2">
                            <Badge variant="outline" className="font-mono">{t('objects.version', { version: formatNumber(revision.version) })}</Badge>
                            <Badge variant={statusBadgeVariant(revision.status)}>{statusLabel(revision.status)}</Badge>
                            <span className="text-[var(--ink)]">{revision.reason}</span>
                          </div>
                          <Badge variant="default" className="text-[10px]">{actorLabel(revision.changedByKind)}</Badge>
                        </li>
                      ))}
                    </ul>
                  </div>

                  <Separator />

                  <div className="flex flex-col gap-2">
                    <h4 className="m-0 text-[11px] font-bold uppercase tracking-wider text-[var(--subtle)]">
                      {t('objects.signatures')}
                    </h4>
                    {record.signatures.length === 0 && (
                      <p className="m-0 text-xs text-[var(--subtle)]">{t('objects.noSignatures')}</p>
                    )}
                    <ul aria-label={t('objects.signatures')} className="m-0 flex flex-col gap-2 p-0 list-none">
                      {record.signatures.map((signature) => (
                        <li
                          key={signature.id}
                          className="rounded-lg border border-[var(--verified-border)] bg-[var(--verified-tint)] px-3 py-2 text-xs flex flex-col gap-1"
                        >
                          <div className="flex flex-wrap items-center gap-2">
                            <Badge variant="success">{meaningLabel(signature.signingMeaning)}</Badge>
                            <Badge variant="outline">{actorLabel(signature.signerKind)}</Badge>
                            <span className="font-mono text-[11px] text-[var(--muted)]">
                              {t('objects.version', { version: formatNumber(signature.objectVersion) })}
                            </span>
                          </div>
                          <code className="block truncate font-mono text-[11px] text-[var(--slate)]">
                            {signature.recordDigest}
                          </code>
                        </li>
                      ))}
                    </ul>
                  </div>
                </CardContent>
              </Card>
            </div>
          )}
          </RecordDrawer>
        </>
      )}
    </section>
  )
}
