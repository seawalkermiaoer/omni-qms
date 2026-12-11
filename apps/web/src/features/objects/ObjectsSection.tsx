import { useRef, useState } from 'react'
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

export interface ObjectsSectionProps {
  api: ObjectsApi
  objectType?: string
}

export function ObjectsSection({ api, objectType: boundType }: ObjectsSectionProps) {
  const { t } = useTranslation()
  const typeLabel = (name: string) => t(`objectTypes.${name}`, { defaultValue: name })
  const statusLabel = (status: string) => t(`objects.status.${status}`, { defaultValue: status })
  const meaningLabel = (meaning: string) => t(`objects.meaning.${meaning}`, { defaultValue: meaning })
  const actorLabel = (kind: string) => t(`objects.actor.${kind}`, { defaultValue: kind })
  const queryClient = useQueryClient()
  const [selectedType, setSelectedType] = useState<string | null>(null)
  const [selectedRecordId, setSelectedRecordId] = useState<string | null>(null)
  const [createOpen, setCreateOpen] = useState(false)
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
    queryKey: ['object-records', objectType],
    queryFn: () => api.listRecords(objectType as string),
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
      api.createRecord({ objectType: objectType as string, payload }),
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

  return (
    <section className="objects-section">
      <h2>{boundType === undefined ? t('objects.title') : typeLabel(boundType)}</h2>

      {contractsQuery.isPending && <p role="status">{t('objects.contractsLoading')}</p>}
      {contractsQuery.isError && (
        <div role="alert">
          <p>{t('objects.contractsError')}</p>
          <p>{translateError(contractsQuery.error, 'objects.contractsError')}</p>
          <button type="button" disabled={busy} onClick={() => void contractsQuery.refetch()}>{t('objects.retry')}</button>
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
          <button
            type="button"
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
          </button>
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
              <button type="button" disabled={busy} onClick={() => { setError(null); setCreateOpen(true) }}>
                <span aria-hidden="true">＋ </span>{t('records.add')}
              </button>
            </div>}
          </div>
          {contract.ownership === 'QMS_OWNED' ? (
            <RecordDrawer open={createOpen} onClose={() => { if (busy) return; createDraft.reset(); setCreateOpen(false) }}
              title={t('objects.createTitle', { type: typeLabel(contract.name) })} busy={busy}>
              <form className="object-create" data-draft-form onSubmit={(event) => { event.preventDefault(); submitCreate() }}>
                {error !== null && <p role="alert">{translateError(error.cause, 'objects.operationError')}</p>}
                <fieldset disabled={busy}>
                  {createFields.map((field) => (
                    <div key={field}>
                      <label htmlFor={`object-field-${field}`}>{t(`objects.fields.${field}`, { defaultValue: field })}</label>
                      <input id={`object-field-${field}`} type="text" required value={createValues[field] ?? ''}
                        onChange={(event) => setCreateValues((current) => ({ ...current, [field]: event.target.value }))} />
                    </div>
                  ))}
                </fieldset>
                <div className="record-form-actions">
                  <DraftActions draft={createDraft} busy={busy} />
                  <button type="submit" disabled={busy}>{t('objects.create')}</button>
                </div>
              </form>
            </RecordDrawer>
          ) : (
            <p className="object-source-note">{t('objects.sourceNote', { systems: contract.sourceSystems.join(', ') })}</p>
          )}

          {recordsQuery.isPending && <p role="status">{t('objects.recordsLoading')}</p>}
          {recordsQuery.isError && (
            <div role="alert">
              <p>{t('objects.recordsError')}</p>
              <p>{translateError(recordsQuery.error, 'objects.recordsError')}</p>
              <button type="button" disabled={busy} onClick={() => void recordsQuery.refetch()}>{t('objects.retry')}</button>
            </div>
          )}
          <nav className="object-records" aria-label={t('objects.records', { type: typeLabel(contract.name) })}>
            {records.length === 0 && recordsQuery.isSuccess && <div className="record-list-empty"><p>{t('objects.noRecords')}</p></div>}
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
                <span className="record-row-meta" aria-hidden="true">{statusLabel(item.status)} · {t('objects.version', { version: formatNumber(item.version) })}</span>
                <svg aria-hidden="true" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8"><path d="m9 5 7 7-7 7" /></svg>
              </button>
            ))}
          </nav>

          <RecordDrawer open={recordId !== null} title={record ? recordLabel(record) : t('records.open')}
            busy={busy}
            onClose={() => { if (busy) return; operationDraft.reset(); linkDraft.reset(); setSelectedRecordId(null); setPendingSignature(null); setPassword(''); setError(null) }}>
            {detailQuery.isPending && <p role="status">{t('objects.detailLoading')}</p>}
            {detailQuery.isError && <div role="alert">
              <p>{t('objects.detailError')}</p>
              <p>{translateError(detailQuery.error, 'objects.detailError')}</p>
              <button type="button" disabled={busy} onClick={() => void detailQuery.refetch()}>{t('objects.retry')}</button>
            </div>}
            {error !== null && <p role="alert">{error.cause instanceof PayloadPatchError ? t(error.cause.translationKey) : translateError(error.cause, 'objects.operationError')}</p>}
          {record !== undefined && (
            <div className="object-record-detail">
              <p className="object-record-status">
                {t('objects.recordStatus', { status: statusLabel(record.status), version: formatNumber(record.version) })}
              </p>
              {record.sourceSystem !== null && (
                <p className="object-record-source">
                  {t('objects.recordSource', { system: record.sourceSystem, ref: record.sourceRecordRef ?? '' })}
                </p>
              )}
              <pre className="object-record-payload">{JSON.stringify(record.payload, null, 2)}</pre>

              <div className="object-actions" data-draft-form ref={editForm}>
                <label htmlFor="object-reason">{t('objects.reason')}</label>
                <input
                  id="object-reason"
                  type="text"
                  disabled={busy}
                  value={reason}
                  onChange={(event) => setReason(event.target.value)}
                />

                <label htmlFor="object-patch">{t('objects.patch')}</label>
                <textarea
                  id="object-patch"
                  disabled={busy}
                  value={patchText}
                  onChange={(event) => setPatchText(event.target.value)}
                />

                {transitions.map((transition) =>
                  transition.requiresSignature ? (
                    <button
                      type="button"
                      key={`${transition.from}-${transition.to}`}
                      disabled={busy}
                      onClick={() => {
                        setError(null)
                        setPendingSignature(transition)
                      }}
                    >
                      {t('objects.signTransition', { status: statusLabel(transition.to) })}
                    </button>
                  ) : (
                    <button
                      type="button"
                      key={`${transition.from}-${transition.to}`}
                      disabled={busy}
                      onClick={() => submitTransition(transition)}
                    >
                      {t('objects.transition', { status: statusLabel(transition.to) })}
                    </button>
                  ),
                )}
                <DraftActions draft={operationDraft} busy={busy} />
              </div>

              {pendingSignature !== null && (
                <div className="object-esign" data-draft-form ref={signatureForm}>
                  <p>
                    {t('objects.signPrompt', {
                      meaning: meaningLabel(pendingSignature.signingMeaning ?? ''),
                      status: statusLabel(pendingSignature.to),
                    })}
                  </p>
                  <label htmlFor="object-password">{t('objects.password')}</label>
                  <input
                    id="object-password"
                    type="password"
                    disabled={busy}
                    value={password}
                    onChange={(event) => setPassword(event.target.value)}
                  />
                  <button type="button" disabled={busy} onClick={submitSignature}>
                    {t('objects.confirmSignature')}
                  </button>
                  <button type="button" disabled={busy} onClick={() => { setPassword(''); setPendingSignature(null) }}>
                    {t('objects.cancelSignature')}
                  </button>
                </div>
              )}

              <div className="object-links" data-draft-form ref={linkForm}>
                <label htmlFor="object-link-type">{t('objects.linkType')}</label>
                <select
                  id="object-link-type"
                  disabled={busy}
                  value={linkType}
                  onChange={(event) => {
                    setLinkType(event.target.value)
                    setLinkRecordId('')
                  }}
                >
                  <option value="">{t('objects.choose')}</option>
                  {contracts.map((item) => (
                    <option key={item.name} value={item.name}>
                      {typeLabel(item.name)}
                    </option>
                  ))}
                </select>

                <label htmlFor="object-link-record">{t('objects.linkRecord')}</label>
                <select
                  id="object-link-record"
                  disabled={busy}
                  value={linkRecordId}
                  onChange={(event) => setLinkRecordId(event.target.value)}
                >
                  <option value="">{t('objects.choose')}</option>
                  {linkRecords.map((item) => (
                    <option key={item.id} value={item.id}>
                      {recordLabel(item)}
                    </option>
                  ))}
                </select>
                {linkType !== '' && linkRecordsQuery.isPending && (
                  <p role="status">{t('objects.linkRecordsLoading')}</p>
                )}
                {linkType !== '' && linkRecordsQuery.isError && (
                  <div role="alert">
                    <p>{t('objects.linkRecordsError')}</p>
                    <p>{translateError(linkRecordsQuery.error, 'objects.linkRecordsError')}</p>
                    <button type="button" disabled={busy} onClick={() => void linkRecordsQuery.refetch()}>{t('objects.retry')}</button>
                  </div>
                )}
                {linkType !== '' && linkRecordsQuery.isSuccess && linkRecords.length === 0 && (
                  <p>{t('objects.noLinkRecords')}</p>
                )}

                <button type="button" disabled={busy} onClick={submitLink}>
                  {t('objects.addLink')}
                </button>

                {record.linkedRefs.length > 0 && (
                  <ul aria-label={t('objects.linkedRecords')}>
                    {record.linkedRefs.map((ref) => (
                      <li key={`${ref.objectType}-${ref.id}`}>
                        {typeLabel(ref.objectType)} · {ref.id}
                      </li>
                    ))}
                  </ul>
                )}
                <DraftActions draft={linkDraft} busy={busy} />
              </div>

              <ul aria-label={t('objects.revisions')}>
                {record.revisions.map((revision) => (
                  <li key={revision.version}>
                    <span>{t('objects.version', { version: formatNumber(revision.version) })}</span>
                    <span>{statusLabel(revision.status)}</span>
                    <span>{revision.reason}</span>
                    <span>{actorLabel(revision.changedByKind)}</span>
                  </li>
                ))}
              </ul>

              <ul aria-label={t('objects.signatures')}>
                {record.signatures.map((signature) => (
                  <li key={signature.id}>
                    <span>{meaningLabel(signature.signingMeaning)}</span>
                    <span>{actorLabel(signature.signerKind)}</span>
                    <span>{t('objects.version', { version: formatNumber(signature.objectVersion) })}</span>
                    <code>{signature.recordDigest}</code>
                  </li>
                ))}
              </ul>
            </div>
          )}
          </RecordDrawer>
        </>
      )}
    </section>
  )
}
