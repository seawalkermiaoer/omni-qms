import { useState, type FormEvent } from 'react'
import { z } from 'zod'
import { useTranslation } from '@/shared/i18n'

const loginSchema = z.object({
  email: z.string().email('auth.emailInvalid'),
  password: z.string().min(8, 'auth.passwordShort'),
})

export interface LoginCredentials {
  email: string
  password: string
}

export interface LoginFormProps {
  onSubmit: (credentials: LoginCredentials) => void | Promise<void>
}

export function LoginForm({ onSubmit }: LoginFormProps) {
  const { t } = useTranslation()
  const [email, setEmail] = useState('')
  const [password, setPassword] = useState('')
  const [errors, setErrors] = useState<Partial<Record<keyof LoginCredentials, string>>>({})
  const [pending, setPending] = useState(false)

  const handleSubmit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault()
    const parsed = loginSchema.safeParse({ email, password })
    if (!parsed.success) {
      const nextErrors: Partial<Record<keyof LoginCredentials, string>> = {}
      for (const issue of parsed.error.issues) {
        const field = issue.path[0]
        if (field === 'email' || field === 'password') nextErrors[field] = issue.message
      }
      setErrors(nextErrors)
      return
    }
    setErrors({})
    setPending(true)
    try {
      await onSubmit(parsed.data)
    } finally {
      setPending(false)
    }
  }

  return (
    <form className="login-form" onSubmit={handleSubmit} noValidate>
      <div>
        <label htmlFor="login-email">{t('auth.email')}</label>
        <input id="login-email" type="email" autoComplete="username" value={email}
          onChange={(event) => setEmail(event.target.value)} aria-invalid={Boolean(errors.email)}
          aria-describedby={errors.email ? 'email-error' : undefined} />
        {errors.email && <p id="email-error" role="alert">{t(errors.email)}</p>}
      </div>
      <div>
        <label htmlFor="login-password">{t('auth.password')}</label>
        <input id="login-password" type="password" autoComplete="current-password" value={password}
          onChange={(event) => setPassword(event.target.value)} aria-invalid={Boolean(errors.password)}
          aria-describedby={errors.password ? 'password-error' : undefined} />
        {errors.password && <p id="password-error" role="alert">{t(errors.password)}</p>}
      </div>
      <button type="submit" disabled={pending} aria-busy={pending}>{t('auth.submit')}</button>
    </form>
  )
}
