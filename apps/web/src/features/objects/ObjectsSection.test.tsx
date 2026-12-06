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

describe('对象工作台', () => {
  it('按契约展示对象类型，来源系统主账不允许人工新建', async () => {
    const api = fakeApi()
    renderSection(api)

    const types = await screen.findByRole('navigation', { name: '对象类型' })
    expect(await within(types).findByRole('button', { name: '变更控制' })).toBeInTheDocument()

    expect(await screen.findByLabelText('标题')).toBeInTheDocument()
    expect(screen.getByLabelText('变更类型')).toBeInTheDocument()

    await userEvent.click(within(types).getByRole('button', { name: '培训记录' }))

    expect(await screen.findByText(/来源系统主账：只能由来源系统写入/)).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: '创建记录' })).not.toBeInTheDocument()
  })

  it('用契约的必填字段创建记录', async () => {
    const api = fakeApi()
    renderSection(api)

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

    const history = await screen.findByRole('list', { name: '修订历史' })
    expect(within(history).getAllByRole('listitem')).toHaveLength(2)
    expect(within(history).getByText('ready for review')).toBeInTheDocument()

    const signatures = screen.getByRole('list', { name: '签名记录' })
    expect(within(signatures).getByText('批准')).toBeInTheDocument()
  })

  it('绑定第二个契约时只查询指定类型，不展示内部类型选择器', async () => {
    const api = fakeApi()
    renderSection(api, { objectType: 'TrainingRecord' })

    expect(await screen.findByRole('heading', { name: 'EMP-100' })).toBeInTheDocument()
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
    expect(await screen.findByRole('heading', { name: 'EMP-100' })).toBeInTheDocument()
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
    expect(await screen.findByRole('heading', { name: 'EMP-100' })).toBeInTheDocument()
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
    expect(await screen.findByText('正在加载记录详情…')).toBeInTheDocument()
    await act(async () => resolveDetail(changeRecord))
    expect(await screen.findByRole('heading', { name: 'Retort cycle change' })).toBeInTheDocument()
    expect(api.getRecord).toHaveBeenCalledWith('ChangeControl', 'cc-1')
  })

  it.each(['list', 'detail'] as const)('%s 请求失败时展示错误而不是空列表', async (request) => {
    const fail = vi.fn(async () => { throw new TypeError('Failed to fetch') })
    const api = fakeApi(request === 'list' ? { listRecords: fail } : { getRecord: fail })
    renderSection(api, { objectType: 'ChangeControl' })

    expect(await screen.findByRole('alert')).toHaveTextContent(
      request === 'list' ? '记录列表加载失败' : '记录详情加载失败',
    )
    expect(screen.queryByText('暂无记录')).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: '签署并流转到已批准' })).not.toBeInTheDocument()
  })

  it('记录列表为空时不查询详情', async () => {
    const api = fakeApi({ listRecords: vi.fn(async () => []) })
    renderSection(api, { objectType: 'ChangeControl' })
    expect(await screen.findByText('暂无记录')).toBeInTheDocument()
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
    await userEvent.type(await screen.findByLabelText('标题'), '原始标题 / title')
    await userEvent.type(screen.getByLabelText('变更类型'), 'PROCESS')
    expect(screen.queryByText(/Registered only/)).not.toBeInTheDocument()
    expect(screen.getByText(objectsMessages['zh-CN']['objects.description.ChangeControl'])).toBeInTheDocument()

    await act(async () => { await i18n.changeLanguage('en') })
    expect(screen.getByLabelText('Title')).toHaveValue('原始标题 / title')
    expect(screen.getByLabelText('Change type')).toHaveValue('PROCESS')
    expect(screen.getByText(objectsMessages.en['objects.description.ChangeControl'])).toBeInTheDocument()
    expect(screen.getByText('Status Under review · Version 2')).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: 'Create record' }))
    await waitFor(() => expect(api.createRecord).toHaveBeenCalledWith({
      objectType: 'ChangeControl',
      payload: { title: '原始标题 / title', change_type: 'PROCESS' },
    }))
  })

  it('英文签署界面保留状态、签署含义、JSON 和原因的原始请求值', async () => {
    const api = fakeApi()
    const user = userEvent.setup()
    const { container } = renderSection(api, { objectType: 'ChangeControl' })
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
    await userEvent.click(await screen.findByRole('button', { name: '创建记录' }))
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
    expect(await screen.findByLabelText('custom_field')).toBeInTheDocument()
    expect(screen.getByRole('heading', { name: 'FutureContract' })).toBeInTheDocument()
    expect(screen.getByText(objectsMessages['zh-CN']['objects.description.default'])).toBeInTheDocument()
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
