import { describe, expect, it } from 'vitest'
import { blockerLabel } from '@/features/events/closure'
import { eventStatuses, statusLabel } from '@/features/events/status'
import { i18n } from '@/shared/i18n'

describe('关闭阻断项文案', () => {
  it('resolves utility labels at call time and preserves original blocker details', async () => {
    expect(statusLabel('OPEN')).toBe('已受理')
    await i18n.changeLanguage('en')
    expect(statusLabel('OPEN')).toBe('Open')
    expect(eventStatuses.map(statusLabel)).toEqual([
      'AI drafted', 'Open', 'Containment in progress', 'Investigation',
      'CAPA in progress', 'Effectiveness review', 'Closed', 'Cancelled',
    ])
    expect(blockerLabel({ code: 'ABNORMAL_TEST', detail: '原始检验备注 <MICRO-01>' }))
      .toBe('Nonconforming test results (原始检验备注 <MICRO-01>)')
    expect(blockerLabel({ code: 'SOMETHING_NEW', detail: null })).toBe('Blocker SOMETHING_NEW')
    await i18n.changeLanguage('zh-CN')
    expect(statusLabel('OPEN')).toBe('已受理')
    expect(blockerLabel({ code: 'ABNORMAL_TEST', detail: null })).toBe('存在不合格检验')
  })

  it('把后端阻断码翻译为可读文案', () => {
    expect(blockerLabel({ code: 'MISSING_TEST', detail: null })).toBe('缺少应检证据')
    expect(blockerLabel({ code: 'UNREVIEWED_TEST', detail: null })).toBe('检验结果未复核')
    expect(blockerLabel({ code: 'EXPIRED_TEST', detail: null })).toBe('检验结果已过期')
    expect(blockerLabel({ code: 'ABNORMAL_TEST', detail: null })).toBe('存在不合格检验')
    expect(blockerLabel({ code: 'STALE_EVIDENCE', detail: null })).toBe('来源证据已过期')
    expect(blockerLabel({ code: 'CONTAINMENT_PENDING', detail: null })).toBe('围堵尚未核实实际状态')
    expect(blockerLabel({ code: 'CONTAINMENT_FAILED', detail: null })).toBe('围堵执行失败')
    expect(blockerLabel({ code: 'SOURCE_SYNC_UNRECONCILED', detail: null })).toBe('同步运行未对账')
    expect(blockerLabel({ code: 'SOURCE_NEVER_SYNCED', detail: null })).toBe('源系统从未同步')
    expect(blockerLabel({ code: 'SOURCE_EVIDENCE_STALE', detail: null })).toBe('来源证据已断流')
    expect(blockerLabel({ code: 'SOURCE_CONTRACT_NOT_READY', detail: null })).toBe('源数据契约未达标')
  })

  it('附带明细时一并展示', () => {
    expect(blockerLabel({ code: 'ABNORMAL_TEST', detail: 'MICRO-01' })).toBe('存在不合格检验（MICRO-01）')
  })

  it('未知阻断码保留原始码', () => {
    expect(blockerLabel({ code: 'SOMETHING_NEW', detail: null })).toBe('阻断项 SOMETHING_NEW')
  })
})
