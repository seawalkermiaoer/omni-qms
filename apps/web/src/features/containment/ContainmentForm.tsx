import { useState } from 'react'
import { Send } from 'lucide-react'
import { translateError, useTranslation } from '@/shared/i18n'
import { DraftActions } from '@/shared/components/DraftActions'
import { useDraftState } from '@/shared/lib/useDraftState'
import type { AuthorizationKind, ContainmentActionType } from '@/shared/types'
import { Button } from '@/components/ui/button'
import { CustomSelect } from '@/components/ui/custom-select'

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
    <section className="containment-form flex flex-col gap-4" data-draft-form>
      <h3 className="m-0 text-sm font-semibold">{t('containment.submit')}</h3>
      {error !== null && <p role="alert">{t(error)}</p>}
      {failure !== null && <p role="alert">{translateError(failure.cause, 'workbench.containmentFailed')}</p>}

      <fieldset disabled={busy} className="grid gap-3">
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div className="flex flex-col gap-1.5">
            <label htmlFor="containment-action-type" className="!m-0">{t('containment.actionType')}</label>
            <CustomSelect
              id="containment-action-type"
              disabled={busy}
              value={actionType}
              onChange={(next) => setValues({ ...values, actionType: next as ContainmentActionType })}
              options={containmentActionTypes.map((type) => ({
                value: type,
                label: t(`containment.actionType.${type}`),
              }))}
            />
          </div>
          <div className="flex flex-col gap-1.5">
            <label htmlFor="containment-target-system" className="!m-0">{t('containment.targetSystem')}</label>
            <input id="containment-target-system" type="text" className="ui-compact-input" value={targetSourceSystem}
              onChange={(event) => setValues({ ...values, targetSourceSystem: event.target.value })} />
          </div>
        </div>

        <div className="flex flex-col gap-1.5">
          <label htmlFor="containment-hold-reason" className="!m-0">{t('containment.holdReason')}</label>
          <input id="containment-hold-reason" type="text" className="ui-compact-input" value={holdReason}
            onChange={(event) => setValues({ ...values, holdReason: event.target.value })} />
        </div>

        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div className="flex flex-col gap-1.5">
            <label htmlFor="containment-target-ref" className="!m-0">{t('containment.targetRef')}</label>
            <input id="containment-target-ref" type="text" className="ui-compact-input" value={targetRef}
              onChange={(event) => setValues({ ...values, targetRef: event.target.value })} />
          </div>
          <div className="flex flex-col gap-1.5">
            <label htmlFor="containment-target-version" className="!m-0">{t('containment.targetVersion')}</label>
            <input id="containment-target-version" type="text" className="ui-compact-input" value={targetVersion}
              onChange={(event) => setValues({ ...values, targetVersion: event.target.value })} />
          </div>
        </div>

        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div className="flex flex-col gap-1.5">
            <label htmlFor="containment-authorization-kind" className="!m-0">{t('containment.authorizationKind')}</label>
            <CustomSelect
              id="containment-authorization-kind"
              disabled={busy}
              value={authorizationKind}
              onChange={(next) => setValues({ ...values, authorizationKind: next as AuthorizationKind })}
              options={authorizationKinds.map((kind) => ({
                value: kind,
                label: t(`containment.authorizationKind.${kind}`),
              }))}
            />
          </div>
          <div className="flex flex-col gap-1.5">
            <label htmlFor="containment-authorization-reference" className="!m-0">{t('containment.authorizationReference')}</label>
            <input id="containment-authorization-reference" type="text" className="ui-compact-input" value={authorizationReference}
              onChange={(event) => setValues({ ...values, authorizationReference: event.target.value })} />
          </div>
        </div>

        <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
          <div className="flex flex-col gap-1.5">
            <label htmlFor="containment-quantity" className="!m-0">{t('containment.quantity')}</label>
            <input id="containment-quantity" type="number" className="ui-compact-input" value={quantity}
              onChange={(event) => setValues({ ...values, quantity: event.target.value })} />
          </div>
          <div className="flex flex-col gap-1.5">
            <label htmlFor="containment-unit" className="!m-0">{t('containment.unit')}</label>
            <input id="containment-unit" type="text" className="ui-compact-input" value={unit}
              onChange={(event) => setValues({ ...values, unit: event.target.value })} />
          </div>
          <div className="flex flex-col gap-1.5">
            <label htmlFor="containment-deadline" className="!m-0">{t('containment.deadline')}</label>
            <input id="containment-deadline" type="text" className="ui-compact-input" value={deadlineAt}
              onChange={(event) => setValues({ ...values, deadlineAt: event.target.value })} />
          </div>
        </div>
      </fieldset>

      <div className="record-form-actions">
        <DraftActions draft={draft} busy={busy} />
        <Button type="button" size="sm" disabled={busy} onClick={() => void submit()}>
          <Send aria-hidden="true" className="h-3.5 w-3.5" />
          {t('containment.submit')}
        </Button>
      </div>
    </section>
  )
}
