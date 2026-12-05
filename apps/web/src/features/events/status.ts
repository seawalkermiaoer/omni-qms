import type { EventStatus } from '@/shared/types'

export const eventStatuses: EventStatus[] = [
  'AI_DRAFTED',
  'OPEN',
  'CONTAINMENT_IN_PROGRESS',
  'INVESTIGATION',
  'CAPA_IN_PROGRESS',
  'EFFECTIVENESS_REVIEW',
  'CLOSED',
]

const labels: Record<EventStatus, string> = {
  AI_DRAFTED: 'AI 起草',
  OPEN: '已受理',
  CONTAINMENT_IN_PROGRESS: '围堵中',
  INVESTIGATION: '调查中',
  CAPA_IN_PROGRESS: 'CAPA 执行中',
  EFFECTIVENESS_REVIEW: '有效性评审',
  CLOSED: '已关闭',
}

export function statusLabel(status: EventStatus): string {
  return labels[status]
}
