import type { ApiClient } from '@/shared/api/client'
import {
  objectContractListWireSchema,
  objectRecordListWireSchema,
  objectRecordWireSchema,
} from '@/shared/api/wire'

export interface ObjectTransition {
  from: string
  to: string
  action: string
  requiresSignature: boolean
  signingMeaning: string | null
}

export interface ObjectContractSummary {
  name: string
  description: string
  workflowStatus: string
  ownership: 'QMS_OWNED' | 'SOURCE_OWNED'
  createAction: string
  sourceSystems: string[]
  states: string[]
  initialState: string
  transitions: ObjectTransition[]
  requiredFields: string[]
}

export interface ObjectLinkedRef {
  objectType: string
  id: string
}

export interface ObjectRecordRevision {
  version: number
  status: string
  payload: Record<string, unknown>
  reason: string
  changedByKind: string
  createdAt: string
}

export interface ObjectSignature {
  id: string
  objectVersion: number
  signerKind: string
  signingMeaning: string
  recordDigest: string
  signedAt: string
}

export interface ObjectRecord {
  id: string
  objectType: string
  status: string
  version: number
  payload: Record<string, unknown>
  linkedRefs: ObjectLinkedRef[]
  sourceSystem: string | null
  sourceRecordRef: string | null
  createdByKind: string
  revisions: ObjectRecordRevision[]
  signatures: ObjectSignature[]
}

export interface CreateObjectRecordInput {
  objectType: string
  payload: Record<string, unknown>
}

export interface ReviseObjectRecordInput {
  objectType: string
  recordId: string
  version: number
  reason: string
  payloadPatch?: Record<string, unknown>
  linkedRefs?: ObjectLinkedRef[]
}

export interface TransitionObjectRecordInput {
  objectType: string
  recordId: string
  toState: string
  reason: string
  payloadPatch?: Record<string, unknown>
}

export interface EsignObjectRecordInput {
  objectType: string
  recordId: string
  password: string
  signingMeaning: string
  toState: string
  reason: string
  payloadPatch?: Record<string, unknown>
}

export interface ObjectsApi {
  listContracts(): Promise<ObjectContractSummary[]>
  listRecords(objectType: string, siteId?: string): Promise<ObjectRecord[]>
  getRecord(objectType: string, recordId: string): Promise<ObjectRecord>
  createRecord(input: CreateObjectRecordInput): Promise<ObjectRecord>
  reviseRecord(input: ReviseObjectRecordInput): Promise<ObjectRecord>
  transitionRecord(input: TransitionObjectRecordInput): Promise<ObjectRecord>
  esignRecord(input: EsignObjectRecordInput): Promise<ObjectRecord>
}

function newIdempotencyKey(): string {
  return crypto.randomUUID()
}

function mapRecord(wire: ReturnType<typeof objectRecordWireSchema.parse>): ObjectRecord {
  return {
    id: wire.id,
    objectType: wire.object_type,
    status: wire.status,
    version: wire.version,
    payload: wire.payload,
    linkedRefs: wire.linked_refs.map((ref) => ({ objectType: ref.object_type, id: ref.id })),
    sourceSystem: wire.source_system ?? null,
    sourceRecordRef: wire.source_record_ref ?? null,
    createdByKind: wire.created_by_kind,
    revisions: (wire.revisions ?? []).map((revision) => ({
      version: revision.version,
      status: revision.status,
      payload: revision.payload,
      reason: revision.reason,
      changedByKind: revision.changed_by_kind,
      createdAt: revision.created_at,
    })),
    signatures: (wire.signatures ?? []).map((signature) => ({
      id: signature.id,
      objectVersion: signature.object_version,
      signerKind: signature.signer_kind,
      signingMeaning: signature.signing_meaning,
      recordDigest: signature.record_digest,
      signedAt: signature.signed_at,
    })),
  }
}

export function createObjectsApi(client: ApiClient): ObjectsApi {
  return {
    async listContracts() {
      const body = await client.request('/api/v1/objects', {
        method: 'GET',
        schema: objectContractListWireSchema,
      })
      return body.items.map((item) => ({
        name: item.name,
        description: item.description,
        workflowStatus: item.workflow_status,
        ownership: item.ownership,
        createAction: item.create_action,
        sourceSystems: item.source_systems,
        states: item.states,
        initialState: item.initial_state,
        transitions: item.transitions.map((transition) => ({
          from: transition.from,
          to: transition.to,
          action: transition.action,
          requiresSignature: transition.requires_signature,
          signingMeaning: transition.signing_meaning ?? null,
        })),
        requiredFields: item.required_fields,
      }))
    },

    async listRecords(objectType, siteId) {
      const body = await client.request(`/api/v1/objects/${objectType}/records?limit=200${siteId ? `&site_id=${encodeURIComponent(siteId)}` : ''}`, {
        method: 'GET',
        schema: objectRecordListWireSchema,
      })
      return body.items.map(mapRecord)
    },

    async getRecord(objectType, recordId) {
      const wire = await client.request(`/api/v1/objects/${objectType}/records/${recordId}`, {
        method: 'GET',
        schema: objectRecordWireSchema,
      })
      return mapRecord(wire)
    },

    async createRecord(input) {
      const wire = await client.request(`/api/v1/objects/${input.objectType}/records`, {
        method: 'POST',
        idempotencyKey: newIdempotencyKey(),
        body: { ...input.payload, dry_run: false },
        schema: objectRecordWireSchema,
      })
      return mapRecord(wire)
    },

    async reviseRecord(input) {
      const body: Record<string, unknown> = { reason: input.reason, dry_run: false }
      if (input.payloadPatch !== undefined) body.payload_patch = input.payloadPatch
      if (input.linkedRefs !== undefined) {
        body.linked_refs = input.linkedRefs.map((ref) => ({
          object_type: ref.objectType,
          id: ref.id,
        }))
      }
      const wire = await client.request(
        `/api/v1/objects/${input.objectType}/records/${input.recordId}`,
        {
          method: 'PATCH',
          idempotencyKey: newIdempotencyKey(),
          ifMatch: `"${input.version}"`,
          body,
          schema: objectRecordWireSchema,
        },
      )
      return mapRecord(wire)
    },

    async transitionRecord(input) {
      const body: Record<string, unknown> = {
        to_state: input.toState,
        reason: input.reason,
        dry_run: false,
      }
      if (input.payloadPatch !== undefined) body.payload_patch = input.payloadPatch
      const wire = await client.request(
        `/api/v1/objects/${input.objectType}/records/${input.recordId}/transition`,
        { method: 'POST', idempotencyKey: newIdempotencyKey(), body, schema: objectRecordWireSchema },
      )
      return mapRecord(wire)
    },

    async esignRecord(input) {
      const body: Record<string, unknown> = {
        password: input.password,
        signing_meaning: input.signingMeaning,
        to_state: input.toState,
        reason: input.reason,
        dry_run: false,
      }
      if (input.payloadPatch !== undefined) body.payload_patch = input.payloadPatch
      const wire = await client.request(
        `/api/v1/objects/${input.objectType}/records/${input.recordId}/esign`,
        { method: 'POST', idempotencyKey: newIdempotencyKey(), body, schema: objectRecordWireSchema },
      )
      return mapRecord(wire)
    },
  }
}
