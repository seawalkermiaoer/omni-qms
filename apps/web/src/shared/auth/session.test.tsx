import { describe, expect, it, vi } from 'vitest'
import { act, render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { SessionProvider, useSession } from '@/shared/auth/session'
import type { QmsApi } from '@/shared/api/qms'

const actor = {
  id: 'actor-qa',
  tenant_id: '11111111-1111-1111-1111-111111111111',
  kind: 'HUMAN' as const,
  display_name: '张工',
  roles: [],
  max_gate: 'G3',
  allowed_source_systems: [],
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

function Probe() {
  const { status, token, actor: current, login, logout } = useSession()
  return (
    <div>
      <span data-testid="status">{status}</span>
      <span data-testid="token">{token ?? 'none'}</span>
      <span data-testid="actor">{current?.display_name ?? 'none'}</span>
      <button onClick={() => void login({ company_name: 'Synthetic Tenant A (development only)', email: 'qa@example.test', password: 'QaPass123!' })}>
        登录
      </button>
      <button onClick={logout}>登出</button>
    </div>
  )
}

describe('会话状态', () => {
  it('未登录时处于匿名状态且不持有令牌', async () => {
    render(
      <SessionProvider api={stubApi()} storage={memoryStorage()}>
        <Probe />
      </SessionProvider>,
    )

    await waitFor(() => expect(screen.getByTestId('status')).toHaveTextContent('anonymous'))
    expect(screen.getByTestId('token')).toHaveTextContent('none')
    expect(screen.getByTestId('actor')).toHaveTextContent('none')
  })

  it('登录成功后持久化令牌并载入主体', async () => {
    const storage = memoryStorage()
    const api = stubApi()
    render(
      <SessionProvider api={api} storage={storage}>
        <Probe />
      </SessionProvider>,
    )

    await userEvent.click(screen.getByRole('button', { name: '登录' }))

    await waitFor(() => expect(screen.getByTestId('status')).toHaveTextContent('authenticated'))
    expect(screen.getByTestId('actor')).toHaveTextContent('张工')
    expect(storage.getItem('qms.session.token')).toBe('tok-1')
    expect(api.login).toHaveBeenCalledWith({
      company_name: 'Synthetic Tenant A (development only)', email: 'qa@example.test', password: 'QaPass123!',
    })
    expect(api.me).toHaveBeenCalledTimes(1)
  })

  it('已存在令牌时启动即恢复会话', async () => {
    const api = stubApi()
    render(
      <SessionProvider api={api} storage={memoryStorage({ 'qms.session.token': 'tok-restored' })}>
        <Probe />
      </SessionProvider>,
    )

    await waitFor(() => expect(screen.getByTestId('status')).toHaveTextContent('authenticated'))
    expect(screen.getByTestId('token')).toHaveTextContent('tok-restored')
    expect(screen.getByTestId('actor')).toHaveTextContent('张工')
  })

  it('令牌失效时清除令牌并回到匿名状态', async () => {
    const api = stubApi({
      me: vi.fn(async () => {
        throw new Error('unauthorized')
      }),
    })
    const storage = memoryStorage({ 'qms.session.token': 'tok-expired' })
    render(
      <SessionProvider api={api} storage={storage}>
        <Probe />
      </SessionProvider>,
    )

    await waitFor(() => expect(screen.getByTestId('status')).toHaveTextContent('anonymous'))
    expect(storage.getItem('qms.session.token')).toBeNull()
  })

  it('登出清除令牌', async () => {
    const storage = memoryStorage({ 'qms.session.token': 'tok-restored' })
    render(
      <SessionProvider api={stubApi()} storage={storage}>
        <Probe />
      </SessionProvider>,
    )

    await waitFor(() => expect(screen.getByTestId('status')).toHaveTextContent('authenticated'))
    await act(async () => {
      screen.getByRole('button', { name: '登出' }).click()
    })

    expect(screen.getByTestId('status')).toHaveTextContent('anonymous')
    expect(storage.getItem('qms.session.token')).toBeNull()
  })
})
