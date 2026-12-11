import { act, renderHook } from '@testing-library/react'
import { describe, expect, it, vi } from 'vitest'
import { DraftScopeProvider, useDraftState } from './useDraftState'
import type { ReactNode } from 'react'

describe('本机表单草稿', () => {
  it('显式 rebase 仅迁移指定版本，当前输入与已存快照分别保留', () => {
    const hook = renderHook(({ scope }) => useDraftState(scope, { reason: '' }), { initialProps: { scope: 'record:v2:edit' } })
    act(() => hook.result.current[1]({ reason: '已存原因' }))
    act(() => { hook.result.current[2].save() })
    act(() => hook.result.current[1]({ reason: '最新未存原因' }))
    act(() => { expect(hook.result.current[2].rebase('record:v3:edit')).toBe(true) })
    expect(hook.result.current[0].reason).toBe('最新未存原因')
    hook.rerender({ scope: 'record:v3:edit' })
    expect(hook.result.current[0].reason).toBe('最新未存原因')
    expect(hook.result.current[2].hasDraft).toBe(true)
    expect(localStorage.getItem('qms.draft.v1:standalone:record:v3:edit')).toBe(JSON.stringify({ value: { reason: '已存原因' } }))
    act(() => hook.result.current[2].reset())
    expect(hook.result.current[0].reason).toBe('已存原因')
    hook.rerender({ scope: 'record:v4:edit' })
    expect(hook.result.current[0].reason).toBe('')
    expect(hook.result.current[2].hasDraft).toBe(false)
  })

  it('相同作用域 rebase 应用显式新值，但不把它当已保存快照', () => {
    const hook = renderHook(() => useDraftState('record:v2:edit', { reason: '' }))
    act(() => hook.result.current[1]({ reason: '已存' }))
    act(() => { hook.result.current[2].save() })
    act(() => { hook.result.current[2].clear(); hook.result.current[2].rebase('record:v2:edit', { reason: '' }) })
    expect(hook.result.current[0].reason).toBe('')
    expect(hook.result.current[2].hasDraft).toBe(false)
    expect(localStorage.length).toBe(0)
  })

  it('卸载后的旧控制器不能删除或迁移重新打开后保存的草稿', () => {
    const first = renderHook(() => useDraftState('record:v1', { reason: '' }))
    const stale = first.result.current[2]
    first.unmount()
    const second = renderHook(() => useDraftState('record:v1', { reason: '' }))
    act(() => second.result.current[1]({ reason: '新草稿' }))
    act(() => { second.result.current[2].save() })
    act(() => { stale.clear(); expect(stale.rebase('record:v2')).toBe(false) })
    expect(localStorage.getItem('qms.draft.v1:standalone:record:v1')).toBe(JSON.stringify({ value: { reason: '新草稿' } }))
    expect(localStorage.getItem('qms.draft.v1:standalone:record:v2')).toBeNull()
  })

  it('未存草稿 rebase 仅保留内存，不自动落盘', () => {
    const hook = renderHook(({ scope }) => useDraftState(scope, { reason: '' }), { initialProps: { scope: 'record:v2:edit' } })
    act(() => hook.result.current[1]({ reason: '未保存' }))
    act(() => { hook.result.current[2].rebase('record:v3:edit') })
    hook.rerender({ scope: 'record:v3:edit' })
    expect(hook.result.current[0].reason).toBe('未保存')
    expect(hook.result.current[2].hasDraft).toBe(false)
    expect(localStorage.length).toBe(0)
  })

  it('切换记录或身份后，旧响应不能 rebase；已暂存迁移也不能跨身份读取', () => {
    let identity = 'tenant-a:actor-a'
    const wrapper = ({ children }: { children: ReactNode }) => <DraftScopeProvider scope={identity}>{children}</DraftScopeProvider>
    const hook = renderHook(({ scope }) => useDraftState(scope, { reason: '' }), { wrapper, initialProps: { scope: 'record:v2:edit' } })
    act(() => hook.result.current[1]({ reason: 'A 的输入' }))
    act(() => { hook.result.current[2].save() })
    const stale = hook.result.current[2]
    act(() => { stale.rebase('record:v3:edit') })
    identity = 'tenant-b:actor-b'
    hook.rerender({ scope: 'record:v3:edit' })
    expect(hook.result.current[0].reason).toBe('')
    act(() => { expect(stale.rebase('record:v4:edit')).toBe(false) })
    expect(localStorage.getItem('qms.draft.v1:tenant-b:actor-b:record:v3:edit')).toBeNull()
    expect(localStorage.getItem('qms.draft.v1:tenant-a:actor-a:record:v4:edit')).toBeNull()
    identity = 'tenant-a:actor-a'
    hook.rerender({ scope: 'other-record:v2:edit' })
    act(() => { expect(stale.rebase('record:v5:edit')).toBe(false) })
    expect(hook.result.current[0].reason).toBe('')
  })

  it('rebase 落盘失败保留当前输入，不宣称新版本已存', () => {
    const hook = renderHook(({ scope }) => useDraftState(scope, { reason: '' }), { initialProps: { scope: 'record:v2:edit' } })
    act(() => hook.result.current[1]({ reason: '保留' }))
    act(() => { hook.result.current[2].save() })
    const spy = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => { throw new Error('quota') })
    act(() => { expect(hook.result.current[2].rebase('record:v3:edit')).toBe(false) })
    hook.rerender({ scope: 'record:v3:edit' })
    expect(hook.result.current[0].reason).toBe('保留')
    expect(hook.result.current[2].status).toBe('error')
    expect(hook.result.current[2].hasDraft).toBe(false)
    spy.mockRestore()
  })
  it('不同租户和人员互不读取草稿，同一人员可以恢复', () => {
    const wrapper = (scope: string) => ({ children }: { children: ReactNode }) => <DraftScopeProvider scope={scope}>{children}</DraftScopeProvider>
    const first = renderHook(() => useDraftState('create', { title: '' }), { wrapper: wrapper('tenant-a:actor-a') })
    act(() => first.result.current[1]({ title: 'A 的草稿' }))
    act(() => { first.result.current[2].save() })
    const otherTenant = renderHook(() => useDraftState('create', { title: '' }), { wrapper: wrapper('tenant-b:actor-a') })
    const otherActor = renderHook(() => useDraftState('create', { title: '' }), { wrapper: wrapper('tenant-a:actor-b') })
    const sameActor = renderHook(() => useDraftState('create', { title: '' }), { wrapper: wrapper('tenant-a:actor-a') })
    expect(otherTenant.result.current[0].title).toBe('')
    expect(otherActor.result.current[0].title).toBe('')
    expect(sameActor.result.current[0].title).toBe('A 的草稿')
  })

  it('损坏或错误类型的草稿不会进入表单，切换作用域会读取正确草稿', () => {
    localStorage.setItem('qms.draft.v1:standalone:bad', '{"value":{"title":42}}')
    const hook = renderHook(({ scope }) => useDraftState(scope, { title: '' }), { initialProps: { scope: 'bad' } })
    expect(hook.result.current[0].title).toBe('')
    act(() => hook.result.current[1]({ title: '新内容' }))
    act(() => { hook.result.current[2].save() })
    hook.rerender({ scope: 'other' })
    expect(hook.result.current[0].title).toBe('')
    hook.rerender({ scope: 'bad' })
    expect(hook.result.current[0].title).toBe('新内容')
  })

  it('保存不完整数据，重新打开恢复，不提交业务记录', () => {
    const first = renderHook(() => useDraftState('create:ChangeControl', { title: '', changeType: '' }))
    act(() => first.result.current[1]({ title: '未完成的变更', changeType: '' }))
    act(() => { expect(first.result.current[2].save()).toBe(true) })
    first.unmount()
    const second = renderHook(() => useDraftState('create:ChangeControl', { title: '', changeType: '' }))
    expect(second.result.current[0]).toEqual({ title: '未完成的变更', changeType: '' })
    expect(second.result.current[2].hasDraft).toBe(true)
    act(() => second.result.current[2].clear())
    second.unmount()
    const third = renderHook(() => useDraftState('create:ChangeControl', { title: '', changeType: '' }))
    expect(third.result.current[0].title).toBe('')
  })

  it('对象类型与记录版本的草稿互不串用', () => {
    const first = renderHook(() => useDraftState('edit:A:1', { reason: '' }))
    act(() => first.result.current[1]({ reason: 'A 的原因' }))
    act(() => { first.result.current[2].save() })
    const second = renderHook(() => useDraftState('edit:B:1', { reason: '' }))
    const third = renderHook(() => useDraftState('edit:A:2', { reason: '' }))
    expect(second.result.current[0].reason).toBe('')
    expect(third.result.current[0].reason).toBe('')
  })

  it('存储失败不提示保存成功，表单内容保留', () => {
    const hook = renderHook(() => useDraftState('storage-failure', { title: '' }))
    act(() => hook.result.current[1]({ title: '保留内容' }))
    const spy = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => { throw new Error('quota') })
    act(() => { expect(hook.result.current[2].save()).toBe(false) })
    expect(hook.result.current[2].status).toBe('error')
    expect(hook.result.current[0].title).toBe('保留内容')
    spy.mockRestore()
  })
})
