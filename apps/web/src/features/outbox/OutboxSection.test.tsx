import { describe, expect, it, vi } from 'vitest'
import { act, render, screen, waitFor } from '@testing-library/react'
import { formatDateTime, i18n } from '@/shared/i18n'
import userEvent from '@testing-library/user-event'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { OutboxSection } from '@/features/outbox/OutboxSection'
import type { QmsDataApi } from '@/shared/api/data'
import type { OutboxMessage } from '@/shared/types'

const deadLetter: OutboxMessage = {
  id: 'outbox-1',
  status: 'DEAD_LETTER',
  attempts: 5,
  maxAttempts: 5,
  commandId: 'CMD-1',
  targetSystem: 'WMS',
  targetRef: 'LOT-2026-0001',
  lastError: 'HTTP 503',
  claimedBy: null,
  claimExpiresAt: null,
  nextAttemptAt: null,
  deadLetteredAt: '2026-12-05T00:10:00Z',
  publishedAt: null,
  createdAt: '2026-12-05T00:00:00Z',
}

const replayed: OutboxMessage = {
  ...deadLetter,
  status: 'PENDING',
  attempts: 0,
  lastError: null,
  deadLetteredAt: null,
}

const delivered: OutboxMessage = {
  ...deadLetter,
  id: 'outbox-2',
  status: 'PUBLISHED',
  attempts: 1,
  targetRef: 'LOT-DELIVERED',
  lastError: null,
  publishedAt: '2026-12-05T00:20:00Z',
}

function fakeApi(overrides: Partial<QmsDataApi> = {}): QmsDataApi {
  return {
    createEventFromSource: vi.fn(async () => { throw new Error('unused') }),
    listCapas: vi.fn(async () => []),
    listEvents: vi.fn(async () => []),
    getEvent: vi.fn(async () => {
      throw new Error('unused')
    }),
    reviseEvent: vi.fn(async () => undefined),
    signEvent: vi.fn(async () => undefined),
    transitionEvent: vi.fn(async () => undefined),
    listContainmentActions: vi.fn(async () => []),
    createContainmentAction: vi.fn(async () => {
      throw new Error('unused')
    }),
    listAuditEntries: vi.fn(async () => []),
    verifyAuditChain: vi.fn(async () => ({
      valid: true,
      checkedRows: 0,
      brokenSeqId: null,
      tipHash: null,
      limitation: '',
    })),
    runAutoOq: vi.fn(async () => ({
      cases: [],
      disclaimer: '',
      goldenLoop: [],
      goldenLoopNote: '',
      substitutesForCustomerAcceptance: false,
    })),
    createCapa: vi.fn(async () => {
      throw new Error('unused')
    }),
    submitCapaEffectiveness: vi.fn(async () => {
      throw new Error('unused')
    }),
    createRecall: vi.fn(async () => {
      throw new Error('unused')
    }),
    listRecalls: vi.fn(async () => []),
    submitRecallQuantities: vi.fn(async () => {
      throw new Error('unused')
    }),
    listOutboxMessages: vi.fn(async () => [deadLetter, delivered]),
    replayOutboxMessage: vi.fn(async () => replayed),
    listSourceFreshness: vi.fn(async () => []),
    ...overrides,
  }
}

async function renderSection(api: QmsDataApi, open = true) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  })
  const view = render(
    <QueryClientProvider client={queryClient}>
      <OutboxSection api={api} />
    </QueryClientProvider>,
  )
  if (open) await userEvent.click(await screen.findByRole('button', { name: / · LOT-2026-0001$/ }))
  return view
}

