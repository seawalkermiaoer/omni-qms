import type { ClosureBlocker } from '@/shared/types'

const labels: Record<string, string> = {
  MISSING_TEST: '缺少应检证据',
  UNREVIEWED_TEST: '检验结果未复核',
  EXPIRED_TEST: '检验结果已过期',
  ABNORMAL_TEST: '存在不合格检验',
  STALE_EVIDENCE: '来源证据已过期',
  CONTAINMENT_PENDING: '围堵尚未核实实际状态',
  CONTAINMENT_FAILED: '围堵执行失败',
}

export function blockerLabel(blocker: ClosureBlocker): string {
  const base = labels[blocker.code] ?? `阻断项 ${blocker.code}`
  return blocker.detail === null ? base : `${base}（${blocker.detail}）`
}
