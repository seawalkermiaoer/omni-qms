import { useState, type FormEvent } from 'react'
import { useQuery, useQueryClient } from '@tanstack/react-query'
import { useSession } from '@/shared/auth/session'
import { useStandalone } from '@/shared/standalone'
import { translateError, useTranslation } from '@/shared/i18n'
import type { AdminActor, Branding, Site, SsoProvider } from '@/shared/api/standalone'
import './admin.css'

type Tab = 'branding' | 'factories' | 'users' | 'sso'
const providers = ['DINGTALK', 'FEISHU', 'WECOM']
const split = (value: FormDataEntryValue | null) => String(value ?? '').split(',').map(item => item.trim()).filter(Boolean)

export function AdminConsolePage() {
  const { t } = useTranslation()
  const { api } = useStandalone()
  const { actor, refreshMe } = useSession()
  const queryClient = useQueryClient()
  const [tab, setTab] = useState<Tab>('branding')
  const [pending, setPending] = useState(false)
  const [error, setError] = useState('')
  const [saved, setSaved] = useState(false)
  const admin = actor?.is_tenant_admin === true
  const branding = useQuery({ queryKey: ['admin-branding'], queryFn: () => api!.branding(), enabled: admin && !!api })
  const sites = useQuery({ queryKey: ['admin-sites'], queryFn: () => api!.adminSites(), enabled: admin && !!api })
  const users = useQuery({ queryKey: ['admin-users'], queryFn: () => api!.actors(), enabled: admin && !!api })
  const sso = useQuery({ queryKey: ['admin-sso'], queryFn: () => api!.providers(), enabled: admin && !!api })
  if (!admin || !api) return <p role="alert">{t('standalone.adminOnly')}</p>
  const run = async (action: () => Promise<unknown>) => {
    setPending(true); setError(''); setSaved(false)
    try {
      await action()
      await Promise.all([queryClient.invalidateQueries({ queryKey: ['admin-branding'] }), queryClient.invalidateQueries({ queryKey: ['admin-sites'] }),
        queryClient.invalidateQueries({ queryKey: ['admin-users'] }), queryClient.invalidateQueries({ queryKey: ['admin-sso'] }),
        queryClient.invalidateQueries({ queryKey: ['sites'] }), queryClient.invalidateQueries({ queryKey: ['platform-bootstrap'] }), refreshMe()])
      setSaved(true)
    } catch (cause) { setError(translateError(cause, 'standalone.failed')) }
    finally { setPending(false) }
  }
  const submit = (event: FormEvent<HTMLFormElement>, action: (data: FormData) => Promise<unknown>) => {
    event.preventDefault()
    const form = event.currentTarget
    const data = new FormData(form)
    void run(async () => {
      await action(data)
      for (const input of form.querySelectorAll<HTMLInputElement>('input[type="password"]')) input.value = ''
    })
  }
  const queryError = [branding, sites, users, sso].find(query => query.isError)?.error
  return <section className="admin-console">
    <p className="admin-intro">{t('standalone.adminHint')}</p>
    <div className="admin-tabs" role="tablist" aria-label={t('standalone.settings')} onKeyDown={event => {
      const buttons = [...event.currentTarget.querySelectorAll<HTMLButtonElement>('[role="tab"]')]
      const index = buttons.indexOf(event.target as HTMLButtonElement)
      if (index < 0 || !['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return
      event.preventDefault()
      const next = event.key === 'Home' ? 0 : event.key === 'End' ? buttons.length - 1 : (index + (event.key === 'ArrowRight' ? 1 : -1) + buttons.length) % buttons.length
      buttons[next]?.focus(); buttons[next]?.click()
    }}>
      {(['branding', 'factories', 'users', 'sso'] as Tab[]).map(item => <button key={item} id={`admin-tab-${item}`} role="tab" tabIndex={tab === item ? 0 : -1} aria-controls={`admin-panel-${item}`} aria-selected={tab === item}
        onClick={() => { setTab(item); setError(''); setSaved(false) }}>{t(`standalone.${item}`)}</button>)}
    </div>
    {error && <p role="alert">{error}</p>}
    {queryError && <p role="alert">{translateError(queryError, 'standalone.failed')}</p>}
    {saved && <p role="status">{t('standalone.saved')}</p>}
    {(branding.isLoading || sites.isLoading || users.isLoading || sso.isLoading) && <p role="status">{t('app.restoring')}</p>}
    <div role="tabpanel" id={`admin-panel-${tab}`} aria-labelledby={`admin-tab-${tab}`} className="admin-panel">
      {tab === 'branding' && branding.data && <BrandingForm key={JSON.stringify(branding.data)} branding={branding.data} pending={pending} onSubmit={event => submit(event, data => api.updateBranding(Object.fromEntries(data) as Branding))} />}
      {tab === 'factories' && <>
        <h2>{t('standalone.factories')}</h2>
        <form className="admin-form" onSubmit={event => submit(event, data => api.createSite(Object.fromEntries(data)))}>
          <Field name="code" required pattern="[A-Za-z0-9_-]{1,64}" /><Field name="name" required /><Field name="short_name" />
          <button disabled={pending}>{t('standalone.create')}</button>
        </form>
        <div className="admin-card-grid">{sites.data?.items.map(site => <SiteForm key={site.id + site.status + site.name} site={site} pending={pending}
          onSubmit={event => submit(event, data => api.updateSite(site.id, Object.fromEntries(data)))} />)}</div>
      </>}
      {tab === 'users' && <>
        <p>{t('standalone.usersHint')}</p>
        <details className="admin-card"><summary>{t('standalone.createUser')}</summary>
          <UserForm pending={pending} onSubmit={event => submit(event, data => api.createActor({ ...Object.fromEntries(data), roles: split(data.get('roles')), site_scope: split(data.get('site_scope')), allowed_source_systems: split(data.get('allowed_source_systems')) }))} />
        </details>
        <div className="admin-card-grid">{users.data?.items.filter(user => user.kind === 'HUMAN').map(user => <details className="admin-card" key={user.id + JSON.stringify(user)}>
          <summary>{user.display_name} · {user.email} · {t(user.active ? 'standalone.active' : 'standalone.inactive')}</summary>
          <UserForm user={user} self={user.id === actor.id} pending={pending} onSubmit={event => submit(event, data => api.updateActor(user.id, {
            ...Object.fromEntries(data), ...(user.id === actor.id ? {} : { active: data.get('active') === 'true' }), roles: split(data.get('roles')),
            ...(user.id === actor.id ? {} : { site_scope: split(data.get('site_scope')) }), allowed_source_systems: split(data.get('allowed_source_systems')),
          }))} />
          <h3>{t('standalone.bindings')}</h3>
          {user.external_identities.map(identity => <div key={identity.provider} className="admin-binding"><span>{t(`standalone.provider.${identity.provider}`)} · {identity.external_subject}</span>
            <button type="button" disabled={pending} onClick={() => { if (window.confirm(t('standalone.confirmUnbind'))) void run(() => api.unbindIdentity(user.id, identity.provider)) }}>{t('standalone.unbind')}</button></div>)}
          <form className="admin-form" onSubmit={event => submit(event, data => api.bindIdentity(user.id, Object.fromEntries(data)))}>
            <label>{t('standalone.provider')}<select name="provider">{providers.map(provider => <option key={provider} value={provider}>{t(`standalone.provider.${provider}`)}</option>)}</select></label>
            <Field name="external_subject" required /><Field name="external_email" type="email" /><button disabled={pending}>{t('standalone.bind')}</button>
          </form>
        </details>)}</div>
      </>}
      {tab === 'sso' && <>
        <p>{t('standalone.ssoHint')}</p>
        {sso.data && !sso.data.encryption_ready && <p role="alert">{t('standalone.encryptionMissing')}</p>}
        <div className="admin-card-grid">{sso.data?.items.map(provider => <ProviderForm key={JSON.stringify(provider)} provider={provider} pending={pending || !sso.data.encryption_ready}
          onSubmit={event => submit(event, data => {
            const fields = Object.fromEntries(data)
            if (!fields.client_secret) delete fields.client_secret
            const apiBase = fields.api_base_url
            delete fields.api_base_url
            return api.updateProvider(provider.provider, { ...fields, enabled: data.get('enabled') === 'on', extra_config: apiBase ? { api_base_url: apiBase } : {} })
          })} />)}</div>
      </>}
    </div>
  </section>
}

function Field({ name, value, type = 'text', required = false, pattern }: { name: string; value?: string | null | undefined; type?: string; required?: boolean; pattern?: string }) {
  const { t } = useTranslation()
  return <label>{t(`standalone.field.${name}`)}<input name={name} defaultValue={value ?? ''} type={type} required={required} pattern={pattern} autoComplete={type === 'password' ? 'new-password' : undefined} /></label>
}
function BrandingForm({ branding, pending, onSubmit }: { branding: Branding; pending: boolean; onSubmit: (event: FormEvent<HTMLFormElement>) => void }) {
  const { t } = useTranslation()
  return <form className="admin-form" onSubmit={onSubmit}><h2>{t('standalone.branding')}</h2>
    {(['display_name', 'short_name', 'subtitle', 'logo_badge'] as const).map(name => <Field key={name} name={name} value={branding[name]} />)}
    <button disabled={pending}>{t('standalone.save')}</button>
  </form>
}
function SiteForm({ site, pending, onSubmit }: { site: Site; pending: boolean; onSubmit: (event: FormEvent<HTMLFormElement>) => void }) {
  const { t } = useTranslation()
  return <form className="admin-card admin-form" onSubmit={onSubmit}><h3>{site.code}</h3><Field name="name" value={site.name} required /><Field name="short_name" value={site.short_name} />
    <label>{t('standalone.status')}<select name="status" defaultValue={site.status}><option value="ACTIVE">{t('standalone.active')}</option><option value="INACTIVE">{t('standalone.inactive')}</option></select></label>
    <button disabled={pending}>{t('standalone.save')}</button>
  </form>
}
function UserForm({ user, self = false, pending, onSubmit }: { user?: AdminActor; self?: boolean; pending: boolean; onSubmit: (event: FormEvent<HTMLFormElement>) => void }) {
  const { t } = useTranslation()
  return <form className="admin-form" onSubmit={onSubmit}><Field name="display_name" value={user?.display_name} required /><Field name="email" value={user?.email} type="email" required />
    {!user && <><Field name="password" type="password" /><p>{t('standalone.ssoOnlyHint')}</p></>}
    <label>{t('standalone.field.max_gate')}<select name="max_gate" defaultValue={user?.max_gate ?? 'G2'}>{['G0','G1','G2','G3'].map(gate => <option key={gate}>{gate}</option>)}</select></label>
    <Field name="roles" value={user?.roles.join(',')} />
    {!self && <Field name="site_scope" value={user?.site_scope.join(',')} />}
    <Field name="allowed_source_systems" value={user?.allowed_source_systems.join(',')} />
    <p>{t('standalone.scopeHint')}</p>
    {user && !self && <label>{t('standalone.status')}<select name="active" defaultValue={String(user.active)}><option value="true">{t('standalone.active')}</option><option value="false">{t('standalone.inactive')}</option></select></label>}
    <button disabled={pending}>{t(user ? 'standalone.save' : 'standalone.createUser')}</button>
  </form>
}
function ProviderForm({ provider, pending, onSubmit }: { provider: SsoProvider; pending: boolean; onSubmit: (event: FormEvent<HTMLFormElement>) => void }) {
  const { t } = useTranslation()
  return <form className="admin-card admin-form" onSubmit={onSubmit}><h3>{t(`standalone.provider.${provider.provider}`)}</h3>
    <label className="admin-checkbox"><input type="checkbox" name="enabled" defaultChecked={provider.enabled} />{t('standalone.enabled')}</label>
    <Field name="display_name" value={provider.display_name} /><Field name="client_id" value={provider.client_id} required />
    <Field name="client_secret" type="password" required={!provider.has_secret} /><p>{t(provider.has_secret ? 'standalone.secretKeep' : 'standalone.secretRequired')}</p>
    {provider.provider === 'FEISHU' && <label>{t('standalone.apiRegion')}<select name="api_base_url" defaultValue={String(provider.extra_config.api_base_url ?? 'https://open.feishu.cn')}>
      <option value="https://open.feishu.cn">{t('standalone.feishuRegion')}</option><option value="https://open.larksuite.com">{t('standalone.larkRegion')}</option>
    </select></label>}
    {provider.provider === 'WECOM' && <><Field name="corp_id" value={provider.corp_id} /><Field name="agent_id" value={provider.agent_id} required /></>}
    <label>{t('standalone.callbackUrl')}<input readOnly value={provider.callback_url} /></label>
    <button disabled={pending}>{t('standalone.save')}</button>
  </form>
}