describe('未送达指令区块', () => {
  it('默认仅展示消息列表，不自动展开或允许人工新增指令', async () => {
    await renderSection(fakeApi(), false)
    await screen.findByRole('button', { name: 'WMS · LOT-2026-0001' })
    expect(screen.queryByLabelText('重放原因')).not.toBeInTheDocument()
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: '新增记录' })).not.toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: 'WMS · LOT-2026-0001' }))
    expect(await screen.findByLabelText('重放原因')).toBeInTheDocument()
    expect(screen.getByRole('dialog')).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(screen.queryByLabelText('重放原因')).not.toBeInTheDocument()
  })

  it('重放原因按消息隔离，失败保留草稿，成功清除', async () => {
    const another = { ...deadLetter, id: 'outbox-3', targetRef: 'LOT-OTHER' }
    const api = fakeApi({
      listOutboxMessages: vi.fn(async () => [deadLetter, another]),
      replayOutboxMessage: vi.fn().mockRejectedValueOnce(new Error('SOURCE_UNAVAILABLE')).mockResolvedValue(replayed),
    })
    await renderSection(api)
    await userEvent.click(screen.getByRole('button', { name: '保存草稿' }))
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
    expect(api.replayOutboxMessage).not.toHaveBeenCalled()
    await userEvent.type(screen.getByLabelText('重放原因'), '原消息重试')
    await userEvent.click(screen.getByRole('button', { name: '保存草稿' }))
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    await userEvent.click(screen.getByRole('button', { name: 'WMS · LOT-OTHER' }))
    expect(screen.getByLabelText('重放原因')).toHaveValue('')
    expect(screen.queryByRole('button', { name: '删除已存草稿' })).not.toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    await userEvent.click(screen.getByRole('button', { name: 'WMS · LOT-2026-0001' }))
    expect(screen.getByLabelText('重放原因')).toHaveValue('原消息重试')
    await userEvent.click(screen.getByRole('button', { name: '人工重放' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('SOURCE_UNAVAILABLE')
    expect(screen.getByLabelText('重放原因')).toHaveValue('原消息重试')
    expect(screen.getByRole('button', { name: '删除已存草稿' })).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: '人工重放' }))
    expect(await screen.findByText('已重放：待发送 · 尝试 0 / 5')).toBeInTheDocument()
    expect(screen.getByLabelText('重放原因')).toHaveValue('')
    expect(screen.queryByRole('button', { name: '删除已存草稿' })).not.toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    await userEvent.click(screen.getByRole('button', { name: 'WMS · LOT-OTHER' }))
    expect(screen.queryByText(/已重放：/)).not.toBeInTheDocument()
  })

  it('switches replay validation, statuses and timestamps without changing the command', async () => {
    const api = fakeApi()
    await renderSection(api)
    await userEvent.click(await screen.findByRole('button', { name: '人工重放' }))
    expect(screen.getByRole('alert')).toHaveTextContent('重放必须填写原因')
    await act(async () => { await i18n.changeLanguage('en') })
    expect(screen.getByRole('navigation', { name: 'Undelivered commands' })).toBeInTheDocument()
    expect(screen.getByRole('alert')).toHaveTextContent('A reason is required for replay')
    expect(screen.getByText('Status: Dead letter')).toBeInTheDocument()
    expect(screen.getByText(formatDateTime(deadLetter.deadLetteredAt))).toBeInTheDocument()
    expect(screen.getByText('HTTP 503')).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'WMS · LOT-DELIVERED' })).not.toBeInTheDocument()
    await userEvent.type(screen.getByLabelText('Replay reason'), '原始重放原因')
    await userEvent.click(screen.getByRole('button', { name: 'Replay manually' }))
    expect(await screen.findByText('Replayed: Pending · Attempts 0 / 5')).toBeInTheDocument()
    expect(api.replayOutboxMessage).toHaveBeenCalledWith({ outboxId: 'outbox-1', reason: '原始重放原因' })
  })

  it('retranslates a replay failure without inventing a successful delivery', async () => {
    await i18n.changeLanguage('en')
    const api = fakeApi({ replayOutboxMessage: vi.fn(async () => { throw null }) })
    await renderSection(api)
    await userEvent.type(await screen.findByLabelText('Replay reason'), 'Retry')
    await userEvent.click(screen.getByRole('button', { name: 'Replay manually' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('Replay failed')
    await act(async () => { await i18n.changeLanguage('zh-CN') })
    expect(screen.getByRole('alert')).toHaveTextContent('重放失败')
    expect(screen.queryByText(/已重放/)).not.toBeInTheDocument()
  })

  it('localizes expired commands and unknown systems', async () => {
    await i18n.changeLanguage('en')
    await renderSection(fakeApi({ listOutboxMessages: vi.fn(async () => [{ ...deadLetter, status: 'EXPIRED' as const, targetSystem: null }]) }))
    expect(await screen.findByRole('button', { name: 'Unknown system · LOT-2026-0001' })).toBeInTheDocument()
    expect(screen.getByText('Status: Expired')).toBeInTheDocument()
  })

  it('只列出未送达指令并展示尝试次数、最后失败原因与死信时间', async () => {
    await renderSection(fakeApi())

    expect(await screen.findByRole('button', { name: 'WMS · LOT-2026-0001' })).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'WMS · LOT-DELIVERED' })).not.toBeInTheDocument()
    expect(screen.getByText('尝试 5 / 5')).toBeInTheDocument()
    expect(screen.getByText('HTTP 503')).toBeInTheDocument()
    expect(screen.getByText(formatDateTime('2026-12-05T00:10:00Z'))).toBeInTheDocument()
  })

  it('没有未送达指令时给出明确结论', async () => {
    await renderSection(fakeApi({ listOutboxMessages: vi.fn(async () => [delivered]) }), false)

    expect(await screen.findByText('没有未送达的指令')).toBeInTheDocument()
  })

  it('重放必须填写原因', async () => {
    const api = fakeApi()
    await renderSection(api)

    await userEvent.click(await screen.findByRole('button', { name: '人工重放' }))

    expect(await screen.findByRole('alert')).toHaveTextContent('重放必须填写原因')
    expect(api.replayOutboxMessage).not.toHaveBeenCalled()
  })

  it('带原因重放后刷新列表并展示恢复的预算', async () => {
    const listOutboxMessages = vi
      .fn()
      .mockResolvedValueOnce([deadLetter, delivered])
      .mockResolvedValue([replayed, delivered])
    const api = fakeApi({ listOutboxMessages })
    await renderSection(api)

    await userEvent.type(await screen.findByLabelText('重放原因'), '源系统恢复，人工重放')
    await userEvent.click(screen.getByRole('button', { name: '人工重放' }))

    await waitFor(() =>
      expect(api.replayOutboxMessage).toHaveBeenCalledWith({
        outboxId: 'outbox-1',
        reason: '源系统恢复，人工重放',
      }),
    )
    expect(await screen.findByText('已重放：待发送 · 尝试 0 / 5')).toBeInTheDocument()
    await waitFor(() => expect(screen.getByText('尝试 0 / 5')).toBeInTheDocument())
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
    expect(screen.queryByText(/有未保存的修改/)).not.toBeInTheDocument()
  })

  it('后端拒绝重放时展示错误且不伪造成功', async () => {
    const api = fakeApi({
      replayOutboxMessage: vi.fn(async () => {
        throw Object.assign(new Error('a delivered command is never replayed'), { code: 'OUTBOX_ALREADY_PUBLISHED' })
      }),
    })
    await renderSection(api)

    await userEvent.type(await screen.findByLabelText('重放原因'), '再试一次')
    await userEvent.click(screen.getByRole('button', { name: '人工重放' }))

    expect(await screen.findByRole('alert')).toHaveTextContent('已送达的指令不得重放')
    expect(screen.getByRole('alert')).toHaveTextContent('OUTBOX_ALREADY_PUBLISHED')
    expect(screen.getByRole('alert')).toHaveTextContent('a delivered command is never replayed')
    expect(screen.queryByText(/已重放/)).not.toBeInTheDocument()
    await act(async () => { await i18n.changeLanguage('en') })
    expect(screen.getByRole('alert')).toHaveTextContent('A delivered command must not be replayed')
    expect(screen.getByRole('alert')).toHaveTextContent('OUTBOX_ALREADY_PUBLISHED')
  })
})
