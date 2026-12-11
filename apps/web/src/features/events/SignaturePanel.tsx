import { useRef, useState } from 'react'
import { ClosureGate } from './ClosureGate'
import { DraftActions } from '@/shared/components/DraftActions'
import { useDraftState } from '@/shared/lib/useDraftState'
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
  draftScope?: string
}

export function SignaturePanel({ actorType, blockers, onSign, draftScope }: SignaturePanelProps) {
  const { t } = useTranslation()
  const formRef = useRef<HTMLElement>(null)
  const [password, setPassword] = useState('')
  const [busy, setBusy] = useState(false)
  const [values, setValues, draft] = useDraftState(draftScope ?? 'event:signature', { signingMeaning: 'REVIEW' as SigningMeaning })
  const { signingMeaning } = values
  const [error, setError] = useState<{ key: string; cause?: unknown } | null>(null)

  const handleSign = async () => {
    if (password.trim() === '') {
      setError({ key: 'events.signature.passwordRequired' })
      return
    }

    if (busy) return
    setError(null)
    setBusy(true)
    try {
      await onSign({ password, signingMeaning })
      draft.clear()
      setPassword('')
      formRef.current?.dispatchEvent(new CustomEvent('qms-form-submitted', { bubbles: true }))
    } catch (cause) {
      setError({ key: 'events.signature.failed', cause })
    } finally {
      setBusy(false)
    }
  }

  return (
    <section ref={formRef} className="signature-panel" data-draft-form>
      <h3>{t('events.signature.title')}</h3>
      <p>{t('events.signature.actor', { actor: t(`events.actor.${actorType}`) })}</p>

      <label htmlFor="signing-meaning">{t('events.signature.meaning')}</label>
      <select
        id="signing-meaning"
        disabled={busy}
        value={signingMeaning}
        onChange={(event) => setValues({ signingMeaning: event.target.value === 'CLOSE' ? 'CLOSE' : 'REVIEW' })}
      >
        <option value="REVIEW">{t('events.signature.review')}</option>
        <option value="CLOSE">{t('events.signature.close')}</option>
      </select>

      <label htmlFor="signing-password">{t('events.signature.password')}</label>
      <input
        id="signing-password"
        disabled={busy}
        type="password"
        autoComplete="current-password"
        value={password}
        onChange={(event) => setPassword(event.target.value)}
      />

      <p className="muted">{t('events.signature.draftHint')}</p>
      <DraftActions draft={draft} busy={busy} />
      <ClosureGate
        blockers={blockers}
        actionLabel={t(signingMeaning === 'CLOSE' ? 'events.signature.confirmClose' : 'events.signature.confirmReview')}
        disabled={busy || (signingMeaning === 'CLOSE' && blockers.length > 0)}
        onConfirm={() => void handleSign()}
      />

      {error !== null && <p role="alert">{translateError(error.cause, error.key)}</p>}
    </section>
  )
}
