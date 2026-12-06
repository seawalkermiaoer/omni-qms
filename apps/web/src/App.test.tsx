import { describe, expect, it, vi } from 'vitest'
import { act, render, screen, waitFor, within } from '@testing-library/react'
import { i18n, LOCALE_STORAGE_KEY } from '@/shared/i18n'
import { navigation, objectTypes } from '@/shared/navigation'
import userEvent from '@testing-library/user-event'
import { App } from '@/App'
import type { QmsApi } from '@/shared/api/qms'
import type { QmsDataApi } from '@/shared/api/data'
import type { ObjectsApi } from '@/shared/api/objects'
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
    createContainmentAction: vi.fn(async () => ({ id: 'ca-new', actionType: 'LOT_HOLD' as const, instruction: 'LOT_HOLD LOT-1', status: 'PENDING' as const, commandId: 'CMD-NEW', sourceSystem: 'WMS', actualState: null, verificationKind: null, escalation: null, evidence: [], verifiedAt: null })),
    listAuditEntries: vi.fn(async () => []),
    verifyAuditChain: vi.fn(async () => ({
      valid: true,
      checkedRows: 1,
      brokenSeqId: null,
      tipHash: null,
      limitation: '仅能发现未同步的篡改',
    })),
    runAutoOq: vi.fn(async () => ({
      cases: [],
      disclaimer: 'Auto-OQ 是测试证据，不是认证结论',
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
    createRecall: vi.fn(async () => ({ id: 'recall-1', recallLevel: '', scope: '', startedAt: '' })),
    listRecalls: vi.fn(async () => []),
    submitRecallQuantities: vi.fn(async () => ({
      difference: 0,
      balanced: true,
      categories: {},
      explanationsCount: 0,
    })),
    listOutboxMessages: vi.fn(async () => []),
    replayOutboxMessage: vi.fn(async () => {
      throw new Error('unused')
    }),
    listSourceFreshness: vi.fn(async () => []),
    ...overrides,
  }
}

describe('应用外壳', () => {
  it('匿名状态展示登录表单', async () => {
    render(<App api={stubApi()} dataApi={stubDataApi()} objectsApi={stubObjectsApi()} storage={memoryStorage()} />)

    expect(await screen.findByLabelText('邮箱')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: '登录质量工作台' })).toBeInTheDocument()
  })

  it('登录成功后进入工作台并显示当前主体', async () => {
    render(<App api={stubApi()} dataApi={stubDataApi()} objectsApi={stubObjectsApi()} storage={memoryStorage()} />)

    await userEvent.type(await screen.findByLabelText('邮箱'), 'qa@example.test')
    await userEvent.type(screen.getByLabelText('密码'), 'QaPass123!')
    await userEvent.click(screen.getByRole('button', { name: '登录质量工作台' }))

    expect(await screen.findByText('张工')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: '退出登录' })).toBeInTheDocument()
  })

  it('登录后渲染质量事件工作台', async () => {
    render(<App api={stubApi()} dataApi={stubDataApi()} objectsApi={stubObjectsApi()} storage={memoryStorage()} />)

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
    render(<App api={api} dataApi={stubDataApi()} objectsApi={stubObjectsApi()} storage={memoryStorage()} />)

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
        dataApi={stubDataApi()} objectsApi={stubObjectsApi()}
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
        dataApi={stubDataApi()} objectsApi={stubObjectsApi()}
        storage={memoryStorage({ 'qms.session.token': 'tok-restored' })}
      />,
    )

    expect(screen.getByText('正在恢复会话')).toBeInTheDocument()
    expect(screen.queryByLabelText('邮箱')).not.toBeInTheDocument()

    resolveMe?.(actor)
    await waitFor(() => expect(screen.getByText('张工')).toBeInTheDocument())
  })
})

