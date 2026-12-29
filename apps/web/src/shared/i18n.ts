import { createInstance } from 'i18next'
import { initReactI18next } from 'react-i18next'
import { coreMessages } from '@/shared/locales/core'
import { eventsMessages } from '@/shared/locales/events'
import { operationsMessages } from '@/shared/locales/operations'
import { objectsMessages } from '@/shared/locales/objects'
import { standaloneMessages } from '@/shared/locales/standalone'

export { useTranslation } from 'react-i18next'
export const LOCALE_STORAGE_KEY = 'qms.locale'
export type Locale = 'zh-CN' | 'en'

export const messages = {
  'zh-CN': { ...coreMessages['zh-CN'], ...eventsMessages['zh-CN'], ...operationsMessages['zh-CN'], ...objectsMessages['zh-CN'], ...standaloneMessages['zh-CN'] },
  en: { ...coreMessages.en, ...eventsMessages.en, ...operationsMessages.en, ...objectsMessages.en, ...standaloneMessages.en },
}

export const i18n = createInstance()
void i18n.use(initReactI18next).init({
  resources: {
    'zh-CN': { translation: messages['zh-CN'] },
    en: { translation: messages.en },
  },
  lng: 'zh-CN',
  fallbackLng: 'zh-CN',
  supportedLngs: ['zh-CN', 'en'],
  load: 'currentOnly',
  keySeparator: false,
  initAsync: false,
  interpolation: { escapeValue: false },
})

export function formatDateTime(value: string | null | undefined): string {
  if (!value) return '—'
  const date = new Date(value)
  if (Number.isNaN(date.getTime())) return value
  return new Intl.DateTimeFormat(i18n.resolvedLanguage === 'en' ? 'en-US' : 'zh-CN', {
    year: 'numeric', month: 'short', day: 'numeric',
    hour: '2-digit', minute: '2-digit', second: '2-digit', timeZoneName: 'short',
  }).format(date)
}

export function formatNumber(value: number): string {
  return new Intl.NumberFormat(i18n.resolvedLanguage === 'en' ? 'en-US' : 'zh-CN', {
    maximumFractionDigits: 6,
  }).format(value)
}

export function translateError(cause: unknown, fallbackKey: string): string {
  if (cause instanceof Error) {
    if ('code' in cause && typeof cause.code === 'string') {
      const key = `errors.${cause.code}`
      return `${i18n.exists(key) ? i18n.t(key) : cause.message} (${cause.code})`
    }
    if (cause instanceof TypeError && /fetch|network/i.test(cause.message)) return i18n.t('errors.network')
    if (i18n.exists(cause.message)) return i18n.t(cause.message)
    return cause.message
  }
  return i18n.t(fallbackKey)
}
