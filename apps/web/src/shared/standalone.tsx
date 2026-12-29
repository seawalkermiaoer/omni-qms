import { createContext, useContext, useEffect, useMemo, useState, type ReactNode } from 'react'
import { useQuery } from '@tanstack/react-query'
import { useSession } from './auth/session'
import { useTranslation } from './i18n'
import type { StandaloneApi, Branding, Site } from './api/standalone'

type StandaloneValue = {
  api?: StandaloneApi
  branding: Branding
  singleTenant: boolean
  providers: { provider: string; display_name: string; authorize_url: string }[]
  sites: Site[]
  siteId: string
  selectSite: (id: string) => void
}
const StandaloneContext = createContext<StandaloneValue>({ branding: {}, singleTenant: false, providers: [], sites: [], siteId: '', selectSite: () => {} })
export const useStandalone = () => useContext(StandaloneContext)

export function StandaloneProvider({ api, children }: { api: StandaloneApi; children: ReactNode }) {
  const { status, actor } = useSession()
  const { t, i18n } = useTranslation()
  const [siteId, selectSite] = useState('')
  const bootstrap = useQuery({ queryKey: ['platform-bootstrap'], queryFn: api.bootstrap })
  const sites = useQuery({ queryKey: ['sites', actor?.id], queryFn: api.sites, enabled: status === 'authenticated' })
  const branding = actor?.branding ?? bootstrap.data?.branding ?? {}
  useEffect(() => {
    document.title = branding.display_name ? `${branding.display_name} · ${t('app.subtitle')}` : t('app.title')
    document.documentElement.lang = i18n.resolvedLanguage ?? 'zh-CN'
  }, [branding.display_name, i18n.resolvedLanguage, t])
  useEffect(() => { selectSite('') }, [actor?.id])
  useEffect(() => {
    if (siteId && sites.data && !sites.data.items.some(site => site.code === siteId)) selectSite('')
  }, [sites.data, siteId])
  const value = useMemo(() => ({ api, branding, singleTenant: bootstrap.data?.single_tenant ?? false,
    providers: bootstrap.data?.sso_providers ?? [], sites: sites.data?.items ?? [], siteId, selectSite }),
  [api, branding, bootstrap.data, sites.data, siteId])
  return <StandaloneContext.Provider value={value}>{children}</StandaloneContext.Provider>
}

export function FactorySelector() {
  const { t } = useTranslation()
  const { sites, siteId, selectSite } = useStandalone()
  if (!sites.length) return null
  return <label className="factory-selector">{t('standalone.factory')}
    <select aria-label={t('standalone.factory')} value={siteId} onChange={event => selectSite(event.target.value)}>
      <option value="">{t('standalone.allFactories')}</option>
      {sites.map(site => <option key={site.id} value={site.code}>{site.short_name || site.name}</option>)}
    </select>
  </label>
}
