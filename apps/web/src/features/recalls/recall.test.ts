import { describe, expect, it } from 'vitest'
import { calculateAllocationBalance } from './recall'
import type { LotAllocation } from '@/shared/types'

function allocation(
  lotRef: string,
  quantity: number,
  category: LotAllocation['category'],
): LotAllocation {
  return { lotRef, quantity, unit: 'kg', category }
}

describe('calculateAllocationBalance', () => {
  it('五类互斥去向合计等于受影响数量时平衡', () => {
    expect(
      calculateAllocationBalance(200, [
        allocation('LOT-A', 100, 'INVENTORY_HELD'),
        allocation('LOT-B', 50, 'RECOVERED_PENDING_DISPOSAL'),
        allocation('LOT-C', 50, 'UNRECOVERED'),
      ]),
    ).toEqual({
      accounted: 200,
      difference: 0,
      balanced: true,
      categories: {
        INVENTORY_HELD: 100,
        RECOVERED_PENDING_DISPOSAL: 50,
        DISPOSED: 0,
        IN_TRANSIT_CONTROLLED: 0,
        UNRECOVERED: 50,
      },
    })
  })

  it('存在差异时必须给出具名说明', () => {
    const balance = calculateAllocationBalance(260, [
      allocation('LOT-A', 100, 'INVENTORY_HELD'),
      allocation('LOT-B', 50, 'DISPOSED'),
      allocation('LOT-C', 50, 'UNRECOVERED'),
    ])

    expect(balance.accounted).toBe(200)
    expect(balance.difference).toBe(60)
    expect(balance.balanced).toBe(false)
  })

  it('拒绝负数与非整数数量', () => {
    expect(() => calculateAllocationBalance(10, [allocation('LOT-A', -1, 'DISPOSED')])).toThrow(
      'recalls.validation.quantity',
    )
    expect(() => calculateAllocationBalance(10, [allocation('LOT-A', 1.5, 'DISPOSED')])).toThrow(
      'recalls.validation.quantity',
    )
  })

  it('同一批号不能重复分配', () => {
    expect(() =>
      calculateAllocationBalance(200, [
        allocation('LOT-A', 100, 'INVENTORY_HELD'),
        allocation('LOT-A', 100, 'DISPOSED'),
      ]),
    ).toThrow('recalls.validation.duplicateLot')
  })

  it('批号不能为空', () => {
    expect(() => calculateAllocationBalance(10, [allocation('  ', 10, 'DISPOSED')])).toThrow(
      'recalls.validation.lotRequired',
    )
  })
})
