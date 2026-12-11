import { describe, expect, it, vi } from 'vitest'
import { act, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { WorkbenchPage } from '@/features/workbench/WorkbenchPage'
import type { QmsDataApi } from '@/shared/api/data'
import type { ActorType, ContainmentAction, QualityEvent } from '@/shared/types'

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
  traitRef: 'food.temperature_excursion',
  traitPayload: { measured_value: 92, limit_max: 90, unit: 'celsius' },
  citations: [
    {
      refType: 'CONTROLLED_DOCUMENT',
      refId: 'doc-1',
      version: '1.0',
      quote: '杀菌温度不得低于 72℃。',
    },
  ],
  sourceRefs: [],
  closure: { isClear: false, blockers: [{ code: 'CONTAINMENT_PENDING', detail: null }] },
  closedAt: null,
}

const clearEvent: QualityEvent = {
  ...event,
  closure: { isClear: true, blockers: [] },
}

const containment: ContainmentAction = {
  id: 'ca-1',
  actionType: 'LOT_HOLD',
  instruction: '冻结 LOT-2026-0001',
  status: 'ACKNOWLEDGED',
  commandId: 'CMD-001',
  sourceSystem: 'WMS',
  actualState: null,
  verificationKind: null, escalation: null,
  evidence: [],
  verifiedAt: null,
}

function fakeApi(overrides: Partial<QmsDataApi> = {}): QmsDataApi {
  return {
    listEvents: vi.fn(async () => [event]),
    createEventFromSource: vi.fn(async () => event),
    getEvent: vi.fn(async () => event),
    reviseEvent: vi.fn(async () => undefined),
    signEvent: vi.fn(async () => undefined),
    transitionEvent: vi.fn(async () => undefined),
    listContainmentActions: vi.fn(async () => []),
    createContainmentAction: vi.fn(async () => containment ?? { id: 'ca-new', actionType: 'LOT_HOLD' as const, instruction: 'LOT_HOLD LOT-1', status: 'PENDING' as const, commandId: 'CMD-NEW', sourceSystem: 'WMS', actualState: null, verificationKind: null, escalation: null, evidence: [], verifiedAt: null }),
    listAuditEntries: vi.fn(async () => []),
    verifyAuditChain: vi.fn(async () => ({
      valid: true,
      checkedRows: 3,
      brokenSeqId: null,
      tipHash: 'abc123',
      limitation: '仅能发现未同步的篡改',
    })),
    runAutoOq: vi.fn(async () => ({
      disclaimer: 'Auto-OQ 是测试证据，不是认证结论',
      cases: [{ id: 'G3', title: 'G3 代理签署拦截', status: 'PASSED' as const, detail: '403' }],
      goldenLoop: [],
      goldenLoopNote: '',
      substitutesForCustomerAcceptance: false,
    })),
    listCapas: vi.fn(async () => []),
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

async function renderPage(api: QmsDataApi, open = true, actorType: ActorType = 'HUMAN') {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  })
  const view = render(
    <QueryClientProvider client={queryClient}>
      <WorkbenchPage api={api} actorType={actorType} />
    </QueryClientProvider>,
  )
  if (open) await userEvent.click(await screen.findByRole('button', { name: event.title }))
  return view
}

