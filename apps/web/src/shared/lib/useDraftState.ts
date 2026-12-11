import { createContext, createElement, useContext, useEffect, useRef, useState, type Dispatch, type ReactNode, type SetStateAction } from 'react'

const DraftScope = createContext('standalone')

export function DraftScopeProvider({ scope, children }: { scope: string; children: ReactNode }) {
  return createElement(DraftScope.Provider, { value: scope }, children)
}

export interface DraftController {
  save(): boolean
  clear(): void
  reset(): void
  hasDraft: boolean
  status: 'idle' | 'saved' | 'error'
}

function matchesShape(value: unknown, initial: unknown): boolean {
  if (initial === null) return value === null
  if (Array.isArray(initial)) {
    return Array.isArray(value) && (initial.length === 0 || value.every((item) => matchesShape(item, initial[0])))
  }
  if (typeof initial === 'object') {
    if (value === null || typeof value !== 'object' || Array.isArray(value)) return false
    const fields = Object.entries(initial)
    if (fields.length === 0) return Object.values(value).every((item) => typeof item === 'string')
    return fields.every(([key, field]) => matchesShape((value as Record<string, unknown>)[key], field))
  }
  return typeof value === typeof initial
}

interface RebasableDraftController<T> extends DraftController {
  /** Stage only the exact scope returned by this form's own successful write, never an external refresh. */
  rebase(nextScope: string, value?: T): boolean
}

export function useDraftState<T>(scope: string, initial: T): [T, Dispatch<SetStateAction<T>>, RebasableDraftController<T>] {
  const identity = useContext(DraftScope)
  const key = `qms.draft.v1:${identity}:${scope}`
  type Stored = { key: string; value: T; hasDraft: boolean; status: DraftController['status'] }
  const activeKey = useRef(key)
  const mounted = useRef(true)
  useEffect(() => {
    mounted.current = true
    return () => { mounted.current = false }
  }, [])
  activeKey.current = key
  const rebased = useRef<{ sourceKey: string; next: Stored } | null>(null)
  function read(): Stored {
    if (rebased.current !== null) {
      const staged = rebased.current
      if (staged.next.key === key) {
        rebased.current = null
        return staged.next
      }
      if (staged.sourceKey !== key) rebased.current = null
    }
    try {
      const saved: unknown = JSON.parse(localStorage.getItem(key) ?? 'null')
      if (saved !== null && typeof saved === 'object' && 'value' in saved && matchesShape(saved.value, initial)) {
        return { key, value: saved.value as T, hasDraft: true, status: 'idle' as const }
      }
    } catch { /* Invalid or unavailable browser storage must not prevent editing. */ }
    return { key, value: initial, hasDraft: false, status: 'idle' as const }
  }
  const [stored, setStored] = useState<Stored>(read)
  const current = stored.key === key ? stored : read()
  if (stored.key !== key) setStored(current)

  const setValue: Dispatch<SetStateAction<T>> = (update) => {
    setStored((previous) => ({ ...previous, value: typeof update === 'function'
      ? (update as (value: T) => T)(previous.value) : update, status: 'idle' }))
  }
  const draft: RebasableDraftController<T> = {
    hasDraft: current.hasDraft,
    status: current.status,
    rebase(nextScope, value = current.value) {
      // A delayed response must not transfer drafts after changing record, tenant or actor.
      if (!mounted.current || activeKey.current !== key) return false
      const nextKey = `qms.draft.v1:${identity}:${nextScope}`
      if (nextKey === key) {
        setStored((previous) => ({ ...previous, value, status: 'idle' }))
        return true
      }
      const next: Stored = { ...current, key: nextKey, value, hasDraft: false, status: 'idle' }
      let success = true
      try {
        // Copy the last explicit save, not newer unsaved inputs. Keep the original snapshot intact.
        if (current.hasDraft) {
          const saved: unknown = JSON.parse(localStorage.getItem(key) ?? 'null')
          if (saved !== null && typeof saved === 'object' && 'value' in saved && matchesShape(saved.value, initial)) {
            localStorage.setItem(nextKey, JSON.stringify({ value: saved.value }))
            next.hasDraft = true
          }
        }
      } catch {
        next.status = 'error'
        success = false
      }
      // Query notifications can render the old scope before the response version. Consume once,
      // only when the caller updates to this exact scope; unrelated versions still use read().
      rebased.current = { sourceKey: key, next }
      return success
    },
    save() {
      if (!mounted.current || activeKey.current !== key) return false
      try {
        localStorage.setItem(key, JSON.stringify({ value: current.value }))
        setStored((previous) => ({ ...previous, hasDraft: true, status: 'saved' }))
        return true
      } catch {
        setStored((previous) => ({ ...previous, status: 'error' }))
        return false
      }
    },
    reset() { if (mounted.current && activeKey.current === key) setStored(read()) },
    clear() {
      if (!mounted.current || activeKey.current !== key) return
      try {
        localStorage.removeItem(key)
        setStored((previous) => ({ ...previous, hasDraft: false, status: 'idle' }))
      } catch {
        setStored((previous) => ({ ...previous, status: 'error' }))
      }
    },
  }
  return [current.value, setValue, draft]
}
