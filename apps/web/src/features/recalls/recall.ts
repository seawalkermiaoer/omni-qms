import type { LotAllocation, RecallCategory } from '@/shared/types'

export interface AllocationBalance {
  accounted: number
  difference: number
  balanced: boolean
  categories: Record<RecallCategory, number>
}

export const recallCategories: RecallCategory[] = [
  'INVENTORY_HELD',
  'RECOVERED_PENDING_DISPOSAL',
  'DISPOSED',
  'IN_TRANSIT_CONTROLLED',
  'UNRECOVERED',
]

export function calculateAllocationBalance(
  affected: number,
  allocations: LotAllocation[],
): AllocationBalance {
  if (!Number.isInteger(affected) || affected < 0) {
    throw new Error('召回数量必须为非负整数')
  }

  const categories: Record<RecallCategory, number> = {
    INVENTORY_HELD: 0,
    RECOVERED_PENDING_DISPOSAL: 0,
    DISPOSED: 0,
    IN_TRANSIT_CONTROLLED: 0,
    UNRECOVERED: 0,
  }
  const seen = new Set<string>()

  for (const allocation of allocations) {
    const lotRef = allocation.lotRef.trim()
    if (lotRef === '') throw new Error('批号不能为空')
    if (seen.has(lotRef)) throw new Error('同一批号不能重复分配')
    seen.add(lotRef)
    if (!Number.isInteger(allocation.quantity) || allocation.quantity < 0) {
      throw new Error('召回数量必须为非负整数')
    }
    categories[allocation.category] += allocation.quantity
  }

  const accounted = recallCategories.reduce((sum, category) => sum + categories[category], 0)
  const difference = affected - accounted
  return { accounted, difference, balanced: difference === 0, categories }
}
