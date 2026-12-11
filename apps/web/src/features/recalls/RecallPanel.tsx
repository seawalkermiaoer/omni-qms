import { useRef, useState } from 'react'
import { DraftActions } from '@/shared/components/DraftActions'
import { useDraftState } from '@/shared/lib/useDraftState'
import { formatDateTime, formatNumber, useTranslation } from '@/shared/i18n'
import { calculateAllocationBalance, recallCategories, RecallValidationError, type AllocationBalance } from './recall'
import type { LotAllocation, RecallCase, RecallCategory, RecallQuantitiesInput } from '@/shared/types'

export interface RecallPanelProps {
  recall: RecallCase
  onSubmitQuantities: (input: RecallQuantitiesInput) => void | Promise<void>
  busy?: boolean
  asOf?: string | undefined
}

interface RowDraft {
  lotRef: string
  quantity: string
  category: RecallCategory
}

function emptyRow(): RowDraft {
  return { lotRef: '', quantity: '', category: 'INVENTORY_HELD' }
}

function parseQuantity(raw: string): number {
  return raw.trim() === '' ? Number.NaN : Number(raw)
}

const initialValues = {
  affected: '', unit: 'kg', rows: [emptyRow()] as RowDraft[], reason: '', namedOwner: '',
}

export function RecallPanel({ recall, onSubmitQuantities, asOf, busy = false }: RecallPanelProps) {
  const { t } = useTranslation()
  const formRef = useRef<HTMLElement>(null)
  const [values, setValues, draft] = useDraftState(`recalls:quantities:${recall.id}:v1`, initialValues)
  const { affected, unit, rows, reason, namedOwner } = values
  const update = <K extends keyof typeof values>(key: K, value: typeof values[K]) =>
    setValues((current) => ({ ...current, [key]: value }))
  const setRows = (change: (current: RowDraft[]) => RowDraft[]) =>
    setValues((current) => ({ ...current, rows: change(current.rows) }))
  const [error, setError] = useState<string | null>(null)
  const [submitting, setSubmitting] = useState(false)
  const pending = useRef(false)
  const disabled = busy || submitting

  const allocations: LotAllocation[] = rows.map((row) => ({
    lotRef: row.lotRef.trim(),
    quantity: parseQuantity(row.quantity),
    unit,
    category: row.category,
  }))

  let balance: AllocationBalance | null = null
  let balanceError: string | null = null
  try {
    balance = calculateAllocationBalance(parseQuantity(affected), allocations)
  } catch (cause) {
    balanceError = cause instanceof RecallValidationError ? cause.key : 'recalls.validation.balance'
  }

  const handleSubmit = async () => {
    if (busy || pending.current) return
    if (balanceError !== null || balance === null) {
      setError(balanceError ?? 'recalls.validation.balance')
      return
    }
    if (!balance.balanced && (reason.trim() === '' || namedOwner.trim() === '')) {
      setError('recalls.validation.explanation')
      return
    }

    setError(null)
    pending.current = true
    setSubmitting(true)
    try {
      await onSubmitQuantities({
        recallId: recall.id,
        asOf: asOf ?? new Date().toISOString(),
        affectedQuantity: parseQuantity(affected),
        unit,
        allocations,
        explanations: balance.balanced
          ? []
          : [
              {
                difference: balance.difference,
                reason: reason.trim(),
                namedOwner: namedOwner.trim(),
              },
            ],
      })
      draft.clear()
      formRef.current?.dispatchEvent(new CustomEvent('qms-form-submitted', { bubbles: true }))
    } catch {
      // The section renders the server error; retain the draft for retry.
    } finally {
      pending.current = false
      setSubmitting(false)
    }
  }

  return (
    <section ref={formRef} className="recall-panel" data-draft-form>
      <h2>
        {t(`recalls.level.${recall.recallLevel}`, { defaultValue: recall.recallLevel })} · {recall.scope}
      </h2>
      <p>{t('recalls.startedAtValue', { value: formatDateTime(recall.startedAt) })}</p>

      <fieldset disabled={disabled}>
      <label htmlFor="recall-affected">{t('recalls.affected')}</label>
      <input
        id="recall-affected"
        type="number"
        value={affected}
        onChange={(event) => update('affected', event.target.value)}
      />

      <label htmlFor="recall-unit">{t('recalls.unit')}</label>
      <input
        id="recall-unit"
        type="text"
        value={unit}
        onChange={(event) => update('unit', event.target.value)}
      />

      <table className="recall-allocations">
        <thead>
          <tr>
            <th scope="col">{t('recalls.lot')}</th>
            <th scope="col">{t('recalls.quantity')}</th>
            <th scope="col">{t('recalls.category')}</th>
            <th scope="col">{t('recalls.actions')}</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((row, index) => {
            const position = index + 1
            return (
              <tr key={position}>
                <td>
                  <input
                    type="text"
                    aria-label={t('recalls.lotRow', { position: formatNumber(position) })}
                    value={row.lotRef}
                    onChange={(event) =>
                      setRows((current) =>
                        current.map((item, itemIndex) =>
                          itemIndex === index ? { ...item, lotRef: event.target.value } : item,
                        ),
                      )
                    }
                  />
                </td>
                <td>
                  <input
                    type="number"
                    aria-label={t('recalls.quantityRow', { position: formatNumber(position) })}
                    value={row.quantity}
                    onChange={(event) =>
                      setRows((current) =>
                        current.map((item, itemIndex) =>
                          itemIndex === index ? { ...item, quantity: event.target.value } : item,
                        ),
                      )
                    }
                  />
                </td>
                <td>
                  <select
                    aria-label={t('recalls.categoryRow', { position: formatNumber(position) })}
                    value={row.category}
                    onChange={(event) =>
                      setRows((current) =>
                        current.map((item, itemIndex) =>
                          itemIndex === index
                            ? { ...item, category: event.target.value as RecallCategory }
                            : item,
                        ),
                      )
                    }
                  >
                    {recallCategories.map((category) => (
                      <option key={category} value={category}>
                        {t(`recalls.category.${category}`, { defaultValue: category })}
                      </option>
                    ))}
                  </select>
                </td>
                <td>
                  <button
                    type="button"
                    data-draft-change
                    aria-label={t('recalls.removeRow', { position: formatNumber(position) })}
                    disabled={rows.length === 1}
                    onClick={() => setRows((current) => current.filter((_, itemIndex) => itemIndex !== index))}
                  >
                    {t('recalls.remove')}
                  </button>
                </td>
              </tr>
            )
          })}
        </tbody>
      </table>

      <button type="button" data-draft-change onClick={() => setRows((current) => [...current, emptyRow()])}>
        {t('recalls.addLot')}
      </button>

      {balance !== null && (
        <p className="recall-balance">
          <span>{t('recalls.total', { value: formatNumber(balance.accounted) })}</span>
          {balance.balanced ? (
            <span className="balanced">{t('recalls.balanced')}</span>
          ) : (
            <span className="unbalanced">{t('recalls.difference', { value: formatNumber(balance.difference) })}</span>
          )}
        </p>
      )}

      <label htmlFor="recall-reason">{t('recalls.reason')}</label>
      <input
        id="recall-reason"
        type="text"
        value={reason}
        onChange={(event) => update('reason', event.target.value)}
      />

      <label htmlFor="recall-owner">{t('recalls.namedOwner')}</label>
      <input
        id="recall-owner"
        type="text"
        value={namedOwner}
        onChange={(event) => update('namedOwner', event.target.value)}
      />

      {error !== null && <p role="alert">{t(error)}</p>}

      <button type="button" disabled={disabled} onClick={handleSubmit}>
        {t('recalls.submitQuantities')}
      </button>
      </fieldset>
      <DraftActions draft={draft} busy={disabled} />
    </section>
  )
}
