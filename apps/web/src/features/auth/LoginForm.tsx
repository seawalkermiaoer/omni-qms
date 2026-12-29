import { useState, type FormEvent } from 'react'
import { z } from 'zod'
import { useTranslation } from '@/shared/i18n'

const loginSchema = z.object({
  company_name: z.string().trim().min(1, 'auth.companyNameRequired'),
  email: z.string().trim().email('auth.emailInvalid'),
  password: z.string().min(8, 'auth.passwordShort'),
})

export interface LoginCredentials {
  company_name?: string
  email: string
  password: string
}

export interface LoginFormProps {
  onSubmit: (credentials: LoginCredentials) => void | Promise<void>
  singleTenant?: boolean
}

export function LoginForm({ onSubmit, singleTenant = false }: LoginFormProps) {
  const { t } = useTranslation()
  const [companyName, setCompanyName] = useState('')
  const [email, setEmail] = useState('')
  const [password, setPassword] = useState('')
  const [showPassword, setShowPassword] = useState(false)
  const [errors, setErrors] = useState<Partial<Record<keyof LoginCredentials, string>>>({})
  const [pending, setPending] = useState(false)

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    const parsed = loginSchema.safeParse({ company_name: singleTenant ? 'standalone' : companyName, email, password })
    if (!parsed.success) {
      const nextErrors: Partial<Record<keyof LoginCredentials, string>> = {}
      for (const issue of parsed.error.issues) {
        const field = issue.path[0]
        if (field === 'company_name' || field === 'email' || field === 'password') nextErrors[field] = issue.message
      }
      setErrors(nextErrors)
      return
    }
    setErrors({})
    setPending(true)
    try {
      await onSubmit(singleTenant ? { email: parsed.data.email, password: parsed.data.password } : parsed.data)
    } finally {
      setPending(false)
    }
  }

  return (
    <form className="login-form" onSubmit={handleSubmit} noValidate>
      {!singleTenant && <div>
        <label htmlFor="login-company-name">{t('auth.companyName')}</label>
        <div className={`login-input-wrap${errors.company_name ? ' is-invalid' : ''}`}>
          <svg aria-hidden="true" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round"><path d="M3 21h18M5 21V7l7-4 7 4v14M9 9h.01M15 9h.01M9 13h.01M15 13h.01M9 17h6" /></svg>
          <input id="login-company-name" type="text" autoComplete="organization" required value={companyName}
            onChange={(event) => setCompanyName(event.target.value)} aria-invalid={Boolean(errors.company_name)}
            aria-describedby={errors.company_name ? 'company-name-error' : undefined} />
        </div>
        {errors.company_name && <p id="company-name-error" role="alert">{t(errors.company_name)}</p>}
      </div>}
      <div>
        <label htmlFor="login-email">{t('auth.email')}</label>
        <div className={`login-input-wrap${errors.email ? ' is-invalid' : ''}`}>
          <svg aria-hidden="true" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round"><rect x="3" y="5" width="18" height="14" rx="2" /><path d="m3 7 9 6 9-6" /></svg>
          <input id="login-email" type="email" autoComplete="username" value={email}
            onChange={(event) => setEmail(event.target.value)} aria-invalid={Boolean(errors.email)}
            aria-describedby={errors.email ? 'email-error' : undefined} />
        </div>
        {errors.email && <p id="email-error" role="alert">{t(errors.email)}</p>}
      </div>
      <div>
        <label htmlFor="login-password">{t('auth.password')}</label>
        <div className={`login-input-wrap${errors.password ? ' is-invalid' : ''}`}>
          <svg aria-hidden="true" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round"><rect x="5" y="11" width="14" height="10" rx="2" /><path d="M8 11V7a4 4 0 0 1 8 0v4" /></svg>
          <input id="login-password" type={showPassword ? 'text' : 'password'} autoComplete="current-password" value={password}
            onChange={(event) => setPassword(event.target.value)} aria-invalid={Boolean(errors.password)}
            aria-describedby={errors.password ? 'password-error' : undefined} />
          <button
            type="button"
            className="login-eye-btn"
            aria-label={t(showPassword ? 'auth.hidePassword' : 'auth.showPassword')}
            aria-pressed={showPassword}
            onClick={() => setShowPassword((visible) => !visible)}
          >
            {showPassword ? (
              <svg aria-hidden="true" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round"><path d="M17.94 17.94A10.9 10.9 0 0 1 12 19c-6.5 0-10-7-10-7a18.5 18.5 0 0 1 5.06-5.94M9.9 4.24A10.9 10.9 0 0 1 12 4c6.5 0 10 7 10 7a18.5 18.5 0 0 1-2.16 3.19M1 1l22 22" /></svg>
            ) : (
              <svg aria-hidden="true" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.9" strokeLinecap="round" strokeLinejoin="round"><path d="M2 12s3.5-7 10-7 10 7 10 7-3.5 7-10 7S2 12 2 12Z" /><circle cx="12" cy="12" r="3" /></svg>
            )}
          </button>
        </div>
        {errors.password && <p id="password-error" role="alert">{t(errors.password)}</p>}
      </div>
      <button type="submit" disabled={pending} aria-busy={pending}>{t('auth.submit')}</button>
    </form>
  )
}
