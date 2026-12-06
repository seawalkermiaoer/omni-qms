import { i18n } from '@/shared/i18n'
import type { EventStatus } from '@/shared/types'

export const eventStatuses: EventStatus[] = [
  'AI_DRAFTED',
  'OPEN',
  'CONTAINMENT_IN_PROGRESS',
  'INVESTIGATION',
  'CAPA_IN_PROGRESS',
  'EFFECTIVENESS_REVIEW',
  'CLOSED',
  'CANCELLED',
]

export function statusLabel(status: EventStatus): string {
  return i18n.t(`events.status.${status}`)
}
