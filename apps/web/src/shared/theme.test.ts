import { describe, expect, it, beforeEach } from 'vitest'
import {
  applyTheme,
  parseThemeAccent,
  parseThemeMode,
  readStoredThemeAccent,
  readStoredThemeMode,
  THEME_ACCENT_STORAGE_KEY,
  THEME_MODE_STORAGE_KEY,
} from '@/shared/theme'

describe('主题系统', () => {
  beforeEach(() => {
    localStorage.clear()
    document.documentElement.removeAttribute('data-mode')
    document.documentElement.removeAttribute('data-accent')
  })

  it('默认高亮浅色模式与精密青绿主题色', () => {
    expect(readStoredThemeMode()).toBe('light')
    expect(readStoredThemeAccent()).toBe('teal')
    expect(parseThemeMode('unknown')).toBe('light')
    expect(parseThemeAccent('unknown')).toBe('teal')
  })

  it('读取并应用已持久化的深浅模式与主题色', () => {
    localStorage.setItem(THEME_MODE_STORAGE_KEY, 'dark')
    localStorage.setItem(THEME_ACCENT_STORAGE_KEY, 'cobalt')
    const mode = readStoredThemeMode()
    const accent = readStoredThemeAccent()
    expect(mode).toBe('dark')
    expect(accent).toBe('cobalt')

    applyTheme(mode, accent)
    expect(document.documentElement.getAttribute('data-mode')).toBe('dark')
    expect(document.documentElement.getAttribute('data-accent')).toBe('cobalt')
  })
})
