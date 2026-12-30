import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { QueryClient, QueryClientProvider, useMutation, useQueryClient } from '@tanstack/react-query'
import { HashRouter, Link, NavLink, Route, Routes, useLocation, useParams } from 'react-router-dom'
import { LoginForm, type LoginCredentials } from '@/features/auth/LoginForm'
import { SsoCallbackPage } from '@/features/auth/SsoCallbackPage'
import { SigningPasswordModal } from '@/features/auth/SigningPasswordModal'
import { AdminConsolePage } from '@/features/admin/AdminConsolePage'
import { StandaloneProvider, FactorySelector, useStandalone } from '@/shared/standalone'
import { createStandaloneApi, type StandaloneApi } from '@/shared/api/standalone'
import { createApiClient } from '@/shared/api/client'
import { TOKEN_STORAGE_KEY } from '@/shared/auth/session'
import { ObjectsSection } from '@/features/objects/ObjectsSection'
import { OutboxSection } from '@/features/outbox/OutboxSection'
import { WorkbenchPage } from '@/features/workbench/WorkbenchPage'
import { RecallSection } from '@/features/recalls/RecallSection'
import { SourceFreshnessSection } from '@/features/sync/SourceFreshnessSection'
import { AuditVerifyPanel } from '@/features/audit/AuditVerifyPanel'
import { AutoOqPanel } from '@/features/autooq/AutoOqPanel'
import { ErrorBoundary } from '@/shared/components/ErrorBoundary'
import { DraftScopeProvider } from '@/shared/lib/useDraftState'
import { SessionProvider, useSession } from '@/shared/auth/session'
import { i18n, LOCALE_STORAGE_KEY, translateError, useTranslation } from '@/shared/i18n'
import { BrandLogo } from '@/components/BrandLogo'
import { CustomSelect } from '@/components/ui/custom-select'
import { navigation, objectTypes, NAVIGATION_COLLAPSED_KEY, NAVIGATION_COLLAPSED_GROUPS_KEY } from '@/shared/navigation'
import {
  applyTheme,
  readStoredThemeAccent,
  readStoredThemeMode,
  THEME_ACCENT_STORAGE_KEY,
  THEME_ACCENTS,
  THEME_MODE_STORAGE_KEY,
  type ThemeAccent,
  type ThemeMode,
} from '@/shared/theme'
import type { QmsApi } from '@/shared/api/qms'
import type { QmsDataApi } from '@/shared/api/data'
import type { ObjectsApi } from '@/shared/api/objects'

export interface AppProps {
  api: QmsApi
  dataApi: QmsDataApi
  objectsApi: ObjectsApi
  storage: Storage
  standaloneApi?: StandaloneApi
}

function LanguageSelector() {
  const { t, i18n: locale } = useTranslation()
  return (
    <div className="language-selector">
      <label htmlFor="app-language-select">{t('app.language')}</label>
      <CustomSelect
        id="app-language-select"
        className="w-[104px]"
        value={locale.resolvedLanguage ?? 'zh-CN'}
        onChange={(language) => {
          localStorage.setItem(LOCALE_STORAGE_KEY, language)
          void locale.changeLanguage(language)
        }}
        options={[
          { value: 'zh-CN', label: '简体中文' },
          { value: 'en', label: 'English' },
        ]}
      />
    </div>
  )
}

function ThemeControls({
  mode,
  accent,
  onModeChange,
  onAccentChange,
  showAccent = true,
}: {
  mode: ThemeMode
  accent: ThemeAccent
  onModeChange: (next: ThemeMode) => void
  onAccentChange: (next: ThemeAccent) => void
  showAccent?: boolean
}) {
  const { t } = useTranslation()
  const nextMode: ThemeMode = mode === 'light' ? 'dark' : 'light'
  return (
    <div className="theme-controls">
      {showAccent && (
        <div className="theme-swatches" role="group" aria-label={t('theme.accent')}>
          {THEME_ACCENTS.map((item) => (
            <button
              key={item.id}
              type="button"
              className="theme-swatch"
              style={{ backgroundColor: item.swatch }}
              aria-label={t(item.labelKey)}
              title={t(item.labelKey)}
              aria-pressed={accent === item.id}
              onClick={() => onAccentChange(item.id)}
            />
          ))}
        </div>
      )}
      <button
        type="button"
        className="theme-mode-toggle"
        aria-label={t(nextMode === 'dark' ? 'theme.toDark' : 'theme.toLight')}
        title={t(nextMode === 'dark' ? 'theme.toDark' : 'theme.toLight')}
        onClick={() => onModeChange(nextMode)}
      >
        {nextMode === 'dark' ? (
          <svg aria-hidden="true" width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round"><path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z" /></svg>
        ) : (
          <svg aria-hidden="true" width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round"><circle cx="12" cy="12" r="4" /><path d="M12 2v2m0 16v2M4.93 4.93l1.41 1.41m11.32 11.32 1.41 1.41M2 12h2m16 0h2M6.34 17.66l-1.41 1.41M19.07 4.93l-1.41 1.41" /></svg>
        )}
        <span>{t(nextMode === 'dark' ? 'theme.toDark' : 'theme.toLight')}</span>
      </button>
    </div>
  )
}