describe('质量工作台', () => {
  it('空事件列表保留可访问的列表区域，不自动打开表单', async () => {
    const api = fakeApi({ listEvents: vi.fn(async () => []) })
    await renderPage(api, false)
    const list = screen.getByRole('navigation', { name: '质量事件' })
    expect(await within(list).findByText('暂无记录')).toBeInTheDocument()
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
    expect(api.getEvent).not.toHaveBeenCalled()
  })

  it('默认只有列表，点击事件才打开详情抽屉，关闭后不自动选择首条', async () => {
    const api = fakeApi()
    await renderPage(api, false)

    await screen.findByRole('button', { name: event.title })
    expect(screen.queryByRole('heading', { name: event.title })).not.toBeInTheDocument()
    expect(screen.queryByLabelText('签署密码')).not.toBeInTheDocument()
    expect(screen.queryByLabelText('围堵原因')).not.toBeInTheDocument()
    expect(api.getEvent).not.toHaveBeenCalled()
    expect(api.listContainmentActions).not.toHaveBeenCalled()
    expect(api.listAuditEntries).not.toHaveBeenCalled()
    expect(within(screen.getByRole('region', { name: '质量事件' })).getByRole('button', { name: '新增记录' })).toBeEnabled()
    expect(screen.queryByRole('link', { name: '新增记录' })).not.toBeInTheDocument()

    await userEvent.click(screen.getByRole('button', { name: event.title }))
    expect(await screen.findByLabelText('描述')).toHaveValue(event.description)
    expect(screen.getByRole('dialog')).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
    expect(screen.queryByLabelText('描述')).not.toBeInTheDocument()
  })

  it('新增抽屉引用源记录创建成功后关闭并刷新同一事件列表，不选择详情', async () => {
    const created = { ...event, id: 'event-new', title: '新的质量异常', status: 'OPEN' as const }
    const listEvents = vi.fn().mockResolvedValueOnce([event]).mockResolvedValue([created, event])
    const api = fakeApi({ listEvents, createEventFromSource: vi.fn(async () => created) })
    await renderPage(api, false)
    await userEvent.click(await within(screen.getByRole('region', { name: '质量事件' })).findByRole('button', { name: '新增记录' }))
    expect(screen.getByRole('dialog', { name: '新增记录 · 质量事件' })).toBeInTheDocument()
    expect(screen.queryByLabelText('签署密码')).not.toBeInTheDocument()
    expect(screen.queryByLabelText('围堵原因')).not.toBeInTheDocument()
    await userEvent.type(screen.getByLabelText('源记录 ID（UUID）'), '11111111-1111-4111-8111-111111111111')
    await userEvent.type(screen.getByLabelText('确定性规则 ID'), 'registered-rule')
    await userEvent.type(screen.getByLabelText('事件标题'), created.title)
    await userEvent.click(screen.getByRole('button', { name: '保存草稿' }))
    await userEvent.click(screen.getByRole('button', { name: '创建事件' }))
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument())
    expect(await screen.findByRole('button', { name: created.title })).toBeInTheDocument()
    expect(listEvents).toHaveBeenCalledTimes(2)
    expect(api.createEventFromSource).toHaveBeenCalledWith({
      sourceRecordId: '11111111-1111-4111-8111-111111111111', ruleId: 'registered-rule',
      title: created.title, severity: 'MAJOR', description: '',
    })
    expect(api.getEvent).not.toHaveBeenCalled()
    expect(Object.keys(localStorage)).toHaveLength(0)
    await userEvent.click(within(screen.getByRole('region', { name: '质量事件' })).getByRole('button', { name: '新增记录' }))
    expect(screen.getByLabelText('事件标题')).toHaveValue('')
  })

  it('创建成功时不能复用提交前仍在进行的列表查询', async () => {
    const created = { ...event, id: 'event-new', title: '新创建事件', status: 'OPEN' as const }
    let releaseFirst!: (items: QualityEvent[]) => void
    const first = new Promise<QualityEvent[]>((resolve) => { releaseFirst = resolve })
    const listEvents = vi.fn().mockReturnValueOnce(first).mockResolvedValue([created, event])
    const api = fakeApi({ listEvents, createEventFromSource: vi.fn(async () => created) })
    await renderPage(api, false)
    await userEvent.click(within(screen.getByRole('region', { name: '质量事件' })).getByRole('button', { name: '新增记录' }))
    await userEvent.type(screen.getByLabelText('源记录 ID（UUID）'), '11111111-1111-4111-8111-111111111111')
    await userEvent.type(screen.getByLabelText('确定性规则 ID'), 'registered-rule')
    await userEvent.type(screen.getByLabelText('事件标题'), created.title)
    await userEvent.click(screen.getByRole('button', { name: '创建事件' }))
    await waitFor(() => expect(api.createEventFromSource).toHaveBeenCalledOnce())
    await act(async () => { releaseFirst([event]) })
    expect(await screen.findByRole('button', { name: created.title })).toBeInTheDocument()
    expect(listEvents).toHaveBeenCalledTimes(2)
    expect(api.getEvent).not.toHaveBeenCalled()
  })

  it('创建失败不刷新列表、不关闭抽屉；保存的不完整草稿关闭重开可恢复', async () => {
    const api = fakeApi({ createEventFromSource: vi.fn(async () => { throw new Error('server failure') }) })
    await renderPage(api, false)
    await userEvent.click(within(screen.getByRole('region', { name: '质量事件' })).getByRole('button', { name: '新增记录' }))
    await userEvent.type(screen.getByLabelText('事件标题'), '待补充的异常')
    await userEvent.click(screen.getByRole('button', { name: '保存草稿' }))
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    await userEvent.click(within(screen.getByRole('region', { name: '质量事件' })).getByRole('button', { name: '新增记录' }))
    expect(screen.getByLabelText('事件标题')).toHaveValue('待补充的异常')
    expect(screen.getByLabelText('确定性规则 ID')).toHaveValue('')
    await userEvent.type(screen.getByLabelText('源记录 ID（UUID）'), '11111111-1111-4111-8111-111111111111')
    await userEvent.type(screen.getByLabelText('确定性规则 ID'), 'registered-rule')
    await userEvent.click(screen.getByRole('button', { name: '保存草稿' }))
    await userEvent.click(screen.getByRole('button', { name: '创建事件' }))
    expect(await screen.findByText('创建事件失败。输入和已保存草稿已保留，请核查源记录、规则及权限后重试。')).toBeInTheDocument()
    expect(screen.getByRole('dialog')).toBeInTheDocument()
    expect(screen.getByLabelText('事件标题')).toHaveValue('待补充的异常')
    expect(api.listEvents).toHaveBeenCalledTimes(1)
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    await userEvent.click(within(screen.getByRole('region', { name: '质量事件' })).getByRole('button', { name: '新增记录' }))
    expect(screen.getByLabelText('事件标题')).toHaveValue('待补充的异常')
    expect(screen.queryByText('创建事件失败。输入和已保存草稿已保留，请核查源记录、规则及权限后重试。')).not.toBeInTheDocument()
  })

  it('新增提交 pending 时抽屉不能关闭或重复创建', async () => {
    let reject!: (error: Error) => void
    const api = fakeApi({ createEventFromSource: vi.fn(() => new Promise<QualityEvent>((_, fail) => { reject = fail })) })
    await renderPage(api, false)
    await userEvent.click(within(screen.getByRole('region', { name: '质量事件' })).getByRole('button', { name: '新增记录' }))
    await userEvent.type(screen.getByLabelText('源记录 ID（UUID）'), '11111111-1111-4111-8111-111111111111')
    await userEvent.type(screen.getByLabelText('确定性规则 ID'), 'registered-rule')
    await userEvent.type(screen.getByLabelText('事件标题'), '异常')
    const submit = screen.getByRole('button', { name: '创建事件' })
    await userEvent.click(submit)
    await userEvent.click(submit)
    expect(submit).toBeDisabled()
    const close = screen.getByRole('button', { name: '关闭抽屉' })
    expect(close).toBeDisabled()
    await userEvent.click(close)
    expect(screen.getByRole('dialog')).toBeInTheDocument()
    expect(api.createEventFromSource).toHaveBeenCalledTimes(1)
    reject(new Error('test complete'))
    await waitFor(() => expect(close).toBeEnabled())
  })

  it('AGENT 的新增入口不可用，不调用创建 API', async () => {
    const api = fakeApi()
    await renderPage(api, false, 'AGENT')
    const add = within(screen.getByRole('region', { name: '质量事件' })).getByRole('button', { name: '新增记录' })
    expect(add).toBeDisabled()
    await userEvent.click(add)
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
    expect(api.createEventFromSource).not.toHaveBeenCalled()
  })

  it('围堵列表仅在点击新增记录后打开表单，关闭后恢复事件详情', async () => {
    await renderPage(fakeApi(), false)
    await userEvent.click(await screen.findByRole('button', { name: event.title }))
    await userEvent.type(await screen.findByLabelText('描述'), '未保存的调查')
    const parent = screen.getByRole('dialog')
    expect(screen.queryByLabelText('围堵原因')).not.toBeInTheDocument()
    await userEvent.click(within(parent.querySelector('.containment-list') as HTMLElement).getByRole('button', { name: '新增记录' }))
    const form = await screen.findByLabelText('围堵原因')
    const child = form.closest('dialog')!
    expect(child).not.toBe(parent)
    expect(within(child).queryByLabelText('签署密码')).not.toBeInTheDocument()
    expect(screen.getAllByRole('dialog')).toHaveLength(2)
    await userEvent.click(within(child).getByRole('button', { name: '关闭抽屉' }))
    expect(await screen.findByLabelText('描述')).toHaveValue(`${event.description}未保存的调查`)
    expect(screen.queryByLabelText('围堵原因')).not.toBeInTheDocument()
  })

  it('事件内 CAPA 新增保留关联、父抽屉输入和独立草稿', async () => {
    const api = fakeApi()
    await renderPage(api)
    await userEvent.type(await screen.findByLabelText('描述'), '未保存的补充')
    const parent = screen.getByRole('dialog')
    const section = parent.querySelector('.capa-section') as HTMLElement
    await waitFor(() => expect(api.listCapas).toHaveBeenCalledWith(event.id))
    await userEvent.click(within(section).getByRole('button', { name: '新增记录' }))
    const title = await screen.findByLabelText('CAPA 标题')
    const child = title.closest('dialog')!
    expect(child).not.toBe(parent)
    expect(screen.getAllByRole('dialog')).toHaveLength(2)
    await userEvent.type(title, '关联事件的未完成计划')
    await userEvent.click(within(child).getByRole('button', { name: '保存草稿' }))
    expect(localStorage.getItem(`qms.draft.v1:standalone:capa:plan:${event.id}:new:v1`)).toContain('关联事件的未完成计划')
    await userEvent.click(within(child).getByRole('button', { name: '关闭抽屉' }))
    expect(screen.getAllByRole('dialog')).toHaveLength(1)
    expect(screen.getByLabelText('描述')).toHaveValue(`${event.description}未保存的补充`)
    await userEvent.click(within(parent).getByRole('button', { name: '关闭抽屉' }))
    expect(within(parent).getByRole('alert')).toHaveTextContent('有未保存的修改')
    expect(api.createCapa).not.toHaveBeenCalled()
  })

  it('切换记录分别恢复编辑与流转草稿，不保存或恢复签署密码', async () => {
    const second = { ...event, id: 'event-2', title: '第二条事件', description: '第二条描述' }
    const api = fakeApi({
      listEvents: vi.fn(async () => [event, second]),
      getEvent: vi.fn(async (id) => id === event.id ? event : second),
    })
    await renderPage(api)
    await userEvent.clear(await screen.findByLabelText('描述'))
    await userEvent.type(screen.getByLabelText('描述'), '第一条编辑草稿')
    await userEvent.type(screen.getByLabelText('签署密码'), 'OneTimePass!')
    await userEvent.click(within(screen.getByLabelText('描述').closest('section')!).getByRole('button', { name: '保存草稿' }))
    await userEvent.type(screen.getByLabelText('流转原因'), '第一条流转草稿')
    await userEvent.click(within(screen.getByLabelText('流转原因').closest('section')!).getByRole('button', { name: '保存草稿' }))
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(screen.getByRole('alert')).toHaveTextContent('有未保存的修改')
    await userEvent.click(screen.getByRole('button', { name: '放弃修改并关闭' }))
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: second.title }))
    expect(await screen.findByLabelText('描述')).toHaveValue(second.description)
    expect(screen.getByLabelText('流转原因')).toHaveValue('')
    expect(screen.getByLabelText('签署密码')).toHaveValue('')
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    await userEvent.click(screen.getByRole('button', { name: event.title }))
    expect(await screen.findByLabelText('描述')).toHaveValue('第一条编辑草稿')
    expect(screen.getByLabelText('流转原因')).toHaveValue('第一条流转草稿')
    expect(screen.getByLabelText('签署密码')).toHaveValue('')
    expect(JSON.stringify(Object.values(localStorage))).not.toContain('OneTimePass!')
    expect(api.reviseEvent).not.toHaveBeenCalled()
    expect(api.transitionEvent).not.toHaveBeenCalled()
    expect(api.signEvent).not.toHaveBeenCalled()
  })

  it('提交事件修订时冻结同一抽屉所有业务表单，禁止交叉提交', async () => {
    let finish!: () => void
    const api = fakeApi({ reviseEvent: vi.fn(() => new Promise<void>((resolve) => { finish = resolve })) })
    await renderPage(api)
    await userEvent.type(await screen.findByLabelText('修改原因'), '现场复核')
    await userEvent.click(screen.getByRole('button', { name: '保存修订' }))
    expect(screen.getByLabelText('描述')).toBeDisabled()
    expect(screen.getByLabelText('流转原因')).toBeDisabled()
    expect(screen.getByLabelText('签署密码')).toBeDisabled()
    expect(screen.getByRole('button', { name: '提交状态流转' })).toBeDisabled()
    expect(screen.getByRole('button', { name: '确认签署审阅' })).toBeDisabled()
    await userEvent.click(screen.getByRole('button', { name: '确认签署审阅' }))
    expect(api.signEvent).not.toHaveBeenCalled()
    await act(async () => { finish() })
    await waitFor(() => expect(screen.getByLabelText('流转原因')).toBeEnabled())
  })

  it('同一事件签署增加版本时保留编辑输入，只迁移最后显式保存的草稿', async () => {
    let current = clearEvent
    const api = fakeApi({
      getEvent: vi.fn(async () => current),
      signEvent: vi.fn(async () => { current = { ...clearEvent, version: 2 } }),
    })
    await renderPage(api)
    await userEvent.clear(await screen.findByLabelText('描述'))
    await userEvent.type(screen.getByLabelText('描述'), '已存的调查草稿')
    const editor = screen.getByLabelText('描述').closest('section')!
    await userEvent.click(within(editor).getByRole('button', { name: '保存草稿' }))
    await userEvent.type(screen.getByLabelText('描述'), '未保存的补充')
    await userEvent.type(screen.getByLabelText('修改原因'), '未提交的原因')
    await userEvent.type(screen.getByLabelText('签署密码'), 'OneTimePass!')
    await userEvent.click(screen.getByRole('button', { name: '确认签署审阅' }))
    await waitFor(() => expect(api.getEvent).toHaveBeenCalledTimes(2))
    expect(screen.getByLabelText('描述')).toHaveValue('已存的调查草稿未保存的补充')
    expect(screen.getByLabelText('修改原因')).toHaveValue('未提交的原因')
    expect(JSON.parse(localStorage.getItem('qms.draft.v1:standalone:event:event-1:v2:edit')!)).toEqual({
      value: { description: '已存的调查草稿', reasonForChange: '' },
    })
    expect(api.reviseEvent).not.toHaveBeenCalled()
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(screen.getByRole('alert')).toHaveTextContent('有未保存的修改')
  })

  it('流转改变状态与版本后清理提交前草稿，关闭不误报未保存', async () => {
    let current = event
    const api = fakeApi({
      getEvent: vi.fn(async () => current),
      transitionEvent: vi.fn(async () => { current = { ...event, status: 'OPEN', version: 2 } }),
    })
    await renderPage(api)
    await userEvent.selectOptions(await screen.findByLabelText('目标状态'), 'OPEN')
    await userEvent.type(screen.getByLabelText('流转原因'), '复核通过')
    await userEvent.click(within(screen.getByLabelText('流转原因').closest('section')!).getByRole('button', { name: '保存草稿' }))
    const key = 'qms.draft.v1:standalone:event:event-1:transition:AI_DRAFTED'
    expect(localStorage.getItem(key)).not.toBeNull()
    await userEvent.click(screen.getByRole('button', { name: '提交状态流转' }))
    await waitFor(() => expect(api.getEvent).toHaveBeenCalledTimes(2))
    await waitFor(() => expect(localStorage.getItem(key)).toBeNull())
    expect(screen.getByLabelText('流转原因')).toHaveValue('')
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
  })

  it('修订成功后新版本使用正式描述与空原因，不复制已提交草稿', async () => {
    let current = event
    const api = fakeApi({
      getEvent: vi.fn(async () => current),
      reviseEvent: vi.fn(async (input) => { current = { ...event, version: 2, description: input.description } }),
    })
    await renderPage(api)
    await userEvent.clear(await screen.findByLabelText('描述'))
    await userEvent.type(screen.getByLabelText('描述'), '正式修订描述')
    await userEvent.type(screen.getByLabelText('修改原因'), '复核记录')
    const editor = screen.getByLabelText('描述').closest('section')!
    await userEvent.click(within(editor).getByRole('button', { name: '保存草稿' }))
    await userEvent.click(screen.getByRole('button', { name: '保存修订' }))
    await waitFor(() => expect(screen.getByLabelText('修改原因')).toHaveValue(''))
    expect(screen.getByLabelText('描述')).toHaveValue('正式修订描述')
    expect(localStorage.getItem('qms.draft.v1:standalone:event:event-1:v1:edit')).toBeNull()
    expect(localStorage.getItem('qms.draft.v1:standalone:event:event-1:v2:edit')).toBeNull()
    expect(within(editor).queryByRole('button', { name: '删除已存草稿' })).not.toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
  })

  it('退出页面并清空会话缓存后，旧刷新响应不能回写事件', async () => {
    let finish!: (record: QualityEvent) => void
    const pending = new Promise<QualityEvent>((resolve) => { finish = resolve })
    const getEvent = vi.fn().mockResolvedValueOnce(clearEvent).mockReturnValueOnce(pending)
    const api = fakeApi({ getEvent })
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false }, mutations: { retry: false } } })
    const view = render(<QueryClientProvider client={queryClient}><WorkbenchPage api={api} actorType="HUMAN" /></QueryClientProvider>)
    await userEvent.click(await screen.findByRole('button', { name: event.title }))
    await userEvent.type(await screen.findByLabelText('签署密码'), 'OneTimePass!')
    await userEvent.click(screen.getByRole('button', { name: '确认签署审阅' }))
    await waitFor(() => expect(getEvent).toHaveBeenCalledTimes(2))
    view.unmount()
    queryClient.clear()
    await act(async () => { finish({ ...clearEvent, version: 2 }); await pending })
    expect(queryClient.getQueryData(['event', event.id])).toBeUndefined()
  })

  it('签署失败不迁移或清除其他表单草稿', async () => {
    const api = fakeApi({ getEvent: vi.fn(async () => clearEvent), signEvent: vi.fn().mockRejectedValue(new Error('GATE_DENIED')) })
    await renderPage(api)
    await userEvent.type(await screen.findByLabelText('修改原因'), '保留的修订原因')
    await userEvent.click(within(screen.getByLabelText('描述').closest('section')!).getByRole('button', { name: '保存草稿' }))
    await userEvent.type(screen.getByLabelText('签署密码'), 'OneTimePass!')
    await userEvent.click(screen.getByRole('button', { name: '确认签署审阅' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('GATE_DENIED')
    expect(screen.getByLabelText('修改原因')).toHaveValue('保留的修订原因')
    expect(localStorage.getItem('qms.draft.v1:standalone:event:event-1:v1:edit')).not.toBeNull()
    expect(localStorage.getItem('qms.draft.v1:standalone:event:event-1:v2:edit')).toBeNull()
    expect(api.getEvent).toHaveBeenCalledTimes(1)
  })

  it('展示该事件的围堵动作与审计轨迹', async () => {
    const api = fakeApi({
      listContainmentActions: vi.fn(async () => [containment]),
      listAuditEntries: vi.fn(async () => [
        {
          id: 'audit-1',
          action: 'QUALITY_EVENT_DRAFTED',
          category: 'QUALITY',
          actorKind: 'AGENT' as const,
          objectId: 'event-1',
          occurredAt: '2026-12-05T01:00:00Z',
          payload: { origin: 'AI_DRAFTED' },
        },
      ]),
    })
    await renderPage(api)

    expect(await screen.findByText('冻结 LOT-2026-0001')).toBeInTheDocument()
    expect(await screen.findByText('QUALITY_EVENT_DRAFTED')).toBeInTheDocument()
  })

  it('修订增加版本后保留未提交的流转原因和签署输入', async () => {
    let current = event
    const api = fakeApi({
      getEvent: vi.fn(async () => current),
      reviseEvent: vi.fn(async () => { current = { ...event, version: 2 } }),
    })
    await renderPage(api)
    await userEvent.type(await screen.findByLabelText('流转原因'), '未完成的流转')
    await userEvent.click(within(screen.getByLabelText('流转原因').closest('section')!).getByRole('button', { name: '保存草稿' }))
    await userEvent.type(screen.getByLabelText('流转原因'), '补充')
    await userEvent.type(screen.getByLabelText('签署密码'), 'OneTimePass!')
    await userEvent.type(screen.getByLabelText('修改原因'), '修订说明')
    await userEvent.click(screen.getByRole('button', { name: '保存修订' }))
    await waitFor(() => expect(api.getEvent).toHaveBeenCalledTimes(2))
    expect(screen.getByLabelText('流转原因')).toHaveValue('未完成的流转补充')
    expect(screen.getByLabelText('签署密码')).toHaveValue('OneTimePass!')
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(screen.getByRole('alert')).toHaveTextContent('有未保存的修改')
    expect(JSON.stringify(Object.values(localStorage))).not.toContain('OneTimePass!')
  })

  it('提交修订时携带版本与修改原因', async () => {
    const api = fakeApi()
    await renderPage(api)

    await userEvent.type(await screen.findByLabelText('修改原因'), '现场复核')
    await userEvent.click(screen.getByRole('button', { name: '保存修订' }))

    await waitFor(() =>
      expect(api.reviseEvent).toHaveBeenCalledWith({
        eventId: 'event-1',
        version: 1,
        description: '杀菌温度持续低于关键限值。',
        reasonForChange: '现场复核',
      }),
    )
  })

  it('服务端阻断项禁止关闭签署', async () => {
    await renderPage(fakeApi())

    await userEvent.selectOptions(await screen.findByLabelText('签名含义'), 'CLOSE')

    expect(screen.getByText('围堵尚未核实实际状态')).toBeInTheDocument()
    expect(screen.getByRole('button', { name: '确认签署并关闭' })).toBeDisabled()
  })

  it('无阻断项时提交电子签名', async () => {
    const api = fakeApi({ getEvent: vi.fn(async () => clearEvent) })
    await renderPage(api)

    await userEvent.type(await screen.findByLabelText('签署密码'), 'QaPass123!')
    await userEvent.click(screen.getByRole('button', { name: '确认签署审阅' }))

    await waitFor(() =>
      expect(api.signEvent).toHaveBeenCalledWith({
        eventId: 'event-1',
        password: 'QaPass123!',
        signingMeaning: 'REVIEW',
      }),
    )
  })

  it('工作台聚焦事件处理，不加载独立的系统与召回页面', async () => {
    const api = fakeApi()
    await renderPage(api)

    expect(await screen.findByRole('heading', { name: event.title })).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'SM3 哈希链一键验真' })).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: '运行 Auto-OQ 验证报告' })).not.toBeInTheDocument()
    expect(api.listRecalls).not.toHaveBeenCalled()
    expect(api.listSourceFreshness).not.toHaveBeenCalled()
  })
})
