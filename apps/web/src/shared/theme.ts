export type ThemeMode = 'light' | 'dark'
export type ThemeAccent = 'teal' | 'cobalt' | 'indigo' | 'emerald' | 'amber'

export const THEME_MODE_STORAGE_KEY = 'qms.theme.mode'
export const THEME_ACCENT_STORAGE_KEY = 'qms.theme.accent'

export const THEME_ACCENTS: readonly { id: ThemeAccent; swatch: string; labelKey: string }[] = [
  { id: 'teal', swatch: '#006c64', labelKey: 'theme.accent.teal' },
  { id: 'cobalt', swatch: '#1d4ed8', labelKey: 'theme.accent.cobalt' },
  { id: 'indigo', swatch: '#4338ca', labelKey: 'theme.accent.indigo' },
  { id: 'emerald', swatch: '#047857', labelKey: 'theme.accent.emerald' },
  { id: 'amber', swatch: '#b45309', labelKey: 'theme.accent.amber' },
] as const

export function parseThemeMode(raw: string | null): ThemeMode {
  return raw === 'dark' ? 'dark' : 'light'
}

export function parseThemeAccent(raw: string | null): ThemeAccent {
  if (raw === 'cobalt' || raw === 'indigo' || raw === 'emerald' || raw === 'amber') return raw
  return 'teal'
}

export function readStoredThemeMode(): ThemeMode {
  try {
    return parseThemeMode(localStorage.getItem(THEME_MODE_STORAGE_KEY))
  } catch {
    return 'light'
  }
}

export function readStoredThemeAccent(): ThemeAccent {
  try {
    return parseThemeAccent(localStorage.getItem(THEME_ACCENT_STORAGE_KEY))
  } catch {
    return 'teal'
  }
}

export function applyTheme(mode: ThemeMode, accent: ThemeAccent): void {
  document.documentElement.setAttribute('data-mode', mode)
  document.documentElement.setAttribute('data-accent', accent)
}