export function App({ api, dataApi, objectsApi, storage, standaloneApi: suppliedApi }: AppProps) {
  const [standaloneApi] = useState(() => suppliedApi ?? createStandaloneApi(createApiClient({ baseUrl: '', getToken: () => storage.getItem(TOKEN_STORAGE_KEY) })))
  const { t, i18n: locale } = useTranslation()
  const [themeMode, setThemeMode] = useState<ThemeMode>(readStoredThemeMode)
  const [themeAccent, setThemeAccent] = useState<ThemeAccent>(readStoredThemeAccent)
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
    applyTheme(themeMode, themeAccent)
  }, [themeMode, themeAccent])

  useEffect(() => {
    document.documentElement.lang = locale.resolvedLanguage ?? 'zh-CN'
  }, [locale.resolvedLanguage, t])

  const handleModeChange = (next: ThemeMode) => {
    setThemeMode(next)
    try { localStorage.setItem(THEME_MODE_STORAGE_KEY, next) } catch { /* ignore */ }
  }

  const handleAccentChange = (next: ThemeAccent) => {
    setThemeAccent(next)
    try { localStorage.setItem(THEME_ACCENT_STORAGE_KEY, next) } catch { /* ignore */ }
  }

  return (
    <ErrorBoundary>
      <QueryClientProvider client={queryClient}>
        <SessionProvider api={api} storage={storage}>
          <StandaloneProvider api={standaloneApi}>
          <HashRouter>
            <AppGate
              dataApi={dataApi}
              objectsApi={objectsApi}
              themeMode={themeMode}
              themeAccent={themeAccent}
              onModeChange={handleModeChange}
              onAccentChange={handleAccentChange}
            />
          </HashRouter>
          </StandaloneProvider>
        </SessionProvider>
      </QueryClientProvider>
    </ErrorBoundary>
  )
}

