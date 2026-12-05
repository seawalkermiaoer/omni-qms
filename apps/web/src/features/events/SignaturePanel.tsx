import { useState } from 'react'
import { ClosureGate } from './ClosureGate'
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
  const [password, setPassword] = useState('')
  const [signingMeaning, setSigningMeaning] = useState<SigningMeaning>('REVIEW')
  const [error, setError] = useState('')

  const handleSign = async () => {
    if (password.trim() === '') {
      setError('必须输入签署密码')
      return
    }

    setError('')
    try {
      await onSign({ password, signingMeaning })
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : '签署失败')
    }
  }

  return (
    <section className="signature-panel">
      <h3>电子签名</h3>
      <p>当前身份：{actorType}</p>

      <label htmlFor="signing-meaning">签名含义</label>
      <select
        id="signing-meaning"
        value={signingMeaning}
        onChange={(event) => setSigningMeaning(event.target.value === 'CLOSE' ? 'CLOSE' : 'REVIEW')}
      >
        <option value="REVIEW">审阅确认</option>
        <option value="CLOSE">关闭放行</option>
      </select>

      <label htmlFor="signing-password">签署密码</label>
      <input
        id="signing-password"
        type="password"
        autoComplete="current-password"
        value={password}
        onChange={(event) => setPassword(event.target.value)}
      />

      <ClosureGate
        blockers={blockers}
        actionLabel={signingMeaning === 'CLOSE' ? '确认签署并关闭' : '确认签署审阅'}
        disabled={signingMeaning === 'CLOSE' && blockers.length > 0}
        onConfirm={() => void handleSign()}
      />

      {error !== '' && <p role="alert">{error}</p>}
    </section>
  )
}