describe('业务导航与国际化', () => {
  function renderSignedIn(objectsApi = stubObjectsApi(), dataApi = stubDataApi()) {
    return render(<App api={stubApi()} dataApi={dataApi} objectsApi={objectsApi}
      storage={memoryStorage({ 'qms.session.token': 'tok-restored' })} />)
  }

  it('默认工作台保留主流程，业务菜单全部是可访问的独立链接', async () => {
    const api = stubDataApi()
    renderSignedIn(stubObjectsApi(), api)
    const nav = await screen.findByRole('navigation', { name: '业务导航' })
    for (const item of navigation.flatMap((group) => group.items)) {
      expect(within(nav).getByRole('link', { name: i18n.t(item.label) })).toHaveAttribute('href', `#${item.path}`)
    }
    expect(within(nav).getByRole('link', { name: '工作台' })).toHaveAttribute('aria-current', 'page')
    expect(await screen.findByRole('heading', { name: event.title })).toBeInTheDocument()
    expect(screen.queryByRole('heading', { name: '未送达指令' })).not.toBeInTheDocument()
    expect(api.listOutboxMessages).not.toHaveBeenCalled()
  })

  it('从菜单进入指定对象页面，不再把所有对象放到主页', async () => {
    const objectsApi = stubObjectsApi({ listContracts: vi.fn(async () => objectTypes.map((name) => ({
      name, description: '', ownership: 'QMS_OWNED' as const, workflowStatus: 'IMPLEMENTED',
      createAction: 'CREATE', sourceSystems: [], states: ['DRAFT'], initialState: 'DRAFT',
      transitions: [], requiredFields: ['title', 'status'],
    }))) })
    renderSignedIn(objectsApi)
    const nav = await screen.findByRole('navigation', { name: '业务导航' })
    await userEvent.click(within(nav).getByRole('link', { name: i18n.t('objectTypes.ControlledDocument') }))
    expect(window.location.hash).toBe('#/objects/ControlledDocument')
    expect(await screen.findByRole('heading', { level: 1, name: i18n.t('objectTypes.ControlledDocument') })).toBeInTheDocument()
    await waitFor(() => expect(objectsApi.listRecords).toHaveBeenCalledWith('ControlledDocument'))
    expect(objectsApi.listRecords).not.toHaveBeenCalledWith('QualityEvent')
    expect(screen.queryByRole('navigation', { name: '对象类型' })).not.toBeInTheDocument()
    expect(screen.queryByRole('heading', { name: event.title })).not.toBeInTheDocument()
  })

  it('直接打开、刷新、后退和前进保留业务路由', async () => {
    window.history.replaceState(null, '', '/#/system/sync')
    const view = renderSignedIn()
    expect(await screen.findByRole('heading', { level: 1, name: '来源同步' })).toBeInTheDocument()
    await userEvent.click(screen.getByRole('link', { name: '指令投递' }))
    expect(await screen.findByRole('heading', { name: '未送达指令' })).toBeInTheDocument()
    await act(async () => { window.history.back() })
    await waitFor(() => expect(screen.getByRole('heading', { level: 1, name: '来源同步' })).toBeInTheDocument())
    await act(async () => { window.history.forward() })
    await waitFor(() => expect(screen.getByRole('heading', { level: 1, name: '指令投递' })).toBeInTheDocument())
    view.unmount()
    renderSignedIn()
    expect(await screen.findByRole('heading', { level: 1, name: '指令投递' })).toBeInTheDocument()
  })

  it('菜单中的验真与验证报告保留原有操作和证据边界', async () => {
    renderSignedIn()
    await userEvent.click(await screen.findByRole('link', { name: '审计验真' }))
    await userEvent.click(screen.getByRole('button', { name: 'SM3 哈希链一键验真' }))
    expect(await screen.findByText('哈希链完整')).toBeInTheDocument()
    await userEvent.click(screen.getByRole('link', { name: '验证报告' }))
    await userEvent.click(screen.getByRole('button', { name: '运行 Auto-OQ 验证报告' }))
    expect(await screen.findByText('Auto-OQ 是测试证据，不是认证结论')).toBeInTheDocument()
  })

  it('语言切换即时更新校验文案，不丢失输入，并保存偏好', async () => {
    const props = { api: stubApi(), dataApi: stubDataApi(), objectsApi: stubObjectsApi(), storage: memoryStorage() }
    const view = render(<App {...props} />)
    await userEvent.type(await screen.findByLabelText('邮箱'), 'not-an-email')
    await userEvent.click(screen.getByRole('button', { name: '登录质量工作台' }))
    expect(screen.getByText('请输入有效邮箱')).toBeInTheDocument()
    await userEvent.selectOptions(screen.getByLabelText('语言'), 'en')
    expect(screen.getByLabelText('Email')).toHaveValue('not-an-email')
    expect(screen.getByText('Enter a valid email address')).toBeInTheDocument()
    expect(document.documentElement.lang).toBe('en')
    expect(localStorage.getItem(LOCALE_STORAGE_KEY)).toBe('en')
    view.unmount()
    await i18n.changeLanguage('zh-CN')
    render(<App {...props} />)
    expect(await screen.findByLabelText('Email')).toBeInTheDocument()
    expect(document.title).toBe('OMNI-QMS Quality Workbench')
  })

  it('中英文切换不改变当前路由和业务原文', async () => {
    renderSignedIn()
    expect(await screen.findByRole('heading', { name: event.title })).toBeInTheDocument()
    await userEvent.selectOptions(screen.getByLabelText('语言'), 'en')
    expect(screen.getByRole('navigation', { name: 'Business navigation' })).toBeInTheDocument()
    expect(screen.getByRole('heading', { name: event.title })).toBeInTheDocument()
    await userEvent.click(screen.getByRole('link', { name: 'Source synchronization' }))
    await userEvent.selectOptions(screen.getByLabelText('Language'), 'zh-CN')
    expect(window.location.hash).toBe('#/system/sync')
    expect(screen.getByRole('heading', { level: 1, name: '来源同步' })).toBeInTheDocument()
  })

  it('未知路由显示返回入口，不会错误加载另一个对象', async () => {
    window.history.replaceState(null, '', '/#/objects/UnknownType')
    const objectsApi = stubObjectsApi()
    renderSignedIn(objectsApi)
    expect(await screen.findByRole('heading', { name: '页面不存在' })).toBeInTheDocument()
    expect(objectsApi.listRecords).not.toHaveBeenCalled()
    expect(screen.getByRole('link', { name: '返回工作台' })).toHaveAttribute('href', '#/')
  })
})

function stubObjectsApi(overrides: Partial<ObjectsApi> = {}): ObjectsApi {
  return {
    listContracts: vi.fn(async () => []),
    listRecords: vi.fn(async () => []),
    getRecord: vi.fn(async () => {
      throw new Error('unused')
    }),
    createRecord: vi.fn(async () => {
      throw new Error('unused')
    }),
    reviseRecord: vi.fn(async () => {
      throw new Error('unused')
    }),
    transitionRecord: vi.fn(async () => {
      throw new Error('unused')
    }),
    esignRecord: vi.fn(async () => {
      throw new Error('unused')
    }),
    ...overrides,
  }
}
