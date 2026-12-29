import { useEffect, useRef, useState, type FormEvent } from 'react'
import { useSession } from '@/shared/auth/session'
import { useStandalone } from '@/shared/standalone'
import { translateError, useTranslation } from '@/shared/i18n'

export function SigningPasswordModal() {
  const { t } = useTranslation()
  const { actor, refreshMe } = useSession()
  const { api } = useStandalone()
  const dialog = useRef<HTMLDialogElement>(null)
  const [current, setCurrent] = useState('')
  const [password, setPassword] = useState('')
  const [confirm, setConfirm] = useState('')
  const [error, setError] = useState('')
  const [pending, setPending] = useState(false)
  const [saved, setSaved] = useState(false)
  const needsCurrent = actor?.has_signing_password || actor?.has_login_password
  useEffect(() => {
    const open = () => dialog.current?.showModal()
    window.addEventListener('qms:signing-password-required', open)
    return () => window.removeEventListener('qms:signing-password-required', open)
  }, [])
  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (!api) return
    setError('')
    if (password.length < 8 || password !== confirm) { setError(t('standalone.passwordMismatch')); return }
    setPending(true)
    try {
      await api.setSigningPassword({ new_signing_password: password,
        ...(needsCurrent ? { [actor?.has_signing_password ? 'current_signing_password' : 'current_password']: current } : {}) })
      await refreshMe()
      setSaved(true)
      setCurrent(''); setPassword(''); setConfirm('')
    } catch (cause) { setError(translateError(cause, 'standalone.failed')) }
    finally { setPending(false) }
  }
  return <>
    <button type="button" className="logout-button" onClick={() => { setSaved(false); dialog.current?.showModal() }}>{t('standalone.signingPassword')}</button>
    <dialog ref={dialog} className="standalone-dialog" aria-labelledby="signing-password-title" onClose={() => { setCurrent(''); setPassword(''); setConfirm(''); setError(''); setSaved(false) }}>
      <h2 id="signing-password-title">{t('standalone.signingPassword')}</h2>
      <p>{t('standalone.signingHint')}</p>
      {saved ? <p role="status">{t('standalone.saved')}</p> : <form onSubmit={submit} className="admin-form">
        {needsCurrent && <label>{t(actor?.has_signing_password ? 'standalone.currentSigningPassword' : 'standalone.currentPassword')}<input type="password" autoComplete="current-password" required value={current} onChange={event => setCurrent(event.target.value)} /></label>}
        <label>{t('standalone.newPassword')}<input type="password" autoComplete="new-password" required minLength={8} value={password} onChange={event => setPassword(event.target.value)} /></label>
        <label>{t('standalone.confirmPassword')}<input type="password" autoComplete="new-password" required value={confirm} onChange={event => setConfirm(event.target.value)} /></label>
        {error && <p role="alert">{error}</p>}
        <button type="submit" disabled={pending}>{t('standalone.save')}</button>
      </form>}
      <button type="button" disabled={pending} onClick={() => dialog.current?.close()}>{t('standalone.close')}</button>
    </dialog>
  </>
}
