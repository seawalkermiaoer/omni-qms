import { describe, expect, it } from 'vitest'

import { containmentListWireSchema, eventListWireSchema, eventWireSchema } from './wire'
import { eventStatuses, statusLabel } from '@/features/events/status'

const cancelledEvent = {
  id: '11111111-1111-1111-1111-111111111111',
  title: '证照过期的发现',
  description: '已由他人解除',
  severity: 'MAJOR',
  status: 'CANCELLED',
  version: 2,
  origin: 'DETERMINISTIC_RULE',
  created_by_kind: 'SYSTEM',
  closure_assessment: { is_clear: false, blockers: [] },
}

describe('已取消的质量事件', () => {
  it('列表必须能解析含已取消事件的响应', () => {
    const parsed = eventListWireSchema.parse({ items: [cancelledEvent] })
    expect(parsed.items[0]?.status).toBe('CANCELLED')
  })

  it('详情必须能解析已取消事件', () => {
    expect(eventWireSchema.parse(cancelledEvent).status).toBe('CANCELLED')
  })

  it('状态清单与中文标签必须覆盖已取消', () => {
    expect(eventStatuses).toContain('CANCELLED')
    expect(statusLabel('CANCELLED')).toBe('已取消')
  })
})

/**
 * 严重度与围堵动作类型在库里是自由文本，界面不得因为一个方案词表之外的值
 * 而让整张列表解析失败。
 */
describe('词表之外的服务端取值', () => {
  it('事件列表必须能解析方案词表之外的严重度', () => {
    const parsed = eventListWireSchema.parse({
      items: [{ ...cancelledEvent, severity: 'OBSERVATION' }],
    })
    expect(parsed.items[0]?.severity).toBe('OBSERVATION')
  })

  it('围堵列表必须能解析方案词表之外的动作类型', () => {
    const parsed = containmentListWireSchema.parse({
      items: [
        {
          id: '22222222-2222-2222-2222-222222222222',
          action_type: 'MARKET_WITHDRAWAL',
          target_source_system: 'WMS',
          target_ref: 'LOT-2026-0001',
          command_id: 'CMD-1',
          status: 'PENDING',
        },
      ],
    })
    expect(parsed.items[0]?.action_type).toBe('MARKET_WITHDRAWAL')
  })
})
