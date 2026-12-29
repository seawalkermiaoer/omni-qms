import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { act, render, screen, waitFor, within } from '@testing-library/react'
import { i18n, LOCALE_STORAGE_KEY } from '@/shared/i18n'
import { navigation, objectTypes } from '@/shared/navigation'
import userEvent from '@testing-library/user-event'
import { App } from '@/App'
import type { QmsApi } from '@/shared/api/qms'
import { ApiError } from '@/shared/api/client'
import type { QmsDataApi } from '@/shared/api/data'
import type { ObjectsApi } from '@/shared/api/objects'
import type { QualityEvent } from '@/shared/types'
import { readFileSync } from 'node:fs'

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
    createEventFromSource: vi.fn(async () => event),
    listCapas: vi.fn(async () => []),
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

beforeEach(() => {
  vi.spyOn(globalThis, 'fetch').mockImplementation(async (input: RequestInfo | URL) => {
    const path = String(input)
    if (path === '/api/v1/platform/bootstrap') {
      return new Response(JSON.stringify({ single_tenant: false, company_name: null, branding: {}, sso_providers: [] }))
    }
    if (path === '/api/v1/sites') return new Response(JSON.stringify({ items: [] }))
    if (path === '/api/v1/auth/logout') return new Response(JSON.stringify({ ok: true }))
    throw new Error(`Unexpected request: ${path}`)
  })
  vi.stubGlobal('ResizeObserver', class {
    observe() {}
    unobserve() {}
    disconnect() {}
  })
})

afterEach(() => { vi.restoreAllMocks() })

function renderSignedIn(objectsApi = stubObjectsApi(), dataApi = stubDataApi()) {
  return render(<App api={stubApi()} dataApi={dataApi} objectsApi={objectsApi}
    storage={memoryStorage({ 'qms.session.token': 'tok-restored' })} />)
}