function AppGate({
  dataApi,
  objectsApi,
  themeMode,
  themeAccent,
  onModeChange,
  onAccentChange,
}: {
  dataApi: QmsDataApi
  objectsApi: ObjectsApi
  themeMode: ThemeMode
  themeAccent: ThemeAccent
  onModeChange: (next: ThemeMode) => void
  onAccentChange: (next: ThemeAccent) => void
}) {
  const { t } = useTranslation()
  const { status, actor, login } = useSession()
  const [loginError, setLoginError] = useState<unknown>(null)
  const { branding, singleTenant, providers } = useStandalone()
  const location = useLocation()

  if (location.pathname === '/sso-callback') return <SsoCallbackPage />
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
      <div className="login-industrial">
        <section className="login-canvas" aria-hidden="true">
          <div className="login-canvas-brand">
            <span className="brand-mark"><BrandLogo size={38} /></span>
            <div>
              <strong>{branding.display_name || 'OMNI-QMS'}</strong>
              <span>INDUSTRIAL QUALITY COMMAND</span>
            </div>
          </div>

          <div className="login-canvas-body">
            <h2>{t('auth.heroHeadline')}<br />{t('auth.heroHeadlineSub')}</h2>
            <p>{t('auth.heroDesc')}</p>

            <div className="login-telemetry-stack">
              <div className="login-telemetry-card">
                <div>
                  <span className="login-telemetry-meta">{t('auth.card1Meta')}</span>
                  <strong>{t('auth.card1Title')}</strong>
                </div>
                <span className="login-telemetry-pill pill-pass">{t('auth.card1Badge')}</span>
              </div>
              <div className="login-telemetry-card is-offset">
                <div>
                  <span className="login-telemetry-meta">{t('auth.card2Meta')}</span>
                  <strong>{t('auth.card2Title')}</strong>
                </div>
                <span className="login-telemetry-pill pill-info">{t('auth.card2Badge')}</span>
              </div>
              <div className="login-telemetry-card">
                <div>
                  <span className="login-telemetry-meta">{t('auth.card3Meta')}</span>
                  <strong>{t('auth.card3Title')}</strong>
                </div>
                <span className="login-telemetry-pill pill-accent">{t('auth.card3Badge')}</span>
              </div>
            </div>
          </div>

          <div className="login-canvas-foot">ZERO-TRUST TENANT ISOLATION · AUDIT-READY BY DESIGN</div>
        </section>

        <main className="login-shell login-docked-rail">
          <div className="login-rail-top">
            <ThemeControls mode={themeMode} accent={themeAccent} onModeChange={onModeChange} onAccentChange={onAccentChange} showAccent={false} />
            <LanguageSelector />
          </div>

          <div className="login-rail-center">
            <span className="login-rail-badge">{t('auth.badge')}</span>
            <p className="eyebrow">{branding.subtitle || t('app.subtitle')}</p>
            <h1>{branding.display_name || t('app.title')}</h1>
            {loginError !== null && <p className="login-error" role="alert">{translateError(loginError, 'auth.failed')}</p>}
            <LoginForm onSubmit={handleSubmit} singleTenant={singleTenant} />
            {providers.length > 0 && <div className="sso-buttons" aria-label={t('standalone.ssoLogin')}>
              {providers.map(provider => <a key={provider.provider} href={provider.authorize_url}>{provider.display_name}</a>)}
            </div>}
          </div>

          <footer className="login-rail-foot">
            <span className="brand-wordmark">OMNI-QMS</span>
          </footer>
        </main>
      </div>
    )
  }

  return <DraftScopeProvider key={`${actor.tenant_id}:${actor.id}`} scope={`${actor.tenant_id}:${actor.id}`}>
    <ApplicationShell
      dataApi={dataApi}
      objectsApi={objectsApi}
      themeMode={themeMode}
      themeAccent={themeAccent}
      onModeChange={onModeChange}
      onAccentChange={onAccentChange}
    />
  </DraftScopeProvider>
}

