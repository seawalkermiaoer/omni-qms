import { describe, expect, it } from 'vitest'
import { ApiError } from '@/shared/api/client'
import { formatDateTime, formatNumber, i18n, messages, translateError } from '@/shared/i18n'
import { navigation, objectTypes } from '@/shared/navigation'

describe('internationalization resources', () => {
  it('covers every Chinese key in English, including all business navigation', () => {
    expect(Object.keys(messages.en).sort()).toEqual(Object.keys(messages['zh-CN']).sort())
    for (const locale of ['zh-CN', 'en'] as const) {
      for (const item of navigation) {
        expect(i18n.exists(item.label, { lng: locale })).toBe(true)
        for (const child of item.items) expect(i18n.exists(child.label, { lng: locale })).toBe(true)
      }
      for (const name of objectTypes) expect(i18n.exists(`objectTypes.${name}`, { lng: locale })).toBe(true)
    }
  })

  it('retains interpolation variables in both languages', () => {
    const en: Record<string, string> = messages.en
    for (const [key, text] of Object.entries(messages['zh-CN'])) {
      const variables = (value: string) => [...value.matchAll(/\{\{\s*([\w.]+)\s*\}\}/g)].map((match) => match[1]).sort()
      expect(variables(en[key] ?? ''), key).toEqual(variables(text))
    }
  })

  it('formats dates in the selected locale with a visible timezone', async () => {
    const value = '2026-12-06T01:02:03Z'
    const chinese = formatDateTime(value)
    await i18n.changeLanguage('en')
    expect(formatDateTime(value)).not.toBe(chinese)
    expect(formatDateTime(value)).toContain('2026')
    expect(formatDateTime('not-a-date')).toBe('not-a-date')
    expect(formatDateTime(null)).toBe('—')
    expect(formatNumber(1234.5)).toBe('1,234.5')
  })

  it('localizes known API codes while preserving unknown diagnostic evidence', async () => {
    const known = new ApiError(401, { code: 'INVALID_CREDENTIALS', message: '邮箱或密码不正确', request_id: 'request-1' })
    expect(translateError(known, 'auth.failed')).toContain('企业名称、邮箱或密码不正确')
    await i18n.changeLanguage('en')
    expect(translateError(known, 'auth.failed')).toContain('Incorrect company name, email or password')
    expect(known.message).toBe('邮箱或密码不正确')
    expect(translateError(new Error('errors.contract'), 'auth.failed')).toBe(messages.en['errors.contract'])
    const unknown = new ApiError(409, { code: 'CUSTOM_GUARD', message: '证据原文', request_id: 'request-2' })
    expect(translateError(unknown, 'auth.failed')).toBe('证据原文 (CUSTOM_GUARD)')
  })
})
