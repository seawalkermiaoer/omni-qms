import '@testing-library/jest-dom/vitest'
import { beforeEach, vi } from 'vitest'
import type {} from 'vitest/jsdom'
import { i18n } from '@/shared/i18n'

// Node 24 storage must not shadow the per-test browser storage.
vi.stubGlobal('localStorage', jsdom.window.localStorage)

beforeEach(async () => {
  localStorage.clear()
  window.history.replaceState(null, '', '/')
  await i18n.changeLanguage('zh-CN')
})
