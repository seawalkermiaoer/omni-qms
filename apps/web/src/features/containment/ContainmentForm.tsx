import { useState } from 'react'
import { useTranslation } from '@/shared/i18n'
import type { AuthorizationKind, ContainmentActionType } from '@/shared/types'

export const containmentActionTypes: ContainmentActionType[] = [
  'LOT_HOLD',
  'LINE_STOP',
  'SHIPMENT_BLOCK',
  'RETEST',
]

export const authorizationKinds: AuthorizationKind[] = [
  'G3_SIGNATURE',
  'POLICY',
  'DELEGATION',
  'HUMAN_DECISION',
]

export interface ContainmentDraft {
  actionType: ContainmentActionType
  holdReason: string
  targetSourceSystem: string
  targetRef: string
  targetVersion: string
  authorizationKind: AuthorizationKind
  authorizationReference: string
  quantity: number
  unit: string
  deadlineAt: string
}

export interface ContainmentFormProps {
  onSubmit: (input: ContainmentDraft) => void
}

export function ContainmentForm({ onSubmit }: ContainmentFormProps) {
  const { t } = useTranslation()
  const [actionType, setActionType] = useState<ContainmentActionType>('LOT_HOLD')
  const [holdReason, setHoldReason] = useState('')
  const [targetSourceSystem, setTargetSourceSystem] = useState('')
  const [targetRef, setTargetRef] = useState('')
  const [targetVersion, setTargetVersion] = useState('')
  const [authorizationKind, setAuthorizationKind] = useState<AuthorizationKind>('HUMAN_DECISION')
  const [authorizationReference, setAuthorizationReference] = useState('')
  const [quantity, setQuantity] = useState('')
  const [unit, setUnit] = useState('kg')
  const [deadlineAt, setDeadlineAt] = useState('')
  const [error, setError] = useState<string | null>(null)

  const submit = () => {
    if (holdReason.trim() === '') {
      setError('containment.validation.holdReason')
      return
    }
    if (targetSourceSystem.trim() === '') {
      setError('containment.validation.targetSystem')
      return
    }
    if (targetRef.trim() === '') {
      setError('containment.validation.targetRef')
      return
    }
    if (targetVersion.trim() === '') {
      setError('containment.validation.targetVersion')
      return
    }
    if (authorizationReference.trim() === '') {
      setError('containment.validation.authorizationReference')
      return
    }
    const parsedQuantity = Number(quantity)
    if (!Number.isFinite(parsedQuantity) || parsedQuantity <= 0) {
      setError('containment.validation.quantity')
      return
    }
    if (unit.trim() === '') {
      setError('containment.validation.unit')
      return
    }
    if (deadlineAt.trim() === '') {
      setError('containment.validation.deadline')
      return
    }

    setError(null)
    onSubmit({
      actionType,
      holdReason: holdReason.trim(),
      targetSourceSystem: targetSourceSystem.trim(),
      targetRef: targetRef.trim(),
      targetVersion: targetVersion.trim(),
      authorizationKind,
      authorizationReference: authorizationReference.trim(),
      quantity: parsedQuantity,
      unit: unit.trim(),
      deadlineAt: deadlineAt.trim(),
    })
  }

  return (
    <section className="containment-form">
      <h3>{t('containment.submit')}</h3>
      {error !== null && <p role="alert">{t(error)}</p>}

      <label htmlFor="containment-action-type">{t('containment.actionType')}</label>
      <select
        id="containment-action-type"
        value={actionType}
        onChange={(event) => setActionType(event.target.value as ContainmentActionType)}
      >
        {containmentActionTypes.map((type) => (
          <option key={type} value={type}>
            {t(`containment.actionType.${type}`)}
          </option>
        ))}
      </select>

      <label htmlFor="containment-hold-reason">{t('containment.holdReason')}</label>
      <input
        id="containment-hold-reason"
        type="text"
        value={holdReason}
        onChange={(event) => setHoldReason(event.target.value)}
      />

      <label htmlFor="containment-target-system">{t('containment.targetSystem')}</label>
      <input
        id="containment-target-system"
        type="text"
        value={targetSourceSystem}
        onChange={(event) => setTargetSourceSystem(event.target.value)}
      />

      <label htmlFor="containment-target-ref">{t('containment.targetRef')}</label>
      <input
        id="containment-target-ref"
        type="text"
        value={targetRef}
        onChange={(event) => setTargetRef(event.target.value)}
      />

      <label htmlFor="containment-target-version">{t('containment.targetVersion')}</label>
      <input
        id="containment-target-version"
        type="text"
        value={targetVersion}
        onChange={(event) => setTargetVersion(event.target.value)}
      />

      <label htmlFor="containment-authorization-kind">{t('containment.authorizationKind')}</label>
      <select
        id="containment-authorization-kind"
        value={authorizationKind}
        onChange={(event) => setAuthorizationKind(event.target.value as AuthorizationKind)}
      >
        {authorizationKinds.map((kind) => (
          <option key={kind} value={kind}>
            {t(`containment.authorizationKind.${kind}`)}
          </option>
        ))}
      </select>

      <label htmlFor="containment-authorization-reference">{t('containment.authorizationReference')}</label>
      <input
        id="containment-authorization-reference"
        type="text"
        value={authorizationReference}
        onChange={(event) => setAuthorizationReference(event.target.value)}
      />

      <label htmlFor="containment-quantity">{t('containment.quantity')}</label>
      <input
        id="containment-quantity"
        type="number"
        value={quantity}
        onChange={(event) => setQuantity(event.target.value)}
      />

      <label htmlFor="containment-unit">{t('containment.unit')}</label>
      <input
        id="containment-unit"
        type="text"
        value={unit}
        onChange={(event) => setUnit(event.target.value)}
      />

      <label htmlFor="containment-deadline">{t('containment.deadline')}</label>
      <input
        id="containment-deadline"
        type="text"
        value={deadlineAt}
        onChange={(event) => setDeadlineAt(event.target.value)}
      />

      <button type="button" onClick={submit}>
        {t('containment.submit')}
      </button>
    </section>
  )
}
