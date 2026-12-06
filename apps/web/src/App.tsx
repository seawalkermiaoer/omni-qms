import { useEffect, useRef, useState } from 'react'
import { QueryClient, QueryClientProvider, useMutation, useQueryClient } from '@tanstack/react-query'
import { HashRouter, Link, NavLink, Route, Routes, useLocation, useParams } from 'react-router-dom'
import { LoginForm, type LoginCredentials } from '@/features/auth/LoginForm'
import { ObjectsSection } from '@/features/objects/ObjectsSection'
import { OutboxSection } from '@/features/outbox/OutboxSection'
import { WorkbenchPage } from '@/features/workbench/WorkbenchPage'
import { RecallSection } from '@/features/recalls/RecallSection'
import { SourceFreshnessSection } from '@/features/sync/SourceFreshnessSection'
import { AuditVerifyPanel } from '@/features/audit/AuditVerifyPanel'
import { AutoOqPanel } from '@/features/autooq/AutoOqPanel'
import { ErrorBoundary } from '@/shared/components/ErrorBoundary'
import { SessionProvider, useSession } from '@/shared/auth/session'
import { i18n, LOCALE_STORAGE_KEY, translateError, useTranslation } from '@/shared/i18n'
import { navigation, objectTypes } from '@/shared/navigation'
import type { QmsApi } from '@/shared/api/qms'
import type { QmsDataApi } from '@/shared/api/data'
import type { ObjectsApi } from '@/shared/api/objects'

export interface AppProps {
  api: QmsApi
  dataApi: QmsDataApi
  objectsApi: ObjectsApi
  storage: Storage
}

function LanguageSelector() {
  const { t, i18n: locale } = useTranslation()
  return (
    <label className="language-selector">
      <span>{t('app.language')}</span>
      <select
        value={locale.resolvedLanguage}
        onChange={(event) => {
          const language = event.target.value
          localStorage.setItem(LOCALE_STORAGE_KEY, language)
          void locale.changeLanguage(language)
        }}
      >
        <option value="zh-CN" lang="zh-CN">简体中文</option>
        <option value="en" lang="en">English</option>
      </select>
    </label>
  )
}

export function App({ api, dataApi, objectsApi, storage }: AppProps) {
  const { t, i18n: locale } = useTranslation()
  const [queryClient] = useState(
    () => new QueryClient({
      defaultOptions: {
        queries: { retry: false, refetchOnWindowFocus: false },
        mutations: { retry: false },
      },
    }),
  )

  useEffect(() => {
    const saved = localStorage.getItem(LOCALE_STORAGE_KEY)
    if (saved === 'en' || saved === 'zh-CN') void i18n.changeLanguage(saved)
  }, [])

  useEffect(() => {
    document.documentElement.lang = locale.resolvedLanguage ?? 'zh-CN'
    document.title = t('app.title')
  }, [locale.resolvedLanguage, t])

  return (
    <ErrorBoundary>
      <QueryClientProvider client={queryClient}>
        <SessionProvider api={api} storage={storage}>
          <HashRouter>
            <AppGate dataApi={dataApi} objectsApi={objectsApi} />
          </HashRouter>
        </SessionProvider>
      </QueryClientProvider>
    </ErrorBoundary>
  )
}

function AppGate({ dataApi, objectsApi }: { dataApi: QmsDataApi; objectsApi: ObjectsApi }) {
  const { t } = useTranslation()
  const { status, actor, login } = useSession()
  const [loginError, setLoginError] = useState<unknown>(null)

  if (status === 'restoring') return <p className="session-restoring" role="status">{t('app.restoring')}</p>

  if (status === 'anonymous' || actor === null) {
    const handleSubmit = async (credentials: LoginCredentials) => {
      setLoginError(null)
      try {
        await login(credentials)
      } catch (cause) {
        setLoginError(cause)
      }
    }
    return (
      <main className="login-shell">
        <div className="login-topline"><span className="brand-wordmark">OMNI-QMS</span><LanguageSelector /></div>
        <p className="eyebrow">{t('app.subtitle')}</p>
        <h1>{t('app.title')}</h1>
        {loginError !== null && <p className="login-error" role="alert">{translateError(loginError, 'auth.failed')}</p>}
        <LoginForm onSubmit={handleSubmit} />
      </main>
    )
  }

  return <ApplicationShell dataApi={dataApi} objectsApi={objectsApi} />
}

