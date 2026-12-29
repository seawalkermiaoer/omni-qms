import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from 'react'
import type { QmsApi } from '@/shared/api/qms'
import type { Actor } from '@/shared/api/schemas'
import type { LoginCredentials } from '@/features/auth/LoginForm'

export const TOKEN_STORAGE_KEY = 'qms.session.token'

export type SessionStatus = 'anonymous' | 'restoring' | 'authenticated'

export interface SessionValue {
  status: SessionStatus
  token: string | null
  actor: Actor | null
  login(credentials: LoginCredentials): Promise<void>
  logout(): void
  acceptToken(token: string): void
  refreshMe(): Promise<void>
}

const SessionContext = createContext<SessionValue | null>(null)

export interface SessionProviderProps {
  api: QmsApi
  storage: Storage
  children: ReactNode
}

export function SessionProvider({ api, storage, children }: SessionProviderProps) {
  const [token, setToken] = useState<string | null>(() => storage.getItem(TOKEN_STORAGE_KEY))
  const [actor, setActor] = useState<Actor | null>(null)
  const [status, setStatus] = useState<SessionStatus>(() =>
    storage.getItem(TOKEN_STORAGE_KEY) === null ? 'anonymous' : 'restoring',
  )

  useEffect(() => {
    if (token === null) {
      setActor(null)
      setStatus('anonymous')
      return
    }

    let active = true
    setStatus('restoring')
    void api.me().then(
      (current) => {
        if (!active) return
        setActor(current)
        setStatus('authenticated')
      },
      () => {
        if (!active) return
        storage.removeItem(TOKEN_STORAGE_KEY)
        setToken(null)
        setActor(null)
        setStatus('anonymous')
      },
    )

    return () => {
      active = false
    }
  }, [api, storage, token])

  const login = useCallback(
    async (credentials: LoginCredentials) => {
      const response = await api.login(credentials)
      storage.setItem(TOKEN_STORAGE_KEY, response.token)
      setToken(response.token)
    },
    [api, storage],
  )

  const logout = useCallback(() => {
    storage.removeItem(TOKEN_STORAGE_KEY)
    setToken(null)
    setActor(null)
    setStatus('anonymous')
  }, [storage])

  const acceptToken = useCallback((next: string) => {
    storage.setItem(TOKEN_STORAGE_KEY, next)
    setToken(next)
  }, [storage])

  const refreshMe = useCallback(async () => {
    setActor(await api.me())
  }, [api])

  const value = useMemo<SessionValue>(
    () => ({ status, token, actor, login, logout, acceptToken, refreshMe }),
    [status, token, actor, login, logout, acceptToken, refreshMe],
  )

  return <SessionContext.Provider value={value}>{children}</SessionContext.Provider>
}

export function useSession(): SessionValue {
  const value = useContext(SessionContext)
  if (value === null) throw new Error('useSession 必须在 SessionProvider 内使用')
  return value
}
