import { describe, expect, it, vi } from 'vitest'
import { act, render, screen, waitFor, within } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { ObjectsSection, type ObjectsSectionProps } from '@/features/objects/ObjectsSection'
import { ApiError } from '@/shared/api/client'
import { i18n } from '@/shared/i18n'
import { objectsMessages } from '@/shared/locales/objects'
import type {
  ObjectContractSummary,
  ObjectRecord,
  ObjectsApi,
} from '@/shared/api/objects'

const changeContract: ObjectContractSummary = {
  name: 'ChangeControl',
  description: '变更控制',
  workflowStatus: 'IMPLEMENTED',
  ownership: 'QMS_OWNED',
  createAction: 'WRITE_RECORD',
  sourceSystems: [],
  states: ['DRAFT', 'UNDER_REVIEW', 'APPROVED', 'EFFECTIVE', 'CLOSED'],
  initialState: 'DRAFT',
  transitions: [
    { from: 'DRAFT', to: 'UNDER_REVIEW', action: 'WRITE_RECORD', requiresSignature: false, signingMeaning: null },
    { from: 'UNDER_REVIEW', to: 'APPROVED', action: 'SIGN', requiresSignature: true, signingMeaning: 'APPROVAL' },
  ],
  requiredFields: ['title', 'change_type'],
}

const trainingContract: ObjectContractSummary = {
  name: 'TrainingRecord',
  description: '培训记录',
  workflowStatus: 'IMPLEMENTED',
  ownership: 'SOURCE_OWNED',
  createAction: 'RECORD_SOURCE_FACT',
  sourceSystems: ['LMS', 'HR'],
  states: ['ASSIGNED', 'IN_PROGRESS', 'QUALIFIED'],
  initialState: 'ASSIGNED',
  transitions: [
    { from: 'ASSIGNED', to: 'IN_PROGRESS', action: 'RECORD_SOURCE_FACT', requiresSignature: false, signingMeaning: null },
  ],
  requiredFields: ['employee_ref', 'course_ref', 'source_system', 'source_record_ref'],
}

const changeRecord: ObjectRecord = {
  id: 'cc-1',
  objectType: 'ChangeControl',
  status: 'UNDER_REVIEW',
  version: 2,
  payload: { title: 'Retort cycle change', change_type: 'PROCESS' },
  linkedRefs: [],
  sourceSystem: null,
  sourceRecordRef: null,
  createdByKind: 'HUMAN',
  revisions: [
    {
      version: 1,
      status: 'DRAFT',
      payload: { title: 'Retort cycle change', change_type: 'PROCESS' },
      reason: 'created',
      changedByKind: 'HUMAN',
      createdAt: '2026-12-05T00:00:00Z',
    },
    {
      version: 2,
      status: 'UNDER_REVIEW',
      payload: { title: 'Retort cycle change', change_type: 'PROCESS' },
      reason: 'ready for review',
      changedByKind: 'HUMAN',
      createdAt: '2026-12-05T01:00:00Z',
    },
  ],
  signatures: [],
}

const trainingRecord: ObjectRecord = {
  id: 'tr-1',
  objectType: 'TrainingRecord',
  status: 'QUALIFIED',
  version: 3,
  payload: {
    employee_ref: 'EMP-100',
    course_ref: 'COURSE-RETORT',
    source_system: 'LMS',
    source_record_ref: 'LMS-100',
  },
  linkedRefs: [],
  sourceSystem: 'LMS',
  sourceRecordRef: 'LMS-100',
  createdByKind: 'SYSTEM',
  revisions: [],
  signatures: [],
}

function fakeApi(overrides: Partial<ObjectsApi> = {}): ObjectsApi {
  return {
    listContracts: vi.fn(async () => [changeContract, trainingContract]),
    listRecords: vi.fn(async (objectType: string) =>
      objectType === 'TrainingRecord' ? [trainingRecord] : [changeRecord],
    ),
    getRecord: vi.fn(async (objectType: string) =>
      objectType === 'TrainingRecord' ? trainingRecord : changeRecord,
    ),
    createRecord: vi.fn(async () => changeRecord),
    reviseRecord: vi.fn(async () => changeRecord),
    transitionRecord: vi.fn(async () => changeRecord),
    esignRecord: vi.fn(async () => changeRecord),
    ...overrides,
  }
}

function renderSection(api: ObjectsApi, props: Pick<ObjectsSectionProps, 'objectType'> = {}) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  })
  return render(
    <QueryClientProvider client={queryClient}>
      <ObjectsSection api={api} {...props} />
    </QueryClientProvider>,
  )
}

async function saveDrafts(user: Pick<ReturnType<typeof userEvent.setup>, 'click'> = userEvent) {
  for (const button of screen.getAllByRole('button', { name: '保存草稿' })) await user.click(button)
}