function ApplicationShell({ dataApi, objectsApi }: { dataApi: QmsDataApi; objectsApi: ObjectsApi }) {
  const { t } = useTranslation()
  const { actor, logout } = useSession()
  const queryClient = useQueryClient()
  const location = useLocation()
  const [menuOpen, setMenuOpen] = useState(false)
  const headingRef = useRef<HTMLHeadingElement>(null)
  const menuRef = useRef<HTMLButtonElement>(null)
  const group = navigation.find((section) => section.items.some((item) => item.path === location.pathname))
  const active = group?.items.find((item) => item.path === location.pathname)
  const objectName = location.pathname.startsWith('/objects/') ? location.pathname.slice('/objects/'.length) : ''
  const knownObject = objectTypes.some((name) => name === objectName)
  const title = t(active?.label ?? (knownObject ? `objectTypes.${objectName}` : 'app.notFound'))

  useEffect(() => {
    headingRef.current?.focus({ preventScroll: true })
  }, [location.pathname])

  if (actor === null) return null

  return (
    <div className="workbench">
      <a className="skip-link" href="#main-content" onClick={(event) => {
        event.preventDefault()
        document.getElementById('main-content')?.focus()
      }}>{t('app.skip')}</a>
      <header className="workbench-header">
        <button ref={menuRef} className="menu-toggle" type="button" aria-expanded={menuOpen} aria-controls="business-navigation" onClick={() => setMenuOpen(!menuOpen)}>
          <svg aria-hidden="true" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8"><path d="M4 6h16M4 12h16M4 18h16" /></svg>
          {t('app.menu')}
        </button>
        <Link className="brand" to="/" onClick={() => setMenuOpen(false)}>
          <span className="brand-mark" aria-hidden="true">Q</span>
          <span><strong>OMNI-QMS</strong><small>{t('app.subtitle')}</small></span>
        </Link>
        <div className="header-actions">
          <LanguageSelector />
          <span className="actor-name">{actor.display_name}</span>
          <span className="actor-type">{t(`actor.${actor.kind}`)}</span>
          <button className="logout-button" type="button" onClick={() => { logout(); queryClient.clear() }}>{t('app.logout')}</button>
        </div>
      </header>
      <div className="application-layout">
        <aside className={`application-sidebar${menuOpen ? ' is-open' : ''}`} id="business-navigation" onKeyDown={(event) => {
          if (event.key === 'Escape') { setMenuOpen(false); menuRef.current?.focus() }
        }}>
          <nav aria-label={t('app.navigation')}>
            {navigation.map((section, index) => (
              <div className="navigation-group" key={section.label}>
                <p className="navigation-heading"><span aria-hidden="true">{String(index + 1).padStart(2, '0')}</span>{t(section.label)}</p>
                <ul>{section.items.map((item) => (
                  <li key={item.path}>
                    <NavLink to={item.path} end onClick={() => setMenuOpen(false)}>
                      <span className="navigation-indicator" aria-hidden="true" />
                      {t(item.label)}
                    </NavLink>
                  </li>
                ))}</ul>
              </div>
            ))}
          </nav>
        </aside>
        <main className="workbench-main" id="main-content" tabIndex={-1}>
          <div className="page-heading">
            <p className="eyebrow">{t(group?.label ?? 'nav.objects')}</p>
            <h1 ref={headingRef} tabIndex={-1}>{title}</h1>
          </div>
          <Routes>
            <Route path="/" element={<WorkbenchPage api={dataApi} actorType={actor.kind} />} />
            <Route path="/events" element={<WorkbenchPage api={dataApi} actorType={actor.kind} />} />
            <Route path="/objects/:objectType" element={<ObjectPage api={objectsApi} />} />
            <Route path="/recalls" element={<div className="workbench-detail"><RecallSection api={dataApi} /></div>} />
            <Route path="/system/sync" element={<SourceFreshnessSection api={dataApi} />} />
            <Route path="/system/outbox" element={<OutboxSection api={dataApi} />} />
            <Route path="/system/audit" element={<VerificationPage api={dataApi} mode="audit" />} />
            <Route path="/system/validation" element={<VerificationPage api={dataApi} mode="validation" />} />
            <Route path="*" element={<NotFound />} />
          </Routes>
        </main>
      </div>
    </div>
  )
}

function ObjectPage({ api }: { api: ObjectsApi }) {
  const { objectType } = useParams()
  if (!objectTypes.some((name) => name === objectType)) return <NotFound />
  return <ObjectsSection key={objectType} api={api} objectType={objectType as string} />
}

function NotFound() {
  const { t } = useTranslation()
  return <div className="empty-page"><p>{t('app.notFoundHint')}</p><Link to="/">{t('app.home')}</Link></div>
}

function VerificationPage({ api, mode }: { api: QmsDataApi; mode: 'audit' | 'validation' }) {
  useTranslation()
  const verify = useMutation({ mutationFn: () => api.verifyAuditChain() })
  const validation = useMutation({ mutationFn: () => api.runAutoOq() })
  return (
    <div className="workbench-detail">
      {mode === 'audit' ? (
        <>
          <AuditVerifyPanel pending={verify.isPending} result={verify.data ?? null} onVerify={() => verify.mutate()} />
          {verify.isError && <p role="alert">{translateError(verify.error, 'workbench.verifyFailed')}</p>}
        </>
      ) : (
        <>
          <AutoOqPanel pending={validation.isPending} report={validation.data ?? null} onRun={() => validation.mutate()} />
          {validation.isError && <p role="alert">{translateError(validation.error, 'workbench.validationFailed')}</p>}
        </>
      )}
    </div>
  )
}
