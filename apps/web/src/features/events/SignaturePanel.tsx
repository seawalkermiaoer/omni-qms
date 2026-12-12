import { useRef, useState } from 'react'
import { KeyRound } from 'lucide-react'
import { ClosureGate } from './ClosureGate'
import { DraftActions } from '@/shared/components/DraftActions'
import { useDraftState } from '@/shared/lib/useDraftState'
import { translateError, useTranslation } from '@/shared/i18n'
import type { ActorType } from '@/shared/types'
import { Badge } from '@/components/ui/badge'
import { CustomSelect } from '@/components/ui/custom-select'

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
    <section ref={formRef} className="signature-panel flex flex-col gap-3.5" data-draft-form>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <h3 className="m-0 flex items-center gap-1.5 text-sm font-semibold">
          <KeyRound aria-hidden="true" className="h-3.5 w-3.5 text-[var(--signal-bright)]" />
          {t('events.signature.title')}
        </h3>
        <Badge variant="outline">{t('events.signature.actor', { actor: t(`events.actor.${actorType}`) })}</Badge>
      </div>

      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        <div className="flex flex-col gap-1.5">
          <label htmlFor="signing-meaning" className="!m-0">{t('events.signature.meaning')}</label>
          <CustomSelect
            id="signing-meaning"
            disabled={busy}
            value={signingMeaning}
            onChange={(next) => setValues({ signingMeaning: next === 'CLOSE' ? 'CLOSE' : 'REVIEW' })}
            options={[
              { value: 'REVIEW', label: t('events.signature.review') },
              { value: 'CLOSE', label: t('events.signature.close') },
            ]}
          />
        </div>

        <div className="flex flex-col gap-1.5">
          <label htmlFor="signing-password" className="!m-0">{t('events.signature.password')}</label>
          <input
            id="signing-password"
            className="ui-compact-input"
            disabled={busy}
            type="password"
            autoComplete="current-password"
            value={password}
            onChange={(event) => setPassword(event.target.value)}
          />
        </div>
      </div>

      <p className="muted m-0 text-xs text-[var(--subtle)]">{t('events.signature.draftHint')}</p>

      <ClosureGate
        blockers={blockers}
        actionLabel={t(signingMeaning === 'CLOSE' ? 'events.signature.confirmClose' : 'events.signature.confirmReview')}
        disabled={busy || (signingMeaning === 'CLOSE' && blockers.length > 0)}
        onConfirm={() => void handleSign()}
      />

      <DraftActions draft={draft} busy={busy} />

      {error !== null && <p role="alert">{translateError(error.cause, error.key)}</p>}
    </section>
  )
}