describe('对象工作台', () => {
  it.each(['transition', 'esign'] as const)('%s 成功刷新版本只清编辑，保留关联当前输入和已存快照', async (operation) => {
    let live: ObjectRecord = { ...changeRecord, status: operation === 'transition' ? 'DRAFT' : 'UNDER_REVIEW' }
    const write = vi.fn(async () => { live = { ...live, version: 3, status: operation === 'transition' ? 'UNDER_REVIEW' : 'APPROVED' }; return live })
    const api = fakeApi({ getRecord: vi.fn(async () => live), [operation === 'transition' ? 'transitionRecord' : 'esignRecord']: write })
    const user = userEvent.setup()
    const view = renderSection(api, { objectType: 'ChangeControl' })
    await user.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    await user.type(await screen.findByLabelText('变更原因'), '提交原因')
    await user.click(screen.getByLabelText('附加字段 JSON'))
    await user.paste('{"reviewed":true}')
    await user.selectOptions(screen.getByLabelText('关联对象类型'), 'TrainingRecord')
    await user.selectOptions(screen.getByLabelText('关联记录'), 'tr-1')
    await saveDrafts(user)
    const linkKey = 'qms.draft.v1:standalone:objects:ChangeControl:cc-1:link'
    const savedLinks = localStorage.getItem(linkKey)
    expect(savedLinks).not.toBeNull()
    await user.selectOptions(screen.getByLabelText('关联对象类型'), 'ChangeControl')
    await user.selectOptions(screen.getByLabelText('关联记录'), 'cc-1')
    if (operation === 'esign') {
      await user.click(screen.getByRole('button', { name: '签署并流转到已批准' }))
      await user.type(screen.getByLabelText('签名密码'), 'TransientPassword!')
      await user.click(screen.getByRole('button', { name: '确认签署' }))
    } else await user.click(screen.getByRole('button', { name: '流转到评审中' }))
    await screen.findByText(`状态 ${operation === 'transition' ? '评审中' : '已批准'} · 版本 3`)
    await waitFor(() => expect(screen.getByRole('button', { name: '关闭抽屉' })).toBeEnabled())
    expect(screen.getByLabelText('变更原因')).toHaveValue('')
    expect(screen.getByLabelText('附加字段 JSON')).toHaveValue('')
    expect(screen.getByLabelText('关联对象类型')).toHaveValue('ChangeControl')
    expect(screen.getByLabelText('关联记录')).toHaveValue('cc-1')
    expect(localStorage.getItem(linkKey)).toBe(savedLinks)
    expect(localStorage.getItem('qms.draft.v1:standalone:objects:ChangeControl:cc-1:v2:edit')).toBeNull()
    await user.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(screen.getByRole('alert')).toHaveTextContent('有未保存的修改')
    await user.click(screen.getByRole('button', { name: '放弃修改并关闭' }))
    view.unmount()
    renderSection(api, { objectType: 'ChangeControl' })
    await user.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    expect(await screen.findByLabelText('关联对象类型')).toHaveValue('TrainingRecord')
    await waitFor(() => expect(screen.getByLabelText('关联记录')).toHaveValue('tr-1'))
  })

  it('关联成功将编辑当前输入与已存快照分别保留到返回版本，外部版本不恢复', async () => {
    let live = changeRecord
    const api = fakeApi({
      getRecord: vi.fn(async () => live),
      reviseRecord: vi.fn(async () => { live = { ...live, version: 3, linkedRefs: [{ objectType: 'TrainingRecord', id: 'tr-1' }] }; return live }),
    })
    const user = userEvent.setup()
    let view = renderSection(api, { objectType: 'ChangeControl' })
    await user.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    await user.type(await screen.findByLabelText('变更原因'), '已存原因')
    await user.click(screen.getByLabelText('附加字段 JSON'))
    await user.paste('{尚未完成')
    await user.selectOptions(screen.getByLabelText('关联对象类型'), 'TrainingRecord')
    await user.selectOptions(screen.getByLabelText('关联记录'), 'tr-1')
    await saveDrafts(user)
    await user.type(screen.getByLabelText('变更原因'), ' / 最新未存')
    await user.click(screen.getByRole('button', { name: '添加关联' }))
    await screen.findByText('状态 评审中 · 版本 3')
    await waitFor(() => expect(screen.getByRole('button', { name: '关闭抽屉' })).toBeEnabled())
    expect(screen.getByLabelText('变更原因')).toHaveValue('已存原因 / 最新未存')
    expect(screen.getByLabelText('附加字段 JSON')).toHaveValue('{尚未完成')
    expect(screen.getByLabelText('关联对象类型')).toHaveValue('')
    expect(screen.getByLabelText('关联记录')).toHaveValue('')
    expect(localStorage.getItem('qms.draft.v1:standalone:objects:ChangeControl:cc-1:link')).toBeNull()
    const nextKey = 'qms.draft.v1:standalone:objects:ChangeControl:cc-1:v3:edit'
    expect(JSON.parse(localStorage.getItem(nextKey) ?? 'null')).toEqual({ value: { reason: '已存原因', patchText: '{尚未完成' } })
    await user.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(screen.getByRole('alert')).toHaveTextContent('有未保存的修改')
    await user.click(screen.getByRole('button', { name: '放弃修改并关闭' }))
    view.unmount()
    view = renderSection(api, { objectType: 'ChangeControl' })
    await user.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    expect(await screen.findByLabelText('变更原因')).toHaveValue('已存原因')
    expect(screen.getByLabelText('附加字段 JSON')).toHaveValue('{尚未完成')
    view.unmount()
    live = { ...live, version: 4 }
    renderSection(api, { objectType: 'ChangeControl' })
    await user.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    expect(await screen.findByLabelText('变更原因')).toHaveValue('')
    expect(screen.getByLabelText('附加字段 JSON')).toHaveValue('')
    expect(localStorage.getItem(nextKey)).not.toBeNull()
  })

  it.each(['saved', 'unsaved'] as const)('关联成功保留 %s 编辑，不自动保存未存内容', async (mode) => {
    let live = changeRecord
    const api = fakeApi({ getRecord: vi.fn(async () => live), reviseRecord: vi.fn(async () => { live = { ...live, version: 3 }; return live }) })
    const user = userEvent.setup()
    renderSection(api, { objectType: 'ChangeControl' })
    await user.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    await user.type(await screen.findByLabelText('变更原因'), '未提交的原因')
    if (mode === 'saved') await saveDrafts(user)
    await user.selectOptions(screen.getByLabelText('关联对象类型'), 'TrainingRecord')
    await user.selectOptions(screen.getByLabelText('关联记录'), 'tr-1')
    await user.click(screen.getByRole('button', { name: '添加关联' }))
    await screen.findByText('状态 评审中 · 版本 3')
    await waitFor(() => expect(screen.getByRole('button', { name: '关闭抽屉' })).toBeEnabled())
    expect(screen.getByLabelText('变更原因')).toHaveValue('未提交的原因')
    const saved = localStorage.getItem('qms.draft.v1:standalone:objects:ChangeControl:cc-1:v3:edit')
    if (mode === 'saved') expect(saved).not.toBeNull()
    else expect(saved).toBeNull()
    await user.click(screen.getByRole('button', { name: '关闭抽屉' }))
    if (mode === 'saved') expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
    else expect(screen.getByRole('alert')).toHaveTextContent('有未保存的修改')
  })

  it.each(['transition', 'esign', 'link'] as const)('%s 延迟期间禁用所有编辑、操作和关闭，失败保留输入和快照', async (operation) => {
    let reject!: (error: Error) => void
    const pending = new Promise<ObjectRecord>((_, fail) => { reject = fail })
    const write = vi.fn(() => pending)
    const api = fakeApi({
      getRecord: vi.fn(async () => ({ ...changeRecord, status: operation === 'transition' ? 'DRAFT' : 'UNDER_REVIEW' })),
      [operation === 'transition' ? 'transitionRecord' : operation === 'esign' ? 'esignRecord' : 'reviseRecord']: write,
    })
    const user = userEvent.setup()
    renderSection(api, { objectType: 'ChangeControl' })
    await user.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    await user.type(await screen.findByLabelText('变更原因'), '原始原因')
    await user.click(screen.getByLabelText('附加字段 JSON'))
    await user.paste('{"kept":true}')
    await user.selectOptions(screen.getByLabelText('关联对象类型'), 'TrainingRecord')
    await user.selectOptions(screen.getByLabelText('关联记录'), 'tr-1')
    await saveDrafts(user)
    if (operation !== 'transition') {
      await user.click(screen.getByRole('button', { name: '签署并流转到已批准' }))
      await user.type(screen.getByLabelText('签名密码'), 'KeepPassword!')
    }
    const saved = Object.values(localStorage).join('')
    await user.click(screen.getByRole('button', { name: operation === 'transition' ? '流转到评审中' : operation === 'esign' ? '确认签署' : '添加关联' }))
    await waitFor(() => expect(write).toHaveBeenCalledOnce())
    for (const field of ['变更原因', '附加字段 JSON', '关联对象类型', '关联记录', ...(operation === 'transition' ? [] : ['签名密码'])]) {
      expect(screen.getByLabelText(field)).toBeDisabled()
    }
    for (const button of within(screen.getByRole('dialog')).getAllByRole('button')) expect(button).toBeDisabled()
    await user.type(screen.getByLabelText('变更原因'), '不应写入')
    if (operation !== 'transition') await user.type(screen.getByLabelText('签名密码'), '不应写入')
    await user.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(screen.getByRole('dialog')).toBeInTheDocument()
    await act(async () => reject(new Error('WRITE_REJECTED')))
    expect(await screen.findByRole('alert')).toHaveTextContent('WRITE_REJECTED')
    expect(screen.getByLabelText('变更原因')).toHaveValue('原始原因')
    expect(screen.getByLabelText('附加字段 JSON')).toHaveValue('{"kept":true}')
    expect(screen.getByLabelText('关联对象类型')).toHaveValue('TrainingRecord')
    expect(screen.getByLabelText('关联记录')).toHaveValue('tr-1')
    if (operation !== 'transition') expect(screen.getByLabelText('签名密码')).toHaveValue('KeepPassword!')
    expect(Object.values(localStorage).join('')).toBe(saved)
  })

  it('关联成功等待刷新期间仍锁定输入，保留编辑草稿与密码关闭保护', async () => {
    const updated: ObjectRecord = { ...changeRecord, version: 3 }
    let resolveRefresh!: (value: ObjectRecord) => void
    const refresh = new Promise<ObjectRecord>((resolve) => { resolveRefresh = resolve })
    const api = fakeApi({
      getRecord: vi.fn().mockResolvedValueOnce(changeRecord).mockImplementation(() => refresh),
      reviseRecord: vi.fn(async () => updated),
    })
    const user = userEvent.setup()
    renderSection(api, { objectType: 'ChangeControl' })
    await user.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    await user.type(await screen.findByLabelText('变更原因'), '保留编辑')
    await user.selectOptions(screen.getByLabelText('关联对象类型'), 'TrainingRecord')
    await user.selectOptions(screen.getByLabelText('关联记录'), 'tr-1')
    await saveDrafts(user)
    await user.click(screen.getByRole('button', { name: '签署并流转到已批准' }))
    await user.type(screen.getByLabelText('签名密码'), 'UnsubmittedPassword!')
    await user.click(screen.getByRole('button', { name: '添加关联' }))
    await screen.findByText('状态 评审中 · 版本 3')
    expect(screen.getByLabelText('变更原因')).toHaveValue('保留编辑')
    expect(screen.getByLabelText('变更原因')).toBeDisabled()
    expect(screen.getByLabelText('签名密码')).toBeDisabled()
    expect(screen.getByRole('button', { name: '关闭抽屉' })).toBeDisabled()
    await user.type(screen.getByLabelText('签名密码'), '不应写入')
    expect(screen.getByLabelText('签名密码')).toHaveValue('UnsubmittedPassword!')
    await act(async () => resolveRefresh(updated))
    await waitFor(() => expect(screen.getByRole('button', { name: '关闭抽屉' })).toBeEnabled())
    expect(screen.getByLabelText('变更原因')).toHaveValue('保留编辑')
    expect(screen.getByLabelText('签名密码')).toHaveValue('UnsubmittedPassword!')
    expect(Object.values(localStorage).join('')).not.toContain('UnsubmittedPassword!')
    await user.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(screen.getByRole('alert')).toHaveTextContent('有未保存的修改')
    await user.click(screen.getByRole('button', { name: '继续编辑' }))
    await user.click(screen.getByRole('button', { name: '取消签署' }))
    await user.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
    expect(api.esignRecord).not.toHaveBeenCalled()
  })

  it('保存编辑或关联草稿不能取消密码关闭保护，取消签署清密码但不清草稿', async () => {
    const api = fakeApi()
    const user = userEvent.setup()
    renderSection(api, { objectType: 'ChangeControl' })
    await user.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    await user.type(await screen.findByLabelText('变更原因'), '保留草稿')
    await user.click(screen.getByRole('button', { name: '签署并流转到已批准' }))
    await user.type(screen.getByLabelText('签名密码'), 'SecretOnlyInMemory!')
    await saveDrafts(user)
    expect(Object.values(localStorage).join('')).not.toContain('SecretOnlyInMemory!')
    await user.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(screen.getByRole('alert')).toHaveTextContent('有未保存的修改')
    await user.click(screen.getByRole('button', { name: '继续编辑' }))
    expect(screen.getByLabelText('签名密码')).toHaveValue('SecretOnlyInMemory!')
    await user.click(screen.getByRole('button', { name: '取消签署' }))
    await user.click(screen.getByRole('button', { name: '签署并流转到已批准' }))
    expect(screen.getByLabelText('签名密码')).toHaveValue('')
    expect(screen.getByLabelText('变更原因')).toHaveValue('保留草稿')
    await user.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
    expect(api.esignRecord).not.toHaveBeenCalled()
  })
  it('默认仅显示列表，新增抽屉草稿在关闭与重新挂载后恢复', async () => {
    const api = fakeApi()
    const view = renderSection(api, { objectType: 'ChangeControl' })
    await screen.findByRole('navigation', { name: '变更控制列表' })
    expect(screen.queryByLabelText('标题')).not.toBeInTheDocument()
    expect(screen.queryByLabelText('变更原因')).not.toBeInTheDocument()
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: '新增记录' }))
    await userEvent.type(screen.getByLabelText('标题'), '本机未完成记录')
    await saveDrafts()
    expect(api.createRecord).not.toHaveBeenCalled()
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    view.unmount()
    renderSection(api, { objectType: 'ChangeControl' })
    await userEvent.click(await screen.findByRole('button', { name: '新增记录' }))
    expect(screen.getByLabelText('标题')).toHaveValue('本机未完成记录')
    expect(screen.getByLabelText('变更类型')).toHaveValue('')
  })

  it('创建必填字段阻止提交，但不阻止保存未完成草稿', async () => {
    const api = fakeApi()
    renderSection(api, { objectType: 'ChangeControl' })
    await userEvent.click(await screen.findByRole('button', { name: '新增记录' }))

    expect(screen.getByLabelText('标题')).toBeRequired()
    expect(screen.getByLabelText('变更类型')).toBeRequired()
    await userEvent.click(screen.getByRole('button', { name: '创建记录' }))
    expect(api.createRecord).not.toHaveBeenCalled()
    await userEvent.type(screen.getByLabelText('标题'), '尚未填写类型')
    await userEvent.click(screen.getByRole('button', { name: '创建记录' }))
    expect(api.createRecord).not.toHaveBeenCalled()
    await saveDrafts()

    expect(localStorage.getItem('qms.draft.v1:standalone:objects:ChangeControl:create')).toBe(
      JSON.stringify({ value: { title: '尚未填写类型' } }),
    )
    expect(screen.getByText('草稿已保存到本机，重新打开可继续编辑。')).toBeInTheDocument()
    expect(screen.getByRole('dialog', { name: '新建变更控制' })).toBeInTheDocument()
    expect(api.createRecord).not.toHaveBeenCalled()
  })

  it('创建成功清理本机草稿并关闭抽屉回列表，不自动打开返回记录', async () => {
    const api = fakeApi()
    const view = renderSection(api, { objectType: 'ChangeControl' })
    const draftKey = 'qms.draft.v1:standalone:objects:ChangeControl:create'
    await userEvent.click(await screen.findByRole('button', { name: '新增记录' }))
    await userEvent.type(screen.getByLabelText('标题'), '新提交的变更')
    await userEvent.type(screen.getByLabelText('变更类型'), 'PROCESS')
    await saveDrafts()
    expect(localStorage.getItem(draftKey)).not.toBeNull()
    await userEvent.click(screen.getByRole('button', { name: '创建记录' }))

    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument())
    expect(api.createRecord).toHaveBeenCalledExactlyOnceWith({
      objectType: 'ChangeControl',
      payload: { title: '新提交的变更', change_type: 'PROCESS' },
    })
    expect(localStorage.getItem(draftKey)).toBeNull()
    expect(screen.queryByText('已存草稿')).not.toBeInTheDocument()
    const list = screen.getByRole('navigation', { name: '变更控制列表' })
    expect(within(list).getByRole('button', { name: 'Retort cycle change' })).toHaveAttribute('aria-current', 'false')
    expect(api.getRecord).not.toHaveBeenCalled()
    await waitFor(() => expect(api.listRecords).toHaveBeenCalledTimes(2))

    await userEvent.click(screen.getByRole('button', { name: '新增记录' }))
    expect(screen.getByLabelText('标题')).toHaveValue('')
    expect(screen.getByLabelText('变更类型')).toHaveValue('')
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    view.unmount()
    renderSection(api, { objectType: 'ChangeControl' })
    await userEvent.click(await screen.findByRole('button', { name: '新增记录' }))
    expect(screen.getByLabelText('标题')).toHaveValue('')
    expect(screen.getByLabelText('变更类型')).toHaveValue('')
    expect(screen.queryByRole('button', { name: '删除草稿' })).not.toBeInTheDocument()
  })

  it('创建失败保留抽居读取值与已存草稿，重新保存后可跨挂载恢复', async () => {
    const api = fakeApi({ createRecord: vi.fn(async () => { throw new Error('CREATE_REJECTED') }) })
    const view = renderSection(api, { objectType: 'ChangeControl' })
    const draftKey = 'qms.draft.v1:standalone:objects:ChangeControl:create'
    await userEvent.click(await screen.findByRole('button', { name: '新增记录' }))
    await userEvent.type(screen.getByLabelText('标题'), '已保存标题')
    await userEvent.type(screen.getByLabelText('变更类型'), 'PROCESS')
    await saveDrafts()
    const saved = localStorage.getItem(draftKey)
    await userEvent.clear(screen.getByLabelText('标题'))
    await userEvent.type(screen.getByLabelText('标题'), '失败时最新标题')
    await userEvent.click(screen.getByRole('button', { name: '创建记录' }))

    const drawer = screen.getByRole('dialog', { name: '新建变更控制' })
    expect(await within(drawer).findByRole('alert')).toHaveTextContent('CREATE_REJECTED')
    expect(screen.getAllByRole('alert')).toHaveLength(1)
    expect(screen.getByLabelText('标题')).toHaveValue('失败时最新标题')
    expect(screen.getByLabelText('变更类型')).toHaveValue('PROCESS')
    expect(localStorage.getItem(draftKey)).toBe(saved)
    expect(api.createRecord).toHaveBeenCalledExactlyOnceWith({
      objectType: 'ChangeControl', payload: { title: '失败时最新标题', change_type: 'PROCESS' },
    })
    expect(api.getRecord).not.toHaveBeenCalled()
    await saveDrafts()
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    view.unmount()
    renderSection(api, { objectType: 'ChangeControl' })
    await userEvent.click(await screen.findByRole('button', { name: '新增记录' }))
    expect(screen.getByLabelText('标题')).toHaveValue('失败时最新标题')
    expect(screen.getByLabelText('变更类型')).toHaveValue('PROCESS')
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
  })

  it.each(['create', 'detail'] as const)('%s 抽屉未保存修改需确认，继续编辑保留输入，放弃后才关闭', async (mode) => {
    const api = fakeApi()
    renderSection(api, { objectType: 'ChangeControl' })
    await userEvent.click(await screen.findByRole('button', {
      name: mode === 'create' ? '新增记录' : 'Retort cycle change',
    }))
    const field = await screen.findByLabelText(mode === 'create' ? '标题' : '变更原因')
    await userEvent.type(field, '未保存修改')
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))

    expect(screen.getByRole('alert')).toHaveTextContent('有未保存的修改。请先保存草稿，或确认放弃本次修改。')
    expect(screen.getByRole('dialog')).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: '继续编辑' }))
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
    expect(field).toHaveValue('未保存修改')
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    await userEvent.click(screen.getByRole('button', { name: '放弃修改并关闭' }))

    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
    expect(screen.getByRole('navigation', { name: '变更控制列表' })).toBeInTheDocument()
    expect(localStorage.length).toBe(0)
    expect(api.createRecord).not.toHaveBeenCalled()
    expect(api.reviseRecord).not.toHaveBeenCalled()
    expect(api.transitionRecord).not.toHaveBeenCalled()
    expect(api.esignRecord).not.toHaveBeenCalled()
  })

  it('放弃未保存修改不覆盖之前保存的草稿', async () => {
    const api = fakeApi()
    const view = renderSection(api, { objectType: 'ChangeControl' })
    await userEvent.click(await screen.findByRole('button', { name: '新增记录' }))
    await userEvent.type(screen.getByLabelText('标题'), '之前已保存')
    await saveDrafts()
    await userEvent.type(screen.getByLabelText('标题'), ' / 未保存')
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    await userEvent.click(screen.getByRole('button', { name: '放弃修改并关闭' }))
    view.unmount()
    renderSection(api, { objectType: 'ChangeControl' })
    await userEvent.click(await screen.findByRole('button', { name: '新增记录' }))
    expect(screen.getByLabelText('标题')).toHaveValue('之前已保存')
    expect(screen.getByLabelText('变更类型')).toHaveValue('')
    expect(api.createRecord).not.toHaveBeenCalled()
  })

  it('不同对象类型的创建草稿互不串用，切换与重新挂载后分别恢复', async () => {
    const api = fakeApi({
      listContracts: vi.fn(async () => [changeContract, { ...changeContract, name: 'ControlledDocument' }]),
      listRecords: vi.fn(async () => []),
    })
    const view = renderSection(api)
    const types = await screen.findByRole('navigation', { name: '对象类型' })
    await userEvent.click(await screen.findByRole('button', { name: '新增记录' }))
    await userEvent.type(screen.getByLabelText('标题'), '变更草稿')
    await saveDrafts()
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    await userEvent.click(within(types).getByRole('button', { name: '受控文件' }))
    expect(screen.queryByText('已存草稿')).not.toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: '新增记录' }))
    expect(screen.getByLabelText('标题')).toHaveValue('')
    await userEvent.type(screen.getByLabelText('标题'), '文件草稿')
    await saveDrafts()
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    await userEvent.click(within(types).getByRole('button', { name: '变更控制' }))
    await userEvent.click(screen.getByRole('button', { name: '新增记录' }))
    expect(screen.getByLabelText('标题')).toHaveValue('变更草稿')
    view.unmount()

    renderSection(api, { objectType: 'ControlledDocument' })
    await userEvent.click(await screen.findByRole('button', { name: '新增记录' }))
    expect(screen.getByLabelText('标题')).toHaveValue('文件草稿')
    expect(screen.getByLabelText('变更类型')).toHaveValue('')
    expect(localStorage.length).toBe(2)
    expect(api.createRecord).not.toHaveBeenCalled()
    expect(api.getRecord).not.toHaveBeenCalled()
  })

  it.each(['record', 'type'] as const)('跨 %s 编辑草稿隔离，原因、未完成 JSON 与关联选择分别恢复', async (target) => {
    const secondRecord: ObjectRecord = { ...changeRecord, id: 'cc-2', payload: { title: 'Second change', change_type: 'DOCUMENT' } }
    const api = fakeApi({
      listRecords: vi.fn(async (objectType: string) => objectType === 'TrainingRecord' ? [trainingRecord] : [changeRecord, secondRecord]),
      getRecord: vi.fn(async (objectType: string, recordId: string) =>
        objectType === 'TrainingRecord' ? trainingRecord : recordId === 'cc-2' ? secondRecord : changeRecord,
      ),
    })
    const user = userEvent.setup()
    const view = renderSection(api)
    const types = await screen.findByRole('navigation', { name: '对象类型' })
    await user.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    await user.type(await screen.findByLabelText('变更原因'), '第一条原因')
    await user.click(screen.getByLabelText('附加字段 JSON'))
    await user.paste('{尚未完成')
    await user.selectOptions(screen.getByLabelText('关联对象类型'), 'TrainingRecord')
    await user.selectOptions(await screen.findByLabelText('关联记录'), 'tr-1')
    await saveDrafts(user)
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: '关闭抽屉' }))

    if (target === 'type') await user.click(within(types).getByRole('button', { name: '培训记录' }))
    await user.click(await screen.findByRole('button', { name: target === 'type' ? 'EMP-100' : 'Second change' }))
    expect(await screen.findByLabelText('变更原因')).toHaveValue('')
    expect(screen.getByLabelText('附加字段 JSON')).toHaveValue('')
    expect(screen.getByLabelText('关联对象类型')).toHaveValue('')
    expect(screen.getByLabelText('关联记录')).toHaveValue('')
    expect(screen.queryByRole('button', { name: '删除草稿' })).not.toBeInTheDocument()
    await user.type(screen.getByLabelText('变更原因'), '第二条原因')
    await user.click(screen.getByLabelText('附加字段 JSON'))
    await user.paste('{"second":true}')
    await user.selectOptions(screen.getByLabelText('关联对象类型'), 'ChangeControl')
    await user.selectOptions(await screen.findByLabelText('关联记录'), 'cc-1')
    await saveDrafts(user)
    await user.click(screen.getByRole('button', { name: '关闭抽屉' }))
    if (target === 'type') await user.click(within(types).getByRole('button', { name: '变更控制' }))
    await user.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    expect(await screen.findByLabelText('变更原因')).toHaveValue('第一条原因')
    expect(screen.getByLabelText('附加字段 JSON')).toHaveValue('{尚未完成')
    expect(screen.getByLabelText('关联对象类型')).toHaveValue('TrainingRecord')
    await waitFor(() => expect(screen.getByLabelText('关联记录')).toHaveValue('tr-1'))
    view.unmount()

    renderSection(api, { objectType: target === 'type' ? 'TrainingRecord' : 'ChangeControl' })
    await user.click(await screen.findByRole('button', { name: target === 'type' ? 'EMP-100' : 'Second change' }))
    expect(await screen.findByLabelText('变更原因')).toHaveValue('第二条原因')
    expect(screen.getByLabelText('附加字段 JSON')).toHaveValue('{"second":true}')
    expect(screen.getByLabelText('关联对象类型')).toHaveValue('ChangeControl')
    await waitFor(() => expect(screen.getByLabelText('关联记录')).toHaveValue('cc-1'))
    expect(localStorage.length).toBe(4)
    expect(api.createRecord).not.toHaveBeenCalled()
    expect(api.reviseRecord).not.toHaveBeenCalled()
    expect(api.transitionRecord).not.toHaveBeenCalled()
    expect(api.esignRecord).not.toHaveBeenCalled()
  })

  it('同一记录的新版本不恢复旧版本编辑草稿，旧版本草稿仍保留', async () => {
    const api = fakeApi()
    const user = userEvent.setup()
    const view = renderSection(api, { objectType: 'ChangeControl' })
    await user.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    await user.type(await screen.findByLabelText('变更原因'), '版本 2 的原因')
    await saveDrafts(user)
    const draftKey = 'qms.draft.v1:standalone:objects:ChangeControl:cc-1:v2:edit'
    const saved = localStorage.getItem(draftKey)
    expect(saved).not.toBeNull()
    view.unmount()

    const nextApi = fakeApi({
      listRecords: vi.fn(async () => [{ ...changeRecord, version: 3 }]),
      getRecord: vi.fn(async () => ({ ...changeRecord, version: 3 })),
    })
    renderSection(nextApi, { objectType: 'ChangeControl' })
    await user.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    expect(await screen.findByLabelText('变更原因')).toHaveValue('')
    expect(screen.getByText('状态 评审中 · 版本 3')).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: '删除草稿' })).not.toBeInTheDocument()
    expect(localStorage.getItem(draftKey)).toBe(saved)
    expect(localStorage.getItem('qms.draft.v1:standalone:objects:ChangeControl:cc-1:v3:edit')).toBeNull()
  })

  it('签名密码不落盘，编辑草稿跨挂载恢复后必须重新输入密码', async () => {
    const api = fakeApi()
    const user = userEvent.setup()
    const view = renderSection(api, { objectType: 'ChangeControl' })
    await user.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    await user.type(await screen.findByLabelText('变更原因'), '签署前保存的原因')
    await user.click(screen.getByLabelText('附加字段 JSON'))
    await user.paste('{"reviewed":true}')
    await user.selectOptions(screen.getByLabelText('关联对象类型'), 'TrainingRecord')
    await user.selectOptions(await screen.findByLabelText('关联记录'), 'tr-1')
    await user.click(screen.getByRole('button', { name: '签署并流转到已批准' }))
    await user.type(screen.getByLabelText('签名密码'), 'DoNotPersistPass123!')
    await saveDrafts(user)

    const draftKey = 'qms.draft.v1:standalone:objects:ChangeControl:cc-1:v2:edit'
    expect(JSON.parse(localStorage.getItem(draftKey) ?? 'null')).toEqual({ value: {
      reason: '签署前保存的原因', patchText: '{"reviewed":true}',
    } })
    expect(JSON.parse(localStorage.getItem('qms.draft.v1:standalone:objects:ChangeControl:cc-1:link') ?? 'null')).toEqual({ value: {
      linkType: 'TrainingRecord', linkRecordId: 'tr-1',
    } })
    expect(Object.values(localStorage).join('')).not.toContain('DoNotPersistPass123!')
    expect(Object.values(localStorage).join('')).not.toContain('password')
    await user.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(screen.getByRole('alert')).toHaveTextContent('有未保存的修改')
    await user.click(screen.getByRole('button', { name: '放弃修改并关闭' }))
    await user.click(screen.getByRole('button', { name: 'Retort cycle change' }))
    await user.click(await screen.findByRole('button', { name: '签署并流转到已批准' }))
    expect(screen.getByLabelText('签名密码')).toHaveValue('')
    view.unmount()

    renderSection(api, { objectType: 'ChangeControl' })
    await user.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    expect(await screen.findByLabelText('变更原因')).toHaveValue('签署前保存的原因')
    expect(screen.getByLabelText('附加字段 JSON')).toHaveValue('{"reviewed":true}')
    expect(screen.getByLabelText('关联对象类型')).toHaveValue('TrainingRecord')
    await waitFor(() => expect(screen.getByLabelText('关联记录')).toHaveValue('tr-1'))
    expect(screen.queryByLabelText('签名密码')).not.toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: '签署并流转到已批准' }))
    expect(screen.getByLabelText('签名密码')).toHaveValue('')
    expect(api.esignRecord).not.toHaveBeenCalled()
    expect(api.transitionRecord).not.toHaveBeenCalled()
    expect(api.reviseRecord).not.toHaveBeenCalled()
  })

  it('按契约展示对象类型，来源系统主账不允许人工新建', async () => {
    const api = fakeApi()
    renderSection(api)

    const types = await screen.findByRole('navigation', { name: '对象类型' })
    expect(await within(types).findByRole('button', { name: '变更控制' })).toBeInTheDocument()

    await userEvent.click(await screen.findByRole('button', { name: '新增记录' }))
    expect(await screen.findByLabelText('标题')).toBeInTheDocument()
    expect(screen.getByLabelText('变更类型')).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))

    await userEvent.click(within(types).getByRole('button', { name: '培训记录' }))

    expect(await screen.findByText(/来源系统主账：只能由来源系统写入/)).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: '新增记录' })).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: '创建记录' })).not.toBeInTheDocument()
  })

  it('用契约的必填字段创建记录', async () => {
    const api = fakeApi()
    renderSection(api)

    await userEvent.click(await screen.findByRole('button', { name: '新增记录' }))
    await userEvent.type(await screen.findByLabelText('标题'), 'Retort cycle change')
    await userEvent.type(screen.getByLabelText('变更类型'), 'PROCESS')
    await userEvent.click(screen.getByRole('button', { name: '创建记录' }))

    await waitFor(() =>
      expect(api.createRecord).toHaveBeenCalledWith({
        objectType: 'ChangeControl',
        payload: { title: 'Retort cycle change', change_type: 'PROCESS' },
      }),
    )
  })

  it('工作流状态由流转决定，人工不能写入 status 字段', async () => {
    const api = fakeApi({
      listContracts: vi.fn(async () => [
        { ...changeContract, requiredFields: ['title', 'change_type', 'status'] },
      ]),
    })
    renderSection(api)

    await userEvent.click(await screen.findByRole('button', { name: '新增记录' }))
    await userEvent.type(await screen.findByLabelText('标题'), 'Retort cycle change')
    await userEvent.type(screen.getByLabelText('变更类型'), 'PROCESS')
    expect(screen.queryByLabelText('状态')).not.toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: '创建记录' }))

    await waitFor(() =>
      expect(api.createRecord).toHaveBeenCalledWith({
        objectType: 'ChangeControl',
        payload: { title: 'Retort cycle change', change_type: 'PROCESS' },
      }),
    )
  })

  it('高风险流转必须以对应签署含义和密码签署', async () => {
    const api = fakeApi()
    renderSection(api)

    await userEvent.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    await userEvent.click(await screen.findByRole('button', { name: '签署并流转到已批准' }))
    await userEvent.type(screen.getByLabelText('签名密码'), 'QaPass123!')
    await userEvent.click(screen.getByRole('button', { name: '确认签署' }))

    await waitFor(() =>
      expect(api.esignRecord).toHaveBeenCalledWith({
        objectType: 'ChangeControl',
        recordId: 'cc-1',
        password: 'QaPass123!',
        signingMeaning: 'APPROVAL',
        toState: 'APPROVED',
        reason: 'signed',
      }),
    )
    expect(api.transitionRecord).not.toHaveBeenCalled()
  })

  it('普通流转直接提交并带上原因', async () => {
    const api = fakeApi({
      getRecord: vi.fn(async () => ({ ...changeRecord, status: 'DRAFT', version: 1 })),
    })
    renderSection(api)

    await userEvent.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    await userEvent.type(await screen.findByLabelText('变更原因'), 'ready for review')
    await userEvent.click(screen.getByRole('button', { name: '流转到评审中' }))

    await waitFor(() =>
      expect(api.transitionRecord).toHaveBeenCalledWith({
        objectType: 'ChangeControl',
        recordId: 'cc-1',
        toState: 'UNDER_REVIEW',
        reason: 'ready for review',
        payloadPatch: undefined,
      }),
    )
  })

  it('绑定类型仍保留完整关联类型并原样提交 linked_refs 与版本', async () => {
    const api = fakeApi()
    renderSection(api, { objectType: 'ChangeControl' })
    await userEvent.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    const relatedTypes = await screen.findByLabelText('关联对象类型')
    expect(within(relatedTypes).getByRole('option', { name: '培训记录' })).toHaveValue('TrainingRecord')
    expect(within(relatedTypes).getByRole('option', { name: '变更控制' })).toHaveValue('ChangeControl')
    expect(screen.queryByRole('navigation', { name: '对象类型' })).not.toBeInTheDocument()

    await userEvent.selectOptions(
      await screen.findByLabelText('关联对象类型'),
      'TrainingRecord',
    )
    await userEvent.selectOptions(await screen.findByLabelText('关联记录'), 'tr-1')
    await userEvent.click(screen.getByRole('button', { name: '添加关联' }))

    await waitFor(() =>
      expect(api.reviseRecord).toHaveBeenCalledWith({
        objectType: 'ChangeControl',
        recordId: 'cc-1',
        version: 2,
        reason: 'link a related record',
        linkedRefs: [{ objectType: 'TrainingRecord', id: 'tr-1' }],
      }),
    )
  })

  it('后端守卫拒绝时展示错误信息', async () => {
    const api = fakeApi({
      esignRecord: vi.fn(async () => {
        throw new Error('TRAINING_INCOMPLETE')
      }),
    })
    renderSection(api)

    await userEvent.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    await userEvent.click(await screen.findByRole('button', { name: '签署并流转到已批准' }))
    await userEvent.type(screen.getByLabelText('签名密码'), 'QaPass123!')
    await userEvent.click(screen.getByRole('button', { name: '确认签署' }))

    expect(await screen.findByRole('alert')).toHaveTextContent('TRAINING_INCOMPLETE')
  })

  it('后端守卫拒绝时展示错误码与说明', async () => {
    const api = fakeApi({
      esignRecord: vi.fn(async () => {
        throw new ApiError(409, {
          code: 'TRAINING_INCOMPLETE',
          message: 'training is not complete for: EMP-100',
          request_id: 'req-1',
        })
      }),
    })
    renderSection(api)

    await userEvent.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    await userEvent.click(await screen.findByRole('button', { name: '签署并流转到已批准' }))
    await userEvent.type(screen.getByLabelText('签名密码'), 'QaPass123!')
    await userEvent.click(screen.getByRole('button', { name: '确认签署' }))

    const alert = await screen.findByRole('alert')
    expect(alert).toHaveTextContent('TRAINING_INCOMPLETE')
    expect(alert).toHaveTextContent('training is not complete for: EMP-100')
  })

  it('展示修订历史与签名', async () => {
    const api = fakeApi({
      getRecord: vi.fn(async () => ({
        ...changeRecord,
        signatures: [
          {
            id: 'sig-1',
            objectVersion: 2,
            signerKind: 'HUMAN',
            signingMeaning: 'APPROVAL',
            recordDigest: 'digest-1',
            signedAt: '2026-12-05T02:00:00Z',
          },
        ],
      })),
    })
    renderSection(api)

    await userEvent.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    const history = await screen.findByRole('list', { name: '修订历史' })
    expect(within(history).getAllByRole('listitem')).toHaveLength(2)
    expect(within(history).getByText('ready for review')).toBeInTheDocument()

    const signatures = screen.getByRole('list', { name: '签名记录' })
    expect(within(signatures).getByText('批准')).toBeInTheDocument()
  })

  it('绑定第二个契约时只查询指定类型，不展示内部类型选择器', async () => {
    const api = fakeApi()
    renderSection(api, { objectType: 'TrainingRecord' })

    await userEvent.click(await screen.findByRole('button', { name: 'EMP-100' }))
    expect(await screen.findByRole('dialog', { name: 'EMP-100' })).toBeInTheDocument()
    expect(screen.getByRole('heading', { name: '培训记录' })).toBeInTheDocument()
    expect(screen.queryByRole('navigation', { name: '对象类型' })).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: '创建记录' })).not.toBeInTheDocument()
    expect(api.listRecords).toHaveBeenCalledWith('TrainingRecord')
    expect(api.getRecord).toHaveBeenCalledWith('TrainingRecord', 'tr-1')
    expect(api.listRecords).not.toHaveBeenCalledWith('ChangeControl')
    expect(api.getRecord).not.toHaveBeenCalledWith('ChangeControl', expect.anything())
    expect(screen.getByText('状态 已具备资格 · 版本 3')).toBeInTheDocument()
    expect(screen.getByText('来源 LMS · LMS-100')).toBeInTheDocument()
  })

  it.each(['UnknownContract', 'RiskItem', '', 'changecontrol'])('找不到指定契约 %j 时不回退到其他类型', async (objectType) => {
    const api = fakeApi()
    renderSection(api, { objectType })

    expect(await screen.findByText(/当前服务未提供.*的对象契约/)).toBeInTheDocument()
    expect(screen.queryByRole('navigation', { name: '对象类型' })).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: '创建记录' })).not.toBeInTheDocument()
    expect(api.listRecords).not.toHaveBeenCalled()
    expect(api.getRecord).not.toHaveBeenCalled()
  })

  it('契约加载期间不会提前查询其他类型', async () => {
    let resolveContracts!: (value: ObjectContractSummary[]) => void
    const pending = new Promise<ObjectContractSummary[]>((resolve) => { resolveContracts = resolve })
    const api = fakeApi({ listContracts: vi.fn(() => pending) })
    renderSection(api, { objectType: 'TrainingRecord' })

    expect(screen.getByRole('status')).toHaveTextContent('正在加载对象契约')
    expect(screen.queryByText(/当前服务未提供/)).not.toBeInTheDocument()
    expect(api.listRecords).not.toHaveBeenCalled()
    await act(async () => resolveContracts([changeContract, trainingContract]))
    await userEvent.click(await screen.findByRole('button', { name: 'EMP-100' }))
    expect(await screen.findByRole('dialog', { name: 'EMP-100' })).toBeInTheDocument()
    expect(api.listRecords).not.toHaveBeenCalledWith('ChangeControl')
  })

  it('契约加载失败可重试且不会显示错误的业务页面', async () => {
    const api = fakeApi({
      listContracts: vi.fn()
        .mockRejectedValueOnce(new TypeError('Failed to fetch'))
        .mockResolvedValue([changeContract, trainingContract]),
    })
    renderSection(api, { objectType: 'TrainingRecord' })

    expect(await screen.findByRole('alert')).toHaveTextContent('对象契约加载失败')
    expect(screen.queryByText(/当前服务未提供/)).not.toBeInTheDocument()
    expect(api.listRecords).not.toHaveBeenCalled()
    await userEvent.click(screen.getByRole('button', { name: '重试' }))
    await userEvent.click(await screen.findByRole('button', { name: 'EMP-100' }))
    expect(await screen.findByRole('dialog', { name: 'EMP-100' })).toBeInTheDocument()
  })

  it('无契约的通用视图展示不可用状态', async () => {
    const api = fakeApi({ listContracts: vi.fn(async () => []) })
    renderSection(api)
    expect(await screen.findByText('当前服务未提供对象契约。')).toBeInTheDocument()
    expect(api.listRecords).not.toHaveBeenCalled()
    expect(api.getRecord).not.toHaveBeenCalled()
  })

  it('区分记录列表与详情加载状态', async () => {
    let resolveRecords!: (value: ObjectRecord[]) => void
    let resolveDetail!: (value: ObjectRecord) => void
    const records = new Promise<ObjectRecord[]>((resolve) => { resolveRecords = resolve })
    const detail = new Promise<ObjectRecord>((resolve) => { resolveDetail = resolve })
    const api = fakeApi({ listRecords: vi.fn(() => records), getRecord: vi.fn(() => detail) })
    renderSection(api, { objectType: 'ChangeControl' })

    expect(await screen.findByText('正在加载记录…')).toBeInTheDocument()
    expect(screen.queryByText('暂无记录')).not.toBeInTheDocument()
    expect(api.getRecord).not.toHaveBeenCalled()
    await act(async () => resolveRecords([changeRecord]))
    const recordButton = await screen.findByRole('button', { name: 'Retort cycle change' })
    expect(screen.queryByText('正在加载记录详情…')).not.toBeInTheDocument()
    expect(api.getRecord).not.toHaveBeenCalled()
    await userEvent.click(recordButton)
    expect(await screen.findByText('正在加载记录详情…')).toBeInTheDocument()
    await act(async () => resolveDetail(changeRecord))
    expect(await screen.findByRole('dialog', { name: 'Retort cycle change' })).toBeInTheDocument()
    expect(api.getRecord).toHaveBeenCalledWith('ChangeControl', 'cc-1')
  })

  it.each(['list', 'detail'] as const)('%s 请求失败时展示错误而不是空列表', async (request) => {
    const fail = vi.fn(async () => { throw new TypeError('Failed to fetch') })
    const api = fakeApi(request === 'list' ? { listRecords: fail } : { getRecord: fail })
    renderSection(api, { objectType: 'ChangeControl' })

    if (request === 'detail') {
      await userEvent.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    }
    expect(await screen.findByRole('alert')).toHaveTextContent(
      request === 'list' ? '记录列表加载失败' : '记录详情加载失败',
    )
    expect(screen.queryByText('暂无记录')).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: '签署并流转到已批准' })).not.toBeInTheDocument()
  })

  it('记录列表为空时不查询详情', async () => {
    const api = fakeApi({ listRecords: vi.fn(async () => []) })
    renderSection(api, { objectType: 'ChangeControl' })
    const list = await screen.findByRole('navigation', { name: '变更控制列表' })
    expect(await within(list).findByText('暂无记录')).toBeInTheDocument()
    expect(api.getRecord).not.toHaveBeenCalled()
  })

  it('全部十四个已知类型在通用视图中使用可复用的中英文菜单名称', async () => {
    const names = [
      'QualityEvent', 'ContainmentAction', 'ProblemSolving', 'RecallCase',
      'ChangeControl', 'ControlledDocument', 'TrainingRecord', 'RiskItem',
      'InspectionSpec', 'AuditCase', 'ComplianceParty', 'ProductReference',
      'LotGenealogy', 'EvidenceSnapshot',
    ] as const
    const api = fakeApi({
      listContracts: vi.fn(async () => names.map((name) => ({ ...changeContract, name }))),
      listRecords: vi.fn(async () => []),
    })
    renderSection(api)
    const types = await screen.findByRole('navigation', { name: '对象类型' })
    await waitFor(() => expect(within(types).getAllByRole('button')).toHaveLength(14))
    for (const name of names) {
      expect(within(types).getByRole('button', { name: objectsMessages['zh-CN'][`objectTypes.${name}`] })).toBeInTheDocument()
    }
    await act(async () => { await i18n.changeLanguage('en') })
    for (const name of names) {
      expect(within(types).getByRole('button', { name: objectsMessages.en[`objectTypes.${name}`] })).toBeInTheDocument()
    }
    expect(screen.getByRole('heading', { name: 'Object workbench' })).toBeInTheDocument()
  })

  it('切换语言更新字段和说明，但不修改用户输入或创建请求', async () => {
    const api = fakeApi({
      listContracts: vi.fn(async () => [{ ...changeContract, description: 'Registered only; no workflow is implemented.' }]),
    })
    renderSection(api, { objectType: 'ChangeControl' })
    await userEvent.click(await screen.findByRole('button', { name: '新增记录' }))
    await userEvent.type(await screen.findByLabelText('标题'), '原始标题 / title')
    await userEvent.type(screen.getByLabelText('变更类型'), 'PROCESS')
    expect(screen.queryByText(/Registered only/)).not.toBeInTheDocument()
    expect(screen.getByText(objectsMessages['zh-CN']['objects.description.ChangeControl'])).toBeInTheDocument()

    await act(async () => { await i18n.changeLanguage('en') })
    expect(screen.getByLabelText('Title')).toHaveValue('原始标题 / title')
    expect(screen.getByLabelText('Change type')).toHaveValue('PROCESS')
    expect(screen.getByText(objectsMessages.en['objects.description.ChangeControl'])).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: 'Create record' }))
    await waitFor(() => expect(api.createRecord).toHaveBeenCalledWith({
      objectType: 'ChangeControl',
      payload: { title: '原始标题 / title', change_type: 'PROCESS' },
    }))
    await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument())
    await userEvent.click(screen.getByRole('button', { name: 'Retort cycle change' }))
    expect(await screen.findByText('Status Under review · Version 2')).toBeInTheDocument()
  })

  it('英文签署界面保留状态、签署含义、JSON 和原因的原始请求值', async () => {
    const api = fakeApi()
    const user = userEvent.setup()
    const { container } = renderSection(api, { objectType: 'ChangeControl' })
    await user.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    await user.click(await screen.findByRole('button', { name: '签署并流转到已批准' }))
    expect(screen.getByText('以“批准”签署并流转到已批准')).toBeInTheDocument()
    await user.type(screen.getByLabelText('变更原因'), '批准原因 / user reason')
    await user.click(screen.getByLabelText('附加字段 JSON'))
    await user.paste('{"status":"DRAFT","message":"用户数据","count":3}')
    await user.type(screen.getByLabelText('签名密码'), 'QaPass123!')

    await act(async () => { await i18n.changeLanguage('en') })
    expect(screen.getByText('Sign for “Approval” and move to Approved')).toBeInTheDocument()
    expect(container.querySelector('.object-record-payload')?.textContent).toBe(JSON.stringify(changeRecord.payload, null, 2))
    expect(within(screen.getByRole('list', { name: 'Revision history' })).getByText('ready for review')).toBeInTheDocument()
    await user.click(screen.getByRole('button', { name: 'Confirm signature' }))
    await waitFor(() => expect(api.esignRecord).toHaveBeenCalledWith({
      objectType: 'ChangeControl', recordId: 'cc-1', password: 'QaPass123!',
      signingMeaning: 'APPROVAL', toState: 'APPROVED', reason: '批准原因 / user reason',
      payloadPatch: { status: 'DRAFT', message: '用户数据', count: 3 },
    }))
    expect(api.transitionRecord).not.toHaveBeenCalled()
  })

  it.each([
    ['[]', '附加字段必须是 JSON 对象', 'Additional fields must be a JSON object'],
    ['{invalid}', '附加字段必须是有效的 JSON', 'Additional fields must be valid JSON'],
  ])('JSON 校验错误 %s 在语言切换后即时更新', async (patch, chinese, english) => {
    const api = fakeApi({ getRecord: vi.fn(async () => ({ ...changeRecord, status: 'DRAFT' })) })
    const user = userEvent.setup()
    renderSection(api, { objectType: 'ChangeControl' })
    await user.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    await user.click(await screen.findByLabelText('附加字段 JSON'))
    await user.paste(patch)
    await user.click(screen.getByRole('button', { name: '流转到评审中' }))
    expect(await screen.findByRole('alert')).toHaveTextContent(chinese)
    await act(async () => { await i18n.changeLanguage('en') })
    expect(screen.getByRole('alert')).toHaveTextContent(english)
    expect(screen.getByLabelText('Additional fields (JSON)')).toHaveValue(patch)
    expect(api.transitionRecord).not.toHaveBeenCalled()
  })

  it('已有服务端错误也随语言切换更新', async () => {
    const api = fakeApi({ createRecord: vi.fn(async () => {
      throw new ApiError(403, { code: 'FORBIDDEN', message: 'Forbidden', request_id: 'req-2' })
    }) })
    renderSection(api, { objectType: 'ChangeControl' })
    await userEvent.click(await screen.findByRole('button', { name: '新增记录' }))
    await userEvent.type(screen.getByLabelText('标题'), 'Forbidden change')
    await userEvent.type(screen.getByLabelText('变更类型'), 'PROCESS')
    await userEvent.click(screen.getByRole('button', { name: '创建记录' }))
    expect(await screen.findByRole('alert')).toHaveTextContent('没有执行此操作的权限')
    await act(async () => { await i18n.changeLanguage('en') })
    expect(screen.getByRole('alert')).toHaveTextContent('You do not have permission to perform this action')
    expect(screen.getByRole('alert')).toHaveTextContent('FORBIDDEN')
  })

  it('未知类型、字段和状态保留原标识，说明不使用服务端陈旧文案', async () => {
    const api = fakeApi({
      listContracts: vi.fn(async () => [{ ...changeContract, name: 'FutureContract', requiredFields: ['custom_field'] }]),
      listRecords: vi.fn(async () => [{ ...changeRecord, objectType: 'FutureContract' }]),
      getRecord: vi.fn(async () => ({ ...changeRecord, objectType: 'FutureContract', status: 'FUTURE_STATUS' })),
    })
    renderSection(api, { objectType: 'FutureContract' })
    await userEvent.click(await screen.findByRole('button', { name: '新增记录' }))
    expect(await screen.findByLabelText('custom_field')).toBeInTheDocument()
    expect(screen.getByRole('heading', { name: 'FutureContract' })).toBeInTheDocument()
    expect(screen.getByText(objectsMessages['zh-CN']['objects.description.default'])).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    await userEvent.click(await screen.findByRole('button', { name: 'Retort cycle change' }))
    expect(await screen.findByText('状态 FUTURE_STATUS · 版本 2')).toBeInTheDocument()
    await act(async () => { await i18n.changeLanguage('en') })
    expect(screen.getByText('Status FUTURE_STATUS · Version 2')).toBeInTheDocument()
  })

  it('两种语言的资源键完整对齐且不存在跨模块键', () => {
    expect(Object.keys(objectsMessages.en).sort()).toEqual(Object.keys(objectsMessages['zh-CN']).sort())
    for (const [key, value] of Object.entries(objectsMessages.en)) {
      expect(key).toMatch(/^(objectTypes|objects)\./)
      expect(value).not.toMatch(/[\u3400-\u9fff]/)
      expect(value.length).toBeGreaterThan(0)
    }
  })
})
