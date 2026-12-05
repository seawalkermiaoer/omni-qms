import { useState } from 'react'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { LoginForm, type LoginCredentials } from '@/features/auth/LoginForm'
import { WorkbenchPage } from '@/features/workbench/WorkbenchPage'
import { ErrorBoundary } from '@/shared/components/ErrorBoundary'
import { SessionProvider, useSession } from '@/shared/auth/session'
import type { QmsApi } from '@/shared/api/qms'
import type { QmsDataApi } from '@/shared/api/data'

export interface AppProps {
  api: QmsApi
  dataApi: QmsDataApi
  storage: Storage
}

export function App({ api, dataApi, storage }: AppProps) {
  const [queryClient] = useState(
    () =>
      new QueryClient({
        defaultOptions: {
          queries: { retry: false, refetchOnWindowFocus: false },
          mutations: { retry: false },
        },
      }),
  )

  return (
    <ErrorBoundary>
      <QueryClientProvider client={queryClient}>
        <SessionProvider api={api} storage={storage}>
          <AppGate dataApi={dataApi} />
        </SessionProvider>
      </QueryClientProvider>
    </ErrorBoundary>
  )
}

function AppGate({ dataApi }: { dataApi: QmsDataApi }) {
  const { status, actor, login, logout } = useSession()
  const [loginError, setLoginError] = useState<string | null>(null)

  if (status === 'restoring') {
    return <p className="session-restoring">正在恢复会话</p>
  }

  if (status === 'anonymous' || actor === null) {
    const handleSubmit = async (credentials: LoginCredentials) => {
      setLoginError(null)
      try {
        await login(credentials)
      } catch (cause) {
        setLoginError(cause instanceof Error ? cause.message : '登录失败')
      }
    }

    return (
      <main className="login-shell">
        <h1>OMNI-QMS 质量工作台</h1>
        {loginError !== null && (
          <p className="login-error" role="alert">
            {loginError}
          </p>
        )}
        <LoginForm onSubmit={handleSubmit} />
      </main>
    )
  }

  return (
    <div className="workbench">
      <header className="workbench-header">
        <span className="actor-name">{actor.display_name}</span>
        <span className="actor-type">{actor.kind}</span>
        <button type="button" onClick={logout}>
          退出登录
        </button>
      </header>
      <main className="workbench-main">
        <WorkbenchPage api={dataApi} actorType={actor.kind} />
      </main>
    </div>
  )
}
