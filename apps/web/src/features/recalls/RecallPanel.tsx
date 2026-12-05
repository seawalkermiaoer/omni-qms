import { useState } from 'react'
import { calculateAllocationBalance, recallCategories, type AllocationBalance } from './recall'
import type { LotAllocation, RecallCase, RecallCategory, RecallQuantitiesInput } from '@/shared/types'

export interface RecallPanelProps {
  recall: RecallCase
  onSubmitQuantities: (input: RecallQuantitiesInput) => void
  asOf?: string | undefined
}

interface RowDraft {
  lotRef: string
  quantity: string
  category: RecallCategory
}

const categoryLabels: Record<RecallCategory, string> = {
  INVENTORY_HELD: '库存冻结',
  RECOVERED_PENDING_DISPOSAL: '回收待处置',
  DISPOSED: '已处置',
  IN_TRANSIT_CONTROLLED: '在途受控',
  UNRECOVERED: '未追回',
}

function emptyRow(): RowDraft {
  return { lotRef: '', quantity: '', category: 'INVENTORY_HELD' }
}

function parseQuantity(raw: string): number {
  return raw.trim() === '' ? Number.NaN : Number(raw)
}

export function RecallPanel({ recall, onSubmitQuantities, asOf }: RecallPanelProps) {
  const [affected, setAffected] = useState('')
  const [unit, setUnit] = useState('kg')
  const [rows, setRows] = useState<RowDraft[]>([emptyRow()])
  const [reason, setReason] = useState('')
  const [namedOwner, setNamedOwner] = useState('')
  const [error, setError] = useState<string | null>(null)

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
    balanceError = cause instanceof Error ? cause.message : '数量无法核对'
  }

  const handleSubmit = () => {
    if (balanceError !== null || balance === null) {
      setError(balanceError ?? '数量无法核对')
      return
    }
    if (!balance.balanced && (reason.trim() === '' || namedOwner.trim() === '')) {
      setError('差异必须给出具名说明')
      return
    }

    setError(null)
    onSubmitQuantities({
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
  }

  return (
    <section className="recall-panel">
      <h2>
        {recall.recallLevel} · {recall.scope}
      </h2>
      <p>启动时间：{recall.startedAt}</p>

      <label htmlFor="recall-affected">受影响数量</label>
      <input
        id="recall-affected"
        type="number"
        value={affected}
        onChange={(event) => setAffected(event.target.value)}
      />

      <label htmlFor="recall-unit">单位</label>
      <input
        id="recall-unit"
        type="text"
        value={unit}
        onChange={(event) => setUnit(event.target.value)}
      />

      <table className="recall-allocations">
        <thead>
          <tr>
            <th scope="col">批号</th>
            <th scope="col">数量</th>
            <th scope="col">去向</th>
            <th scope="col">操作</th>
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
                    aria-label={`批号 ${position}`}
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
                    aria-label={`数量 ${position}`}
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
                    aria-label={`去向 ${position}`}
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
                        {categoryLabels[category]}
                      </option>
                    ))}
                  </select>
                </td>
                <td>
                  <button
                    type="button"
                    aria-label={`移除批号 ${position}`}
                    disabled={rows.length === 1}
                    onClick={() => setRows((current) => current.filter((_, itemIndex) => itemIndex !== index))}
                  >
                    移除
                  </button>
                </td>
              </tr>
            )
          })}
        </tbody>
      </table>

      <button type="button" onClick={() => setRows((current) => [...current, emptyRow()])}>
        新增批号
      </button>

      {balance !== null && (
        <p className="recall-balance">
          <span>合计 {balance.accounted}</span>
          {balance.balanced ? (
            <span className="balanced">已平衡</span>
          ) : (
            <span className="unbalanced">差异 {balance.difference}</span>
          )}
        </p>
      )}

      <label htmlFor="recall-reason">差异说明</label>
      <input
        id="recall-reason"
        type="text"
        value={reason}
        onChange={(event) => setReason(event.target.value)}
      />

      <label htmlFor="recall-owner">具名责任人</label>
      <input
        id="recall-owner"
        type="text"
        value={namedOwner}
        onChange={(event) => setNamedOwner(event.target.value)}
      />

      {error !== null && <p role="alert">{error}</p>}

      <button type="button" onClick={handleSubmit}>
        提交数量核对
      </button>
    </section>
  )
}
