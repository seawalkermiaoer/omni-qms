import { useRef, useState } from 'react'
import { Check, Plus, Trash2 } from 'lucide-react'
import { DraftActions } from '@/shared/components/DraftActions'
import { useDraftState } from '@/shared/lib/useDraftState'
import { formatDateTime, formatNumber, useTranslation } from '@/shared/i18n'
import { calculateAllocationBalance, recallCategories, RecallValidationError, type AllocationBalance } from './recall'
import type { LotAllocation, RecallCase, RecallCategory, RecallQuantitiesInput } from '@/shared/types'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { CustomSelect } from '@/components/ui/custom-select'
import { Separator } from '@/components/ui/separator'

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
    <section ref={formRef} className="recall-panel flex flex-col gap-4" data-draft-form>
      <div className="flex flex-col gap-1.5 rounded-lg border border-[var(--rule)] bg-[var(--surface-subtle)] p-3">
        <div className="flex flex-wrap items-center gap-2">
          <Badge variant={recall.recallLevel === 'LEVEL_1' ? 'destructive' : 'warning'}>
            {t(`recalls.level.${recall.recallLevel}`, { defaultValue: recall.recallLevel })}
          </Badge>
          <span className="font-mono text-[11px] text-[var(--subtle)]">
            {t('recalls.startedAtValue', { value: formatDateTime(recall.startedAt) })}
          </span>
        </div>
        <h2 className="m-0 text-sm font-semibold text-[var(--ink)]">
          {t(`recalls.level.${recall.recallLevel}`, { defaultValue: recall.recallLevel })} · {recall.scope}
        </h2>
      </div>

      <fieldset disabled={disabled} className="grid gap-4">
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div className="flex flex-col gap-1.5">
            <label htmlFor="recall-affected" className="!m-0">{t('recalls.affected')}</label>
            <input
              id="recall-affected"
              type="number"
              className="ui-compact-input"
              value={affected}
              onChange={(event) => update('affected', event.target.value)}
            />
          </div>
          <div className="flex flex-col gap-1.5">
            <label htmlFor="recall-unit" className="!m-0">{t('recalls.unit')}</label>
            <input
              id="recall-unit"
              type="text"
              className="ui-compact-input"
              value={unit}
              onChange={(event) => update('unit', event.target.value)}
            />
          </div>
        </div>

        <div className="flex flex-col gap-2.5">
          <div className="overflow-x-auto rounded-lg border border-[var(--rule)]">
            <table className="recall-allocations w-full border-collapse">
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
                          className="ui-compact-input"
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
                          className="ui-compact-input"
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
                        <CustomSelect
                          ariaLabel={t('recalls.categoryRow', { position: formatNumber(position) })}
                          disabled={disabled}
                          value={row.category}
                          onChange={(next) =>
                            setRows((current) =>
                              current.map((item, itemIndex) =>
                                itemIndex === index
                                  ? { ...item, category: next as RecallCategory }
                                  : item,
                              ),
                            )
                          }
                          options={recallCategories.map((category) => ({
                            value: category,
                            label: t(`recalls.category.${category}`, { defaultValue: category }),
                          }))}
                        />
                      </td>
                      <td>
                        <Button
                          type="button"
                          variant="ghost"
                          size="xs"
                          data-draft-change
                          aria-label={t('recalls.removeRow', { position: formatNumber(position) })}
                          disabled={rows.length === 1}
                          onClick={() => setRows((current) => current.filter((_, itemIndex) => itemIndex !== index))}
                        >
                          <Trash2 aria-hidden="true" className="h-3.5 w-3.5" />
                          {t('recalls.remove')}
                        </Button>
                      </td>
                    </tr>
                  )
                })}
              </tbody>
            </table>
          </div>

          <div className="flex flex-wrap items-center justify-between gap-2">
            <Button
              type="button"
              variant="outline"
              size="xs"
              data-draft-change
              onClick={() => setRows((current) => [...current, emptyRow()])}
            >
              <Plus aria-hidden="true" className="h-3.5 w-3.5" />
              {t('recalls.addLot')}
            </Button>

            {balance !== null && (
              <p className="recall-balance m-0 flex items-center gap-2 text-xs">
                <span className="font-mono font-medium text-[var(--slate)]">
                  {t('recalls.total', { value: formatNumber(balance.accounted) })}
                </span>
                {balance.balanced ? (
                  <Badge variant="success" className="balanced">{t('recalls.balanced')}</Badge>
                ) : (
                  <Badge variant="warning" className="unbalanced">
                    {t('recalls.difference', { value: formatNumber(balance.difference) })}
                  </Badge>
                )}
              </p>
            )}
          </div>
        </div>

        <Separator />

        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
          <div className="flex flex-col gap-1.5">
            <label htmlFor="recall-reason" className="!m-0">{t('recalls.reason')}</label>
            <input
              id="recall-reason"
              type="text"
              className="ui-compact-input"
              value={reason}
              onChange={(event) => update('reason', event.target.value)}
            />
          </div>
          <div className="flex flex-col gap-1.5">
            <label htmlFor="recall-owner" className="!m-0">{t('recalls.namedOwner')}</label>
            <input
              id="recall-owner"
              type="text"
              className="ui-compact-input"
              value={namedOwner}
              onChange={(event) => update('namedOwner', event.target.value)}
            />
          </div>
        </div>

        {error !== null && <p role="alert">{t(error)}</p>}
      </fieldset>

      <div className="record-form-actions">
        <DraftActions draft={draft} busy={disabled} />
        <Button type="button" size="sm" disabled={disabled} onClick={handleSubmit}>
          <Check aria-hidden="true" className="h-3.5 w-3.5" />
          {t('recalls.submitQuantities')}
        </Button>
      </div>
    </section>
  )
}
