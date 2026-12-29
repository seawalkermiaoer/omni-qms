import { useEffect, useRef, useState } from 'react'
import { Link, useLocation, useNavigate } from 'react-router-dom'
import { useSession } from '@/shared/auth/session'
import { useStandalone } from '@/shared/standalone'
import { translateError, useTranslation } from '@/shared/i18n'

export function SsoCallbackPage() {
  const { t } = useTranslation()
  const { api } = useStandalone()
  const { acceptToken } = useSession()
  const location = useLocation()
  const navigate = useNavigate()
  const started = useRef(false)
  const [error, setError] = useState('')
  useEffect(() => {
    if (started.current || !api) return
    started.current = true
    const params = new URLSearchParams(location.search)
    const upstreamError = params.get('error')
    const ticket = params.get('ticket')
    const next = params.get('next') ?? '/'
    navigate('/sso-callback', { replace: true })
    if (upstreamError || !ticket) {
      setError(t(`errors.${upstreamError ?? 'SSO_TICKET_INVALID'}`, { defaultValue: t('standalone.ssoFailed') }))
      return
    }
    void api.exchange(ticket).then(result => {
      acceptToken(result.token)
      navigate(next.startsWith('/') && !next.startsWith('//') && !/[\\#\r\n]/.test(next) ? next : '/', { replace: true })
    }).catch(cause => setError(translateError(cause, 'standalone.ssoFailed')))
  }, [api, acceptToken, location.search, navigate, t])
  return <main className="session-restoring"><h1>{t('standalone.ssoLogin')}</h1>
    {error ? <><p role="alert">{error}</p><Link to="/">{t('app.home')}</Link></> : <p role="status">{t('app.restoring')}</p>}
  </main>
}
