import { useState } from 'react'
import type { ContainmentAction } from '@/shared/types'

export const containmentActionTypes: ContainmentAction['actionType'][] = [
  'LOT_HOLD',
  'LINE_STOP',
  'SHIPMENT_BLOCK',
  'RETEST',
]

const actionTypeLabels: Record<ContainmentAction['actionType'], string> = {
  LOT_HOLD: '批次冻结',
  LINE_STOP: '产线停机',
  SHIPMENT_BLOCK: '发运拦截',
  RETEST: '复检',
}

export interface ContainmentDraft {
  actionType: ContainmentAction['actionType']
  holdReason: string
  targetSourceSystem: string
  targetRef: string
  quantity: number
  unit: string
  deadlineAt: string
}

export interface ContainmentFormProps {
  onSubmit: (input: ContainmentDraft) => void
}

export function ContainmentForm({ onSubmit }: ContainmentFormProps) {
  const [actionType, setActionType] = useState<ContainmentAction['actionType']>('LOT_HOLD')
  const [holdReason, setHoldReason] = useState('')
  const [targetSourceSystem, setTargetSourceSystem] = useState('')
  const [targetRef, setTargetRef] = useState('')
  const [quantity, setQuantity] = useState('')
  const [unit, setUnit] = useState('kg')
  const [deadlineAt, setDeadlineAt] = useState('')
  const [error, setError] = useState<string | null>(null)

  const submit = () => {
    if (holdReason.trim() === '') {
      setError('必须填写围堵原因')
      return
    }
    if (targetSourceSystem.trim() === '') {
      setError('必须填写目标系统')
      return
    }
    if (targetRef.trim() === '') {
      setError('必须填写目标对象')
      return
    }
    const parsedQuantity = Number(quantity)
    if (!Number.isFinite(parsedQuantity) || parsedQuantity <= 0) {
      setError('数量必须为正数')
      return
    }
    if (unit.trim() === '') {
      setError('必须填写单位')
      return
    }
    if (deadlineAt.trim() === '') {
      setError('必须填写截止时间')
      return
    }

    setError(null)
    onSubmit({
      actionType,
      holdReason: holdReason.trim(),
      targetSourceSystem: targetSourceSystem.trim(),
      targetRef: targetRef.trim(),
      quantity: parsedQuantity,
      unit: unit.trim(),
      deadlineAt: deadlineAt.trim(),
    })
  }

  return (
    <section className="containment-form">
      <h3>发起围堵</h3>
      {error !== null && <p role="alert">{error}</p>}

      <label htmlFor="containment-action-type">动作类型</label>
      <select
        id="containment-action-type"
        value={actionType}
        onChange={(event) =>
          setActionType(event.target.value as ContainmentAction['actionType'])
        }
      >
        {containmentActionTypes.map((type) => (
          <option key={type} value={type}>
            {actionTypeLabels[type]}
          </option>
        ))}
      </select>

      <label htmlFor="containment-hold-reason">围堵原因</label>
      <input
        id="containment-hold-reason"
        type="text"
        value={holdReason}
        onChange={(event) => setHoldReason(event.target.value)}
      />

      <label htmlFor="containment-target-system">目标系统</label>
      <input
        id="containment-target-system"
        type="text"
        value={targetSourceSystem}
        onChange={(event) => setTargetSourceSystem(event.target.value)}
      />

      <label htmlFor="containment-target-ref">目标对象</label>
      <input
        id="containment-target-ref"
        type="text"
        value={targetRef}
        onChange={(event) => setTargetRef(event.target.value)}
      />

      <label htmlFor="containment-quantity">数量</label>
      <input
        id="containment-quantity"
        type="number"
        value={quantity}
        onChange={(event) => setQuantity(event.target.value)}
      />

      <label htmlFor="containment-unit">单位</label>
      <input
        id="containment-unit"
        type="text"
        value={unit}
        onChange={(event) => setUnit(event.target.value)}
      />

      <label htmlFor="containment-deadline">截止时间</label>
      <input
        id="containment-deadline"
        type="text"
        value={deadlineAt}
        onChange={(event) => setDeadlineAt(event.target.value)}
      />

      <button type="button" onClick={submit}>
        发起围堵
      </button>
    </section>
  )
}
