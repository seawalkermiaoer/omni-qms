import { useState } from 'react'
import { ClosureGate } from './ClosureGate'
import { translateError, useTranslation } from '@/shared/i18n'
import type { ActorType } from '@/shared/types'

export type SigningMeaning = 'REVIEW' | 'CLOSE'

export interface SignInput {
  password: string
  signingMeaning: SigningMeaning
}

export interface SignaturePanelProps {
  actorType: ActorType
  blockers: string[]
  onSign: (input: SignInput) => void | Promise<void>
}

export function SignaturePanel({ actorType, blockers, onSign }: SignaturePanelProps) {
  const { t } = useTranslation()
  const [password, setPassword] = useState('')
  const [signingMeaning, setSigningMeaning] = useState<SigningMeaning>('REVIEW')
  const [error, setError] = useState<{ key: string; cause?: unknown } | null>(null)

  const handleSign = async () => {
    if (password.trim() === '') {
      setError({ key: 'events.signature.passwordRequired' })
      return
    }

    setError(null)
    try {
      await onSign({ password, signingMeaning })
    } catch (cause) {
      setError({ key: 'events.signature.failed', cause })
    }
  }

  return (
    <section className="signature-panel">
      <h3>{t('events.signature.title')}</h3>
      <p>{t('events.signature.actor', { actor: t(`events.actor.${actorType}`) })}</p>

      <label htmlFor="signing-meaning">{t('events.signature.meaning')}</label>
      <select
        id="signing-meaning"
        value={signingMeaning}
        onChange={(event) => setSigningMeaning(event.target.value === 'CLOSE' ? 'CLOSE' : 'REVIEW')}
      >
        <option value="REVIEW">{t('events.signature.review')}</option>
        <option value="CLOSE">{t('events.signature.close')}</option>
      </select>

      <label htmlFor="signing-password">{t('events.signature.password')}</label>
      <input
        id="signing-password"
        type="password"
        autoComplete="current-password"
        value={password}
        onChange={(event) => setPassword(event.target.value)}
      />

      <ClosureGate
        blockers={blockers}
        actionLabel={t(signingMeaning === 'CLOSE' ? 'events.signature.confirmClose' : 'events.signature.confirmReview')}
        disabled={signingMeaning === 'CLOSE' && blockers.length > 0}
        onConfirm={() => void handleSign()}
      />

      {error !== null && <p role="alert">{translateError(error.cause, error.key)}</p>}
    </section>
  )
}
