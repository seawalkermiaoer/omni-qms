import { i18n } from '@/shared/i18n'
import type { ClosureBlocker } from '@/shared/types'

export function blockerLabel(blocker: ClosureBlocker): string {
  const base = i18n.t(`events.blocker.${blocker.code}`, {
    defaultValue: i18n.t('events.blocker.unknown', { code: blocker.code }),
  })
  return blocker.detail === null
    ? base
    : i18n.t('events.blocker.withDetail', { label: base, detail: blocker.detail })
}
