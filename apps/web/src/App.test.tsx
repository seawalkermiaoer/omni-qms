import { describe, expect, it, vi } from 'vitest'
import { render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { App } from '@/App'
import type { QmsApi } from '@/shared/api/qms'
import type { QmsDataApi } from '@/shared/api/data'
import type { QualityEvent } from '@/shared/types'

const actor = {
  id: 'actor-qa',
  tenant_id: '11111111-1111-1111-1111-111111111111',
  kind: 'HUMAN' as const,
  display_name: '张工',
  roles: [],
  max_gate: 'G3',
  allowed_source_systems: [],
}

const event: QualityEvent = {
  id: 'event-1',
  bizCode: 'QE-001',
  title: '巴氏杀菌 CCP 越限',
  description: '杀菌温度持续低于关键限值。',
  severity: 'MAJOR',
  status: 'AI_DRAFTED',
  version: 1,
  origin: 'AI_DRAFTED',
  createdByKind: 'AGENT',
  traitRef: null,
  traitPayload: {},
  citations: [],
  sourceRefs: [],
  closure: { isClear: true, blockers: [] },
  closedAt: null,
}

function memoryStorage(initial: Record<string, string> = {}): Storage {
  const map = new Map(Object.entries(initial))
  return {
    get length() {
      return map.size
    },
    clear: () => map.clear(),
    getItem: (key: string) => map.get(key) ?? null,
    key: (index: number) => [...map.keys()][index] ?? null,
    removeItem: (key: string) => {
      map.delete(key)
    },
    setItem: (key: string, value: string) => {
      map.set(key, value)
    },
  }
}

function stubApi(overrides: Partial<QmsApi> = {}): QmsApi {
  return {
    login: vi.fn(async () => ({ token: 'tok-1', actor })),
    me: vi.fn(async () => actor),
    ...overrides,
  }
}

function stubDataApi(overrides: Partial<QmsDataApi> = {}): QmsDataApi {
  return {
    listEvents: vi.fn(async () => [event]),
    getEvent: vi.fn(async () => event),
    reviseEvent: vi.fn(async () => undefined),
    signEvent: vi.fn(async () => undefined),
    transitionEvent: vi.fn(async () => undefined),
    listContainmentActions: vi.fn(async () => []),
    createContainmentAction: vi.fn(async () => ({ id: 'ca-new', actionType: 'LOT_HOLD' as const, instruction: 'LOT_HOLD LOT-1', status: 'PENDING' as const, commandId: 'CMD-NEW', sourceSystem: 'WMS', actualState: null, evidence: [], verifiedAt: null })),
    listAuditEntries: vi.fn(async () => []),
    verifyAuditChain: vi.fn(async () => ({
      valid: true,
      checkedRows: 1,
      brokenSeqId: null,
      tipHash: null,
      limitation: '仅能发现未同步的篡改',
    })),
    runAutoOq: vi.fn(async () => ({ cases: [], disclaimer: 'Auto-OQ 是测试证据，不是认证结论' })),
    createCapa: vi.fn(async () => {
      throw new Error('unused')
    }),
    submitCapaEffectiveness: vi.fn(async () => {
      throw new Error('unused')
    }),
    createRecall: vi.fn(async () => ({ id: 'recall-1', recallLevel: '', scope: '', startedAt: '' })),
    listRecalls: vi.fn(async () => []),
    submitRecallQuantities: vi.fn(async () => ({
      difference: 0,
      balanced: true,
      categories: {},
      explanationsCount: 0,
    })),
    ...overrides,
  }
}

describe('应用外壳', () => {
  it('匿名状态展示登录表单', async () => {
    render(<App api={stubApi()} dataApi={stubDataApi()} storage={memoryStorage()} />)

    expect(await screen.findByLabelText('邮箱')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: '登录质量工作台' })).toBeInTheDocument()
  })

  it('登录成功后进入工作台并显示当前主体', async () => {
    render(<App api={stubApi()} dataApi={stubDataApi()} storage={memoryStorage()} />)

    await userEvent.type(await screen.findByLabelText('邮箱'), 'qa@example.test')
    await userEvent.type(screen.getByLabelText('密码'), 'QaPass123!')
    await userEvent.click(screen.getByRole('button', { name: '登录质量工作台' }))

    expect(await screen.findByText('张工')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: '退出登录' })).toBeInTheDocument()
  })

  it('登录后渲染质量事件工作台', async () => {
    render(<App api={stubApi()} dataApi={stubDataApi()} storage={memoryStorage()} />)

    await userEvent.type(await screen.findByLabelText('邮箱'), 'qa@example.test')
    await userEvent.type(screen.getByLabelText('密码'), 'QaPass123!')
    await userEvent.click(screen.getByRole('button', { name: '登录质量工作台' }))

    expect(await screen.findByRole('heading', { name: '巴氏杀菌 CCP 越限' })).toBeInTheDocument()
  })

  it('凭据错误时显示后端错误信息且停留在登录页', async () => {
    const api = stubApi({
      login: vi.fn(async () => {
        throw new Error('邮箱或密码不正确')
      }),
    })
    render(<App api={api} dataApi={stubDataApi()} storage={memoryStorage()} />)

    await userEvent.type(await screen.findByLabelText('邮箱'), 'qa@example.test')
    await userEvent.type(screen.getByLabelText('密码'), 'wrong-pass')
    await userEvent.click(screen.getByRole('button', { name: '登录质量工作台' }))

    expect(await screen.findByRole('alert')).toHaveTextContent('邮箱或密码不正确')
    expect(screen.getByRole('button', { name: '登录质量工作台' })).toBeInTheDocument()
  })

  it('登出后回到登录表单', async () => {
    render(
      <App
        api={stubApi()}
        dataApi={stubDataApi()}
        storage={memoryStorage({ 'qms.session.token': 'tok-restored' })}
      />,
    )

    await userEvent.click(await screen.findByRole('button', { name: '退出登录' }))

    expect(await screen.findByLabelText('邮箱')).toBeInTheDocument()
  })

  it('会话恢复期间不闪现登录表单', async () => {
    let resolveMe: ((value: typeof actor) => void) | undefined
    const api = stubApi({
      me: vi.fn(
        () =>
          new Promise<typeof actor>((resolve) => {
            resolveMe = resolve
          }),
      ),
    })
    render(
      <App
        api={api}
        dataApi={stubDataApi()}
        storage={memoryStorage({ 'qms.session.token': 'tok-restored' })}
      />,
    )

    expect(screen.getByText('正在恢复会话')).toBeInTheDocument()
    expect(screen.queryByLabelText('邮箱')).not.toBeInTheDocument()

    resolveMe?.(actor)
    await waitFor(() => expect(screen.getByText('张工')).toBeInTheDocument())
  })
})
