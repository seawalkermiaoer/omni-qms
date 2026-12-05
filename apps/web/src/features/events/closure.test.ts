import { describe, expect, it } from 'vitest'
import { blockerLabel } from '@/features/events/closure'

describe('关闭阻断项文案', () => {
  it('把后端阻断码翻译为可读文案', () => {
    expect(blockerLabel({ code: 'MISSING_TEST', detail: null })).toBe('缺少应检证据')
    expect(blockerLabel({ code: 'UNREVIEWED_TEST', detail: null })).toBe('检验结果未复核')
    expect(blockerLabel({ code: 'EXPIRED_TEST', detail: null })).toBe('检验结果已过期')
    expect(blockerLabel({ code: 'ABNORMAL_TEST', detail: null })).toBe('存在不合格检验')
    expect(blockerLabel({ code: 'STALE_EVIDENCE', detail: null })).toBe('来源证据已过期')
    expect(blockerLabel({ code: 'CONTAINMENT_PENDING', detail: null })).toBe('围堵尚未核实实际状态')
    expect(blockerLabel({ code: 'CONTAINMENT_FAILED', detail: null })).toBe('围堵执行失败')
  })

  it('附带明细时一并展示', () => {
    expect(blockerLabel({ code: 'ABNORMAL_TEST', detail: 'MICRO-01' })).toBe('存在不合格检验（MICRO-01）')
  })

  it('未知阻断码保留原始码', () => {
    expect(blockerLabel({ code: 'SOMETHING_NEW', detail: null })).toBe('阻断项 SOMETHING_NEW')
  })
})
