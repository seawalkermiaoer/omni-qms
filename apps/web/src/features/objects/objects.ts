import type {
  ObjectContractSummary,
  ObjectRecord,
  ObjectTransition,
} from '@/shared/api/objects'

const BUSINESS_KEY_FIELDS: Record<string, string> = {
  TrainingRecord: 'employee_ref',
  InspectionSpec: 'spec_no',
  ComplianceParty: 'party_name',
  ProductReference: 'product_ref',
  LotGenealogy: 'lot_ref',
}

export function recordLabel(record: ObjectRecord): string {
  const field = BUSINESS_KEY_FIELDS[record.objectType] ?? 'title'
  const value = record.payload[field]
  return typeof value === 'string' && value.length > 0 ? value : record.id
}

export function availableTransitions(
  contract: ObjectContractSummary,
  status: string,
): ObjectTransition[] {
  return contract.transitions.filter((transition) => transition.from === status)
}

export class PayloadPatchError extends Error {
  constructor(readonly translationKey: 'objects.patchInvalidJson' | 'objects.patchMustBeObject') {
    super(translationKey)
    this.name = 'PayloadPatchError'
  }
}

export function parsePayloadPatch(text: string): Record<string, unknown> | undefined {
  const trimmed = text.trim()
  if (trimmed === '') return undefined
  let parsed: unknown
  try {
    parsed = JSON.parse(trimmed)
  } catch {
    throw new PayloadPatchError('objects.patchInvalidJson')
  }
  if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) {
    throw new PayloadPatchError('objects.patchMustBeObject')
  }
  return parsed as Record<string, unknown>
}