describe('应用外壳', () => {
  it.each(['paper', 'surface', 'tint'])('青绿小字在 %s 背景上的对比度至少为 4.5:1', (background) => {
    const styles = readFileSync('src/styles.css', 'utf8')
    const tokens = Object.fromEntries([...styles.matchAll(/--([a-z-]+):\s*(#[\da-f]{6});/gi)]
      .map((match) => [match[1], match[2]]))
    const luminance = (hex: string) => {
      const channels = hex.slice(1).match(/../g)!.map((channel) => Number.parseInt(channel, 16) / 255)
        .map((channel) => channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4)
      return channels[0]! * 0.2126 + channels[1]! * 0.7152 + channels[2]! * 0.0722
    }
    const light = luminance(tokens[background])
    const dark = luminance(tokens.signal)
    expect((Math.max(light, dark) + 0.05) / (Math.min(light, dark) + 0.05)).toBeGreaterThanOrEqual(4.5)
  })

  it('主内容区在宽屏下铺满可用宽度而不留下右侧空白', () => {
    const styles = readFileSync('src/styles.css', 'utf8')
    const baseRule = styles.match(/^\.workbench-main\s*\{([^}]*)\}/m)?.[1] ?? ''
    expect(baseRule).not.toBe('')
    const maxWidth = baseRule.match(/max-width\s*:\s*([^;]+);/)?.[1]?.trim()
    expect(maxWidth === undefined || maxWidth === 'none').toBe(true)
  })

  it('顶部栏高度变化时更新侧栏偏移，并在卸载后停止观察', async () => {
    let height = 140
    let notify = () => {}
    const disconnect = vi.fn()
    vi.stubGlobal('ResizeObserver', class {
      constructor(callback: ResizeObserverCallback) { notify = () => callback([], this) }
      observe() {}
      unobserve() {}
      disconnect = disconnect
    })
    vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (this: HTMLElement) {
      return new DOMRect(0, 0, 1280, this.tagName === 'HEADER' ? height : 0)
    })
    const view = renderSignedIn()
    const heading = await screen.findByRole('heading', { level: 1, name: '工作台' })
    const shell = heading.closest<HTMLElement>('.workbench')!
    expect(shell.style.getPropertyValue('--header-height')).toBe('140px')
    height = 232
    await act(async () => { notify() })
    expect(shell.style.getPropertyValue('--header-height')).toBe('232px')
    view.unmount()
    expect(disconnect).toHaveBeenCalledOnce()
  })

  it.each(['top', 'bottom'])('多行菜单提示在屏幕 %s 边缘完整显示', async (edge) => {
    localStorage.setItem('qms.navigation.collapsed', 'true')
    renderSignedIn()
    const link = await screen.findByRole('link', { name: '指令投递' })
    await waitFor(() => expect(document.querySelector('.page-heading h1')).toHaveFocus())
    const label = within(link).getByText('指令投递')
    const top = edge === 'top' ? 0 : window.innerHeight - 64
    vi.spyOn(link, 'getBoundingClientRect').mockReturnValue(new DOMRect(8, top, 60, 48))
    vi.spyOn(label, 'getBoundingClientRect').mockReturnValue(new DOMRect(84, 0, 240, 108))
    await act(async () => { link.focus() })
    const center = Number.parseFloat(label.style.top)
    expect(center - 54).toBeGreaterThanOrEqual(8)
    expect(center + 54).toBeLessThanOrEqual(window.innerHeight - 8)
  })

  it('窗口高度缩小时重新夹紧已显示的菜单提示', async () => {
    localStorage.setItem('qms.navigation.collapsed', 'true')
    renderSignedIn()
    const link = await screen.findByRole('link', { name: '指令投递' })
    await waitFor(() => expect(document.querySelector('.page-heading h1')).toHaveFocus())
    const label = within(link).getByText('指令投递')
    vi.spyOn(link, 'getBoundingClientRect').mockReturnValue(new DOMRect(8, 700, 60, 48))
    vi.spyOn(label, 'getBoundingClientRect').mockReturnValue(new DOMRect(84, 0, 240, 108))
    await act(async () => { link.focus() })
    expect(Number.parseFloat(label.style.top)).toBeGreaterThan(0)
    const originalHeight = window.innerHeight
    Object.defineProperty(window, 'innerHeight', { value: 500, configurable: true })
    try {
      await act(async () => { window.dispatchEvent(new Event('resize')) })
      const center = Number.parseFloat(label.style.top)
      expect(center - 54).toBeGreaterThanOrEqual(8)
      expect(center + 54).toBeLessThanOrEqual(492)
    } finally {
      Object.defineProperty(window, 'innerHeight', { value: originalHeight, configurable: true })
    }
  })

  it('单页分组不渲染标题按钮，分组标题不带编号', async () => {
    renderSignedIn()
    await screen.findByRole('link', { name: '工作台' })
    expect(screen.queryByRole('button', { name: '工作台' })).toBeNull()
    const nav = document.querySelector<HTMLElement>('#business-navigation nav')!
    expect(nav.textContent).not.toMatch(/0\d/)
    expect(within(nav).getAllByRole('button', { expanded: true })).toHaveLength(5)
  })

  it('业务分组可折叠、记住偏好并支持键盘操作', async () => {
    const view = renderSignedIn()
    const heading = await screen.findByRole('button', { name: '文件与人员' })
    expect(heading).toHaveAttribute('aria-expanded', 'true')
    const link = screen.getByRole('link', { name: '受控文件' })
    await userEvent.click(heading)
    expect(heading).toHaveAttribute('aria-expanded', 'false')
    expect(link).not.toBeVisible()
    expect(JSON.parse(localStorage.getItem('qms.navigation.collapsedGroups')!)).toContain('nav.documents')
    view.unmount()
    renderSignedIn()
    const restored = await screen.findByRole('button', { name: '文件与人员' })
    expect(restored).toHaveAttribute('aria-expanded', 'false')
    restored.focus()
    await userEvent.keyboard('{Enter}')
    expect(restored).toHaveAttribute('aria-expanded', 'true')
    expect(screen.getByRole('link', { name: '受控文件' })).toBeVisible()
  })

  it('单企业登录隐藏企业输入并使用配置品牌', async () => {
    const fallback = vi.mocked(fetch).getMockImplementation()!
    vi.mocked(fetch).mockImplementation((input, init) => String(input) === '/api/v1/platform/bootstrap'
      ? Promise.resolve(new Response(JSON.stringify({ single_tenant: true, company_name: 'Synthetic Group', branding: { display_name: 'Synthetic Group' }, sso_providers: [] })))
      : fallback(input, init))
    const api = stubApi()
    render(<App api={api} dataApi={stubDataApi()} objectsApi={stubObjectsApi()} storage={memoryStorage()} />)
    expect(await screen.findByRole('heading', { name: 'Synthetic Group' })).toBeInTheDocument()
    expect(screen.queryByLabelText('企业名称')).not.toBeInTheDocument()
    await userEvent.type(screen.getByLabelText('邮箱'), 'qa@example.test')
    await userEvent.type(screen.getByLabelText('密码'), 'QaPass123!')
    await userEvent.click(screen.getByRole('button', { name: '登录质量工作台' }))
    expect(api.login).toHaveBeenCalledWith({ email: 'qa@example.test', password: 'QaPass123!' })
    await waitFor(() => expect(document.title).toContain('Synthetic Group'))
  })

  it('会话品牌改变顶部、首页标题且管理员可见企业设置', async () => {
    render(<App api={stubApi({ me: vi.fn(async () => ({ ...actor, is_tenant_admin: true, branding: { display_name: 'Synthetic Group', short_name: 'SG' } })) })}
      dataApi={stubDataApi()} objectsApi={stubObjectsApi()} storage={memoryStorage({ 'qms.session.token': 'test-token' })} />)
    expect(await screen.findByRole('heading', { level: 1, name: 'Synthetic Group · 工作台' })).toBeInTheDocument()
    expect(screen.getByRole('link', { name: '企业设置' })).toBeInTheDocument()
    expect(document.querySelector('.brand')).toHaveTextContent('SG')
    expect(document.title).toContain('Synthetic Group')
  })

  it('工厂切换重新查询事件并清空原详情', async () => {
    const fallback = vi.mocked(fetch).getMockImplementation()!
    vi.mocked(fetch).mockImplementation((input, init) => String(input) === '/api/v1/sites'
      ? Promise.resolve(new Response(JSON.stringify({ items: [{ id: 'site-1', code: 'PLANT-A', name: 'Factory A', short_name: null, status: 'ACTIVE' }] })))
      : fallback(input, init))
    const dataApi = stubDataApi()
    renderSignedIn(stubObjectsApi(), dataApi)
    await userEvent.click(await screen.findByRole('button', { name: event.title }))
    expect(await screen.findByRole('heading', { name: event.title })).toBeInTheDocument()
    await userEvent.selectOptions(await screen.findByLabelText('工厂'), 'PLANT-A')
    await waitFor(() => expect(dataApi.listEvents).toHaveBeenCalledWith('PLANT-A'))
    expect(screen.queryByRole('heading', { name: event.title })).not.toBeInTheDocument()
  })

  it('SSO 错误清理地址票据且不发起兑换', async () => {
    window.location.hash = '#/sso-callback?error=SSO_ACCOUNT_NOT_PROVISIONED&ticket=sensitive-test-ticket'
    render(<App api={stubApi()} dataApi={stubDataApi()} objectsApi={stubObjectsApi()} storage={memoryStorage()} />)
    expect(await screen.findByRole('alert')).toHaveTextContent('账号未预建')
    expect(window.location.hash).toBe('#/sso-callback')
    expect(vi.mocked(fetch).mock.calls.some(([url]) => String(url).includes('/sso/exchange'))).toBe(false)
  })

  it('匿名状态展示登录表单', async () => {
    render(<App api={stubApi()} dataApi={stubDataApi()} objectsApi={stubObjectsApi()} storage={memoryStorage()} />)

    expect(await screen.findByLabelText('企业名称')).toHaveValue('')
    expect(screen.getByLabelText('邮箱')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: '登录质量工作台' })).toBeInTheDocument()
  })

  it('登录成功后进入工作台并显示当前主体', async () => {
    render(<App api={stubApi()} dataApi={stubDataApi()} objectsApi={stubObjectsApi()} storage={memoryStorage()} />)

    await userEvent.type(await screen.findByLabelText('企业名称'), '  Synthetic Tenant A (development only)  ')
    await userEvent.type(screen.getByLabelText('邮箱'), '  qa@example.test  ')
    await userEvent.type(screen.getByLabelText('密码'), 'QaPass123!')
    await userEvent.click(screen.getByRole('button', { name: '登录质量工作台' }))

    expect(await screen.findByText('张工')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: '退出登录' })).toBeInTheDocument()
  })

  it('登录后渲染质量事件工作台', async () => {
    render(<App api={stubApi()} dataApi={stubDataApi()} objectsApi={stubObjectsApi()} storage={memoryStorage()} />)

    await userEvent.type(await screen.findByLabelText('企业名称'), '  Synthetic Tenant A (development only)  ')
    await userEvent.type(screen.getByLabelText('邮箱'), '  qa@example.test  ')
    await userEvent.type(screen.getByLabelText('密码'), 'QaPass123!')
    await userEvent.click(screen.getByRole('button', { name: '登录质量工作台' }))

    await userEvent.click(await screen.findByRole('button', { name: event.title }))
    expect(await screen.findByRole('heading', { name: event.title })).toBeInTheDocument()
  })

  it('企业或凭据错误显示双语错误、保留输入并允许重试', async () => {
    const api = stubApi({
      login: vi.fn(async () => {
        throw new ApiError(401, { code: 'INVALID_CREDENTIALS', message: 'Invalid credentials', request_id: 'req-login' })
      }),
    })
    const storage = memoryStorage()
    render(<App api={api} dataApi={stubDataApi()} objectsApi={stubObjectsApi()} storage={storage} />)

    await userEvent.type(await screen.findByLabelText('企业名称'), 'Wrong company')
    await userEvent.type(screen.getByLabelText('邮箱'), 'qa@example.test')
    await userEvent.type(screen.getByLabelText('密码'), 'QaPass123!')
    await userEvent.click(screen.getByRole('button', { name: '登录质量工作台' }))

    expect(await screen.findByRole('alert')).toHaveTextContent('企业名称、邮箱或密码不正确')
    expect(screen.getByLabelText('企业名称')).toHaveValue('Wrong company')
    expect(screen.getByLabelText('密码')).toHaveValue('QaPass123!')
    expect(screen.getByRole('button', { name: '登录质量工作台' })).toBeEnabled()
    expect(storage.getItem('qms.session.token')).toBeNull()
    await userEvent.selectOptions(screen.getByLabelText('语言'), 'en')
    expect(screen.getByRole('alert')).toHaveTextContent('Incorrect company name, email or password')
    expect(screen.getByLabelText('Company name')).toHaveValue('Wrong company')

    vi.mocked(api.login).mockResolvedValue({ token: 'tok-1', actor })
    await userEvent.clear(screen.getByLabelText('Company name'))
    await userEvent.type(screen.getByLabelText('Company name'), '  Synthetic Tenant A (development only)  ')
    await userEvent.click(screen.getByRole('button', { name: 'Sign in to quality workbench' }))
    expect(api.login).toHaveBeenLastCalledWith({
      company_name: 'Synthetic Tenant A (development only)', email: 'qa@example.test', password: 'QaPass123!',
    })
    expect(await screen.findByRole('button', { name: 'Sign out' })).toBeInTheDocument()
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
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
    expect(fetch).toHaveBeenCalledWith('/api/v1/auth/logout', expect.objectContaining({ method: 'POST' }))
  })

  it('服务器登出失败时保留会话并显示错误', async () => {
    const storage = memoryStorage({ 'qms.session.token': 'tok-restored' })
    vi.mocked(fetch).mockRejectedValue(new Error('Logout unavailable'))
    render(<App api={stubApi()} dataApi={stubDataApi()} objectsApi={stubObjectsApi()} storage={storage} />)
    await userEvent.click(await screen.findByRole('button', { name: '退出登录' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('Logout unavailable')
    expect(storage.getItem('qms.session.token')).toBe('tok-restored')
    expect(screen.queryByLabelText('邮箱')).not.toBeInTheDocument()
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
  it('默认工作台保留主流程，业务菜单全部是可访问的独立链接', async () => {
    const api = stubDataApi()
    renderSignedIn(stubObjectsApi(), api)
    const nav = await screen.findByRole('navigation', { name: '业务导航' })
    for (const item of navigation.flatMap((group) => group.items).filter((item) => !item.adminOnly)) {
      expect(within(nav).getByRole('link', { name: i18n.t(item.label) })).toHaveAttribute('href', `#${item.path}`)
    }
    expect(within(nav).queryByRole('link', { name: '企业设置' })).not.toBeInTheDocument()
    expect(within(nav).getByRole('link', { name: '工作台' })).toHaveAttribute('aria-current', 'page')
    expect(await screen.findByRole('button', { name: event.title })).toBeInTheDocument()
    expect(screen.queryByRole('heading', { name: '未送达指令' })).not.toBeInTheDocument()
    expect(api.listOutboxMessages).not.toHaveBeenCalled()
  })

  it('侧栏可折叠、保留链接名称和路由，并记住偏好', async () => {
    const view = renderSignedIn()
    const toggle = await screen.findByRole('button', { name: '收起侧栏' })
    expect(toggle).toHaveAttribute('aria-expanded', 'true')
    await userEvent.click(toggle)
    expect(screen.getByRole('button', { name: '展开侧栏' })).toHaveAttribute('aria-expanded', 'false')
    expect(localStorage.getItem('qms.navigation.collapsed')).toBe('true')
    const nav = screen.getByRole('navigation', { name: '业务导航' })
    for (const item of navigation.flatMap((section) => section.items).filter((item) => !item.adminOnly)) {
      expect(within(nav).getByRole('link', { name: i18n.t(item.label) })).toBeInTheDocument()
    }
    await userEvent.click(within(nav).getByRole('link', { name: '来源同步' }))
    expect(await screen.findByRole('heading', { level: 1, name: '来源同步' })).toBeInTheDocument()
    expect(within(nav).getByRole('link', { name: '来源同步' })).toHaveAttribute('aria-current', 'page')
    view.unmount()
    renderSignedIn()
    const restored = await screen.findByRole('button', { name: '展开侧栏' })
    expect(restored).toHaveAttribute('aria-expanded', 'false')
    await userEvent.click(restored)
    expect(screen.getByRole('button', { name: '收起侧栏' })).toHaveAttribute('aria-expanded', 'true')
    expect(localStorage.getItem('qms.navigation.collapsed')).toBe('false')
  })

  it('折叠按钮支持键盘，中英文切换不重置侧栏状态', async () => {
    renderSignedIn()
    const toggle = await screen.findByRole('button', { name: '收起侧栏' })
    toggle.focus()
    await userEvent.keyboard('{Enter}')
    expect(screen.getByRole('button', { name: '展开侧栏' })).toHaveFocus()
    await userEvent.selectOptions(screen.getByLabelText('语言'), 'en')
    expect(screen.getByRole('button', { name: 'Expand sidebar' })).toHaveAttribute('aria-expanded', 'false')
    expect(screen.getByRole('link', { name: 'Quality events' })).toBeInTheDocument()
    screen.getByRole('button', { name: 'Expand sidebar' }).focus()
    await userEvent.keyboard(' ')
    expect(screen.getByRole('button', { name: 'Collapse sidebar' })).toHaveAttribute('aria-expanded', 'true')
  })

  it('键盘导航引发侧栏滚动后名称提示仍可见，Escape 只关闭提示', async () => {
    localStorage.setItem('qms.navigation.collapsed', 'true')
    renderSignedIn()
    const nav = await screen.findByRole('navigation', { name: '业务导航' })
    const link = within(nav).getByRole('link', { name: '指令投递' })
    await act(async () => { link.focus() })
    expect(link).toHaveAttribute('data-tooltip-visible', 'true')
    await act(async () => { nav.dispatchEvent(new Event('scroll')) })
    expect(link).toHaveAttribute('data-tooltip-visible', 'true')
    await userEvent.keyboard('{Escape}')
    expect(link).toHaveAttribute('data-tooltip-visible', 'false')
    expect(link).toHaveFocus()
  })

  it('主内容保持焦点时，Escape 也能关闭鼠标悬停的菜单名称', async () => {
    localStorage.setItem('qms.navigation.collapsed', 'true')
    renderSignedIn()
    const heading = await screen.findByRole('heading', { level: 1, name: '工作台' })
    heading.focus()
    const link = screen.getByRole('link', { name: '质量事件' })
    await userEvent.hover(link)
    expect(link).toHaveAttribute('data-tooltip-visible', 'true')
    await userEvent.keyboard('{Escape}')
    expect(link).toHaveAttribute('data-tooltip-visible', 'false')
    expect(heading).toHaveFocus()
    heading.blur()
    await userEvent.unhover(link)
    await userEvent.hover(link)
    expect(link).toHaveAttribute('data-tooltip-visible', 'true')
    await userEvent.keyboard('{Escape}')
    expect(link).toHaveAttribute('data-tooltip-visible', 'false')
    expect(document.body).toHaveFocus()
  })

  it('选择移动菜单中的当前页后关闭菜单并聚焦主内容标题', async () => {
    renderSignedIn()
    const menu = await screen.findByRole('button', { name: '菜单' })
    await userEvent.click(menu)
    const link = screen.getByRole('link', { name: '工作台' })
    link.focus()
    await userEvent.keyboard('{Enter}')
    expect(menu).toHaveAttribute('aria-expanded', 'false')
    expect(screen.getByRole('heading', { level: 1, name: '工作台' })).toHaveFocus()
  })

  it('侧栏折叠与移动菜单开合互不影响', async () => {
    localStorage.setItem('qms.navigation.collapsed', 'true')
    renderSignedIn()
    const expand = await screen.findByRole('button', { name: '展开侧栏' })
    const menu = screen.getByRole('button', { name: '菜单' })
    await userEvent.click(menu)
    expect(menu).toHaveAttribute('aria-expanded', 'true')
    expect(expand).toHaveAttribute('aria-expanded', 'false')
    await userEvent.click(screen.getByRole('link', { name: '来源同步' }))
    expect(menu).toHaveAttribute('aria-expanded', 'false')
    expect(localStorage.getItem('qms.navigation.collapsed')).toBe('true')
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
    expect(await screen.findByRole('button', { name: event.title })).toBeInTheDocument()
    await userEvent.selectOptions(screen.getByLabelText('语言'), 'en')
    expect(screen.getByRole('navigation', { name: 'Business navigation' })).toBeInTheDocument()
    expect(screen.getByRole('button', { name: event.title })).toBeInTheDocument()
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
