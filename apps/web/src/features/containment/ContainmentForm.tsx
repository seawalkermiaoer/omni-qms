import { useState } from 'react'
import { translateError, useTranslation } from '@/shared/i18n'
import { DraftActions } from '@/shared/components/DraftActions'
import { useDraftState } from '@/shared/lib/useDraftState'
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
  draftScope?: string
  onSubmit: (input: ContainmentDraft) => void | Promise<void>
}

export function ContainmentForm({ draftScope, onSubmit }: ContainmentFormProps) {
  const { t } = useTranslation()
  const [values, setValues, draft] = useDraftState(draftScope ?? 'containment:new', {
    actionType: 'LOT_HOLD' as ContainmentActionType,
    holdReason: '',
    targetSourceSystem: '',
    targetRef: '',
    targetVersion: '',
    authorizationKind: 'HUMAN_DECISION' as AuthorizationKind,
    authorizationReference: '',
    quantity: '',
    unit: 'kg',
    deadlineAt: '',
  })
  const { actionType, holdReason, targetSourceSystem, targetRef, targetVersion,
    authorizationKind, authorizationReference, quantity, unit, deadlineAt } = values
  const [error, setError] = useState<string | null>(null)
  const [failure, setFailure] = useState<{ cause: unknown } | null>(null)
  const [busy, setBusy] = useState(false)

  const submit = async () => {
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

    if (busy) return
    setError(null)
    setFailure(null)
    setBusy(true)
    try {
      await onSubmit({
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
      draft.clear()
    } catch (cause) {
      setFailure({ cause })
    } finally {
      setBusy(false)
    }
  }

  return (
    <section className="containment-form" data-draft-form>
      <h3>{t('containment.submit')}</h3>
      {error !== null && <p role="alert">{t(error)}</p>}
      {failure !== null && <p role="alert">{translateError(failure.cause, 'workbench.containmentFailed')}</p>}

      <fieldset disabled={busy}>
      <label htmlFor="containment-action-type">{t('containment.actionType')}</label>
      <select
        id="containment-action-type"
        value={actionType}
        onChange={(event) => setValues({ ...values, actionType: event.target.value as ContainmentActionType })}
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
        onChange={(event) => setValues({ ...values, holdReason: event.target.value })}
      />

      <label htmlFor="containment-target-system">{t('containment.targetSystem')}</label>
      <input
        id="containment-target-system"
        type="text"
        value={targetSourceSystem}
        onChange={(event) => setValues({ ...values, targetSourceSystem: event.target.value })}
      />

      <label htmlFor="containment-target-ref">{t('containment.targetRef')}</label>
      <input
        id="containment-target-ref"
        type="text"
        value={targetRef}
        onChange={(event) => setValues({ ...values, targetRef: event.target.value })}
      />

      <label htmlFor="containment-target-version">{t('containment.targetVersion')}</label>
      <input
        id="containment-target-version"
        type="text"
        value={targetVersion}
        onChange={(event) => setValues({ ...values, targetVersion: event.target.value })}
      />

      <label htmlFor="containment-authorization-kind">{t('containment.authorizationKind')}</label>
      <select
        id="containment-authorization-kind"
        value={authorizationKind}
        onChange={(event) => setValues({ ...values, authorizationKind: event.target.value as AuthorizationKind })}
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
        onChange={(event) => setValues({ ...values, authorizationReference: event.target.value })}
      />

      <label htmlFor="containment-quantity">{t('containment.quantity')}</label>
      <input
        id="containment-quantity"
        type="number"
        value={quantity}
        onChange={(event) => setValues({ ...values, quantity: event.target.value })}
      />

      <label htmlFor="containment-unit">{t('containment.unit')}</label>
      <input
        id="containment-unit"
        type="text"
        value={unit}
        onChange={(event) => setValues({ ...values, unit: event.target.value })}
      />

      <label htmlFor="containment-deadline">{t('containment.deadline')}</label>
      <input
        id="containment-deadline"
        type="text"
        value={deadlineAt}
        onChange={(event) => setValues({ ...values, deadlineAt: event.target.value })}
      />

      <DraftActions draft={draft} busy={busy} />
      <button type="button" disabled={busy} onClick={() => void submit()}>
        {t('containment.submit')}
      </button>
      </fieldset>
    </section>
  )
}