function ApplicationShell({
  dataApi,
  objectsApi,
  themeMode,
  themeAccent,
  onModeChange,
  onAccentChange,
}: {
  dataApi: QmsDataApi
  objectsApi: ObjectsApi
  themeMode: ThemeMode
  themeAccent: ThemeAccent
  onModeChange: (next: ThemeMode) => void
  onAccentChange: (next: ThemeAccent) => void
}) {
  const { t } = useTranslation()
  const { actor, logout } = useSession()
  const { branding, api: standaloneApi } = useStandalone()
  const [logoutError, setLogoutError] = useState<unknown>(null)
  const visibleNavigation = navigation.map(section => ({ ...section, items: section.items.filter(item => !item.adminOnly || actor?.is_tenant_admin) })).filter(section => section.items.length > 0)
  const queryClient = useQueryClient()
  const location = useLocation()
  const [menuOpen, setMenuOpen] = useState(false)
  const [sidebarCollapsed, setSidebarCollapsed] = useState(() => localStorage.getItem(NAVIGATION_COLLAPSED_KEY) === 'true')
  const [collapsedGroups, setCollapsedGroups] = useState<string[]>(() => {
    try {
      const saved: unknown = JSON.parse(localStorage.getItem(NAVIGATION_COLLAPSED_GROUPS_KEY) ?? '[]')
      return Array.isArray(saved) ? saved.filter((label): label is string => typeof label === 'string') : []
    } catch {
      return []
    }
  })
  const toggleGroup = (label: string) => {
    setCollapsedGroups((current) => {
      const next = current.includes(label) ? current.filter((item) => item !== label) : [...current, label]
      localStorage.setItem(NAVIGATION_COLLAPSED_GROUPS_KEY, JSON.stringify(next))
      return next
    })
  }
  const [navigationTooltip, setNavigationTooltip] = useState<{ path: string; top: number } | null>(null)
  const showNavigationLabel = (path: string, link: HTMLAnchorElement) => {
    if (!sidebarCollapsed) return
    const rect = link.getBoundingClientRect()
    const label = link.querySelector<HTMLElement>('.navigation-label')!
    const edge = label.getBoundingClientRect().height / 2 + 8
    setNavigationTooltip({ path, top: Math.max(edge, Math.min(window.innerHeight - edge, rect.top + rect.height / 2)) })
  }
  const shellRef = useRef<HTMLDivElement>(null)
  const headerRef = useRef<HTMLElement>(null)
  const headingRef = useRef<HTMLHeadingElement>(null)
  const menuRef = useRef<HTMLButtonElement>(null)
  const group = navigation.find((section) => section.items.some((item) => item.path === location.pathname))
  const active = group?.items.find((item) => item.path === location.pathname)
  const objectName = location.pathname.startsWith('/objects/') ? location.pathname.slice('/objects/'.length) : ''
  const knownObject = objectTypes.some((name) => name === objectName)
  const title = location.pathname === '/' && branding.display_name ? `${branding.display_name} · ${t('nav.workbench')}` : t(active?.label ?? (knownObject ? `objectTypes.${objectName}` : 'app.notFound'))

  useLayoutEffect(() => {
    const header = headerRef.current!
    const update = () => {
      shellRef.current?.style.setProperty('--header-height', `${header.getBoundingClientRect().height}px`)
      setNavigationTooltip(null)
    }
    update()
    const observer = new ResizeObserver(update)
    observer.observe(header)
    return () => observer.disconnect()
  }, [])

  useEffect(() => {
    headingRef.current?.focus({ preventScroll: true })
  }, [location.pathname])

  useEffect(() => {
    if (navigationTooltip === null) return
    const dismiss = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setNavigationTooltip(null)
    }
    const reposition = () => {
      const link = document.querySelector<HTMLAnchorElement>('#business-navigation a[data-tooltip-visible="true"]')
      if (link) showNavigationLabel(navigationTooltip.path, link)
      else setNavigationTooltip(null)
    }
    document.addEventListener('keydown', dismiss)
    window.addEventListener('resize', reposition)
    return () => {
      document.removeEventListener('keydown', dismiss)
      window.removeEventListener('resize', reposition)
    }
  }, [navigationTooltip])

  if (actor === null) return null

  return (
    <div ref={shellRef} className="workbench" onKeyDown={(event) => {
      if (event.key === 'Escape' && menuOpen) {
        setMenuOpen(false)
        menuRef.current?.focus()
      }
    }}>
      <a className="skip-link" href="#main-content" onClick={(event) => {
        event.preventDefault()
        document.getElementById('main-content')?.focus()
      }}>{t('app.skip')}</a>
      <header ref={headerRef} className="workbench-header">
        <button ref={menuRef} className="menu-toggle" type="button" aria-expanded={menuOpen} aria-controls="business-navigation" onClick={() => setMenuOpen(!menuOpen)}>
          <svg aria-hidden="true" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8"><path d="M4 6h16M4 12h16M4 18h16" /></svg>
          {t('app.menu')}
        </button>
        <Link className="brand" to="/" onClick={() => setMenuOpen(false)}>
          <span className="brand-mark" aria-hidden="true">{branding.logo_badge || <BrandLogo size={34} />}</span>
          <span><strong>{branding.short_name || branding.display_name || 'OMNI-QMS'}</strong><small>{branding.subtitle || t('app.subtitle')}</small></span>
        </Link>
        <div className="header-actions">
          <FactorySelector />
          <ThemeControls mode={themeMode} accent={themeAccent} onModeChange={onModeChange} onAccentChange={onAccentChange} />
          <span className="header-divider" aria-hidden="true" />
          <LanguageSelector />
          <span className="header-divider" aria-hidden="true" />
          <div className="header-user-pill">
            <span className="actor-avatar" aria-hidden="true">{actor.display_name.trim().slice(0, 1).toUpperCase()}</span>
            <span className="actor-name">{actor.display_name}</span>
            <span className="actor-type">{t(`actor.${actor.kind}`)}</span>
          </div>
          <SigningPasswordModal />
          <button className="logout-button" type="button" onClick={() => {
            void standaloneApi!.logout().then(() => { logout(); queryClient.clear() }).catch(setLogoutError)
          }}>{t('app.logout')}</button>
        </div>
      </header>
      <div className={`application-layout${sidebarCollapsed ? ' sidebar-collapsed' : ''}`}>
        <aside className={`application-sidebar${menuOpen ? ' is-open' : ''}`} id="business-navigation">
          <div className="sidebar-toolbar">
            <span>{t('app.navigation')}</span>
            <button className="sidebar-toggle" type="button" aria-expanded={!sidebarCollapsed}
              aria-controls="business-navigation" aria-label={t(sidebarCollapsed ? 'app.expandSidebar' : 'app.collapseSidebar')}
              title={t(sidebarCollapsed ? 'app.expandSidebar' : 'app.collapseSidebar')}
              onClick={() => {
                const collapsed = !sidebarCollapsed
                setSidebarCollapsed(collapsed)
                setNavigationTooltip(null)
                localStorage.setItem(NAVIGATION_COLLAPSED_KEY, String(collapsed))
              }}>
              <svg aria-hidden="true" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
                <rect x="3" y="4" width="18" height="16" rx="2" /><path d="M9 4v16" />
                <path d={sidebarCollapsed ? 'm13 9 3 3-3 3' : 'm16 9-3 3 3 3'} />
              </svg>
            </button>
          </div>
          <nav aria-label={t('app.navigation')} onScroll={(event) => {
            const focused = event.currentTarget.querySelector<HTMLAnchorElement>('a:focus')
            if (navigationTooltip && focused) showNavigationLabel(focused.hash.slice(1), focused)
            else setNavigationTooltip(null)
          }}>
            {visibleNavigation.map((section, index) => (
              <div className="navigation-group" key={section.label}>
                {section.items.length > 1 && (
                  <button type="button" className="navigation-heading"
                    aria-expanded={!collapsedGroups.includes(section.label)}
                    aria-controls={`navigation-group-${index}`} aria-label={t(section.label)}
                    onClick={() => toggleGroup(section.label)}>
                    <span className="navigation-group-label">{t(section.label)}</span>
                    <svg className="navigation-chevron" aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round"><path d="m6 9 6 6 6-6" /></svg>
                  </button>
                )}
                <ul id={`navigation-group-${index}`} hidden={collapsedGroups.includes(section.label)}>{section.items.map((item) => (
                  <li key={item.path}>
                    <NavLink to={item.path} end aria-label={t(item.label)}
                      data-tooltip-visible={navigationTooltip?.path === item.path}
                      onMouseEnter={(event) => showNavigationLabel(item.path, event.currentTarget)}
                      onMouseLeave={(event) => { if (!event.currentTarget.matches(':focus-visible')) setNavigationTooltip(null) }}
                      onFocus={(event) => showNavigationLabel(item.path, event.currentTarget)}
                      onBlur={() => setNavigationTooltip(null)}
                      onClick={() => {
                        setMenuOpen(false)
                        setNavigationTooltip(null)
                        if (item.path === location.pathname) headingRef.current?.focus({ preventScroll: true })
                      }}>
                      <svg className="navigation-icon" aria-hidden="true" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" strokeLinecap="round" strokeLinejoin="round"><path d={item.icon} /></svg>
                      <span className="navigation-label" style={navigationTooltip?.path === item.path ? { top: navigationTooltip.top } : undefined}>{t(item.label)}</span>
                    </NavLink>
                  </li>
                ))}</ul>
              </div>
            ))}
          </nav>
        </aside>
        <main className="workbench-main" id="main-content" tabIndex={-1}>
          <div className="page-heading">
            <div>
              <p className="eyebrow">{group && group.label !== active?.label ? t(group.label) : t(knownObject ? 'nav.objects' : 'app.subtitle')}</p>
              <h1 ref={headingRef} tabIndex={-1}>{title}</h1>
            </div>
            {location.pathname === '/' && <span className="page-heading-meta">{t('workbench.hero.badge')}</span>}
          </div>
          {logoutError !== null && <p role="alert">{translateError(logoutError, 'standalone.failed')}</p>}
          <Routes>
            <Route path="/system/settings" element={<AdminConsolePage />} />
            <Route path="/" element={<WorkbenchPage api={dataApi} actorType={actor.kind} mode="workbench" />} />
            <Route path="/events" element={<WorkbenchPage api={dataApi} actorType={actor.kind} mode="events" />} />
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
