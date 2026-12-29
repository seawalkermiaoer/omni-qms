import { expect, test, type Page } from '@playwright/test'
import {
  AGENT_TOKEN,
  QA,
  SOURCE_B_TOKEN,
  call,
  createObjectRecord,
  errorCode,
  getObjectRecord,
  listAuditEntries,
  loginApi,
  must,
  transitionObjectRecord,
  uniqueRef,
} from './support/api'
import { addRecord, closeRecordDrawer, loginAs, openBusinessPage } from './support/ui'

/**
 * Object workflow acceptance: the registry-driven base objects.
 *
 * Human decisions go through the browser; source-system master data and agent
 * identities are service tokens and therefore only ever driven through the API.
 */

function objects(page: Page) {
  return page.locator('section.objects-section')
}

const objectLabels = {
  ChangeControl: '变更控制',
  RiskItem: '风险管理',
  TrainingRecord: '培训记录',
} as const

type WorkflowType = keyof typeof objectLabels

async function openType(page: Page, name: WorkflowType): Promise<void> {
  await openBusinessPage(page, objectLabels[name])
  await expect(page).toHaveURL(new RegExp(`#/objects/${name}$`))
  await expect(objects(page).getByRole('heading', { name: objectLabels[name], exact: true })).toBeVisible()
  await expect(objects(page).getByRole('navigation', { name: '对象类型' })).toHaveCount(0)
}

async function openRecord(page: Page, objectType: WorkflowType, label: string): Promise<void> {
  await objects(page)
    .getByRole('navigation', { name: `${objectLabels[objectType]}列表` })
    .getByRole('button', { name: label, exact: true })
    .click()
}

async function findRecordByTitle(
  token: string,
  objectType: string,
  title: string,
): Promise<string> {
  const result = await call<{ items: Array<Record<string, unknown>> }>(
    'GET',
    `/api/v1/objects/${objectType}/records?limit=200`,
    { token },
  )
  const body = must(result, 200, `list ${objectType} records`)
  const found = body.items.find((item) => (item.payload as { title?: string }).title === title)
  if (found === undefined) throw new Error(`${objectType} "${title}" was never created`)
  return String(found.id)
}

test('变更控制：培训守卫拦截发布，合格后以 RELEASE 签署生效', async ({ page }) => {
  const title = uniqueRef('E2E 变更控制')
  const employeeRef = uniqueRef('EMP')
  const qa = await loginApi(QA)

  // 培训主账属于 LMS，浏览器里没有来源系统令牌，只能由来源系统写入。
  const training = await createObjectRecord(SOURCE_B_TOKEN, 'TrainingRecord', {
    employee_ref: employeeRef,
    course_ref: 'COURSE-RETORT',
    source_system: 'LMS',
    source_record_ref: uniqueRef('LMS'),
  })
  expect(training.status).toBe('ASSIGNED')

  await loginAs(page)
  await openType(page, 'ChangeControl')
  await expect(objects(page).locator('.object-create, .object-record-detail')).toHaveCount(0)
  await addRecord(objects(page))
  await objects(page).getByLabel('标题', { exact: true }).fill(title)
  await objects(page).getByLabel('变更类型', { exact: true }).fill('PROCESS')
  await objects(page).getByRole('button', { name: '创建记录' }).click()
  await expect(objects(page).locator('dialog.record-drawer[open]')).toHaveCount(0)

  await openRecord(page, 'ChangeControl', title)
  await expect(objects(page).getByText(/^状态 草稿 · 版本 1$/)).toBeVisible()
  await expect(objects(page).locator('.object-record-payload')).toContainText(title)

  // 关联受影响的岗位培训记录（选项的值仍是 API 机器标识）
  await objects(page).getByLabel('关联对象类型').selectOption('TrainingRecord')
  await objects(page).getByLabel('关联记录').selectOption(String(training.id))
  await objects(page).getByRole('button', { name: '添加关联' }).click()
  await expect(objects(page).getByRole('list', { name: '已关联记录' })).toContainText(
    new RegExp(`培训记录\\s*·\\s*${training.id}`),
  )

  await objects(page).getByLabel('变更原因').fill('ready for review')
  await objects(page).getByRole('button', { name: '流转到评审中', exact: true }).click()
  await expect(objects(page).getByText(/^状态 评审中 · 版本 3$/)).toBeVisible()

  // 高风险决定必须由人工以对应含义签署
  await objects(page).getByRole('button', { name: '签署并流转到已批准', exact: true }).click()
  await objects(page).getByLabel('签名密码').fill(QA.password)
  await objects(page).getByRole('button', { name: '确认签署' }).click()
  await expect(objects(page).getByText(/^状态 已批准 · 版本 4$/)).toBeVisible()
  await expect(objects(page).getByRole('list', { name: '签名记录' })).toContainText('批准')

  // 培训未完成时，发布签署被业务守卫拒绝，记录保持原状
  await objects(page).getByRole('button', { name: '签署并流转到有效', exact: true }).click()
  await objects(page).getByLabel('签名密码').fill(QA.password)
  await objects(page).getByRole('button', { name: '确认签署' }).click()
  await expect(objects(page).locator('dialog[open]').getByRole('alert')).toContainText('TRAINING_INCOMPLETE')
  await expect(objects(page).getByText(/^状态 已批准 · 版本 4$/)).toBeVisible()

  // 来源系统完成培训：没有考核证据同样被拒
  const started = await transitionObjectRecord(SOURCE_B_TOKEN, 'TrainingRecord', String(training.id), {
    to_state: 'IN_PROGRESS',
    reason: 'course started',
  })
  expect(started.status).toBe(200)

  const withoutEvidence = await transitionObjectRecord(
    SOURCE_B_TOKEN,
    'TrainingRecord',
    String(training.id),
    { to_state: 'QUALIFIED', reason: 'exam passed' },
  )
  expect(withoutEvidence.status).toBe(409)
  expect(errorCode(withoutEvidence.body)).toBe('TRAINING_ASSESSMENT_REQUIRED')

  const qualified = await transitionObjectRecord(
    SOURCE_B_TOKEN,
    'TrainingRecord',
    String(training.id),
    {
      to_state: 'QUALIFIED',
      reason: 'exam passed',
      payload_patch: { assessment_ref: uniqueRef('LMS-EXAM') },
    },
  )
  expect(qualified.status).toBe(200)

  // 培训合格后，同一个发布签署通过
  await objects(page).getByRole('button', { name: '签署并流转到有效', exact: true }).click()
  await objects(page).getByLabel('签名密码').fill(QA.password)
  await objects(page).getByRole('button', { name: '确认签署' }).click()
  await expect(objects(page).getByText(/^状态 有效 · 版本 5$/)).toBeVisible()
  await expect(objects(page).locator('dialog[open]').getByRole('alert')).toHaveCount(0)

  const signatures = objects(page).getByRole('list', { name: '签名记录' })
  await expect(signatures).toContainText('批准')
  await expect(signatures).toContainText('放行')

  // 服务端状态与审计轨迹必须与界面一致
  const changeId = await findRecordByTitle(qa.token, 'ChangeControl', title)
  const record = await getObjectRecord(qa.token, 'ChangeControl', changeId)
  expect(record.status).toBe('EFFECTIVE')

  const audit = await listAuditEntries(qa.token)
  const signed = audit.filter(
    (entry) => entry.action === 'OBJECT_RECORD_SIGNED' && entry.object_id === changeId,
  )
  expect(signed.length).toBe(2)

  // The locale control is outside the native modal; close then reopen the same record.
  await closeRecordDrawer(objects(page).locator('dialog.record-drawer[open]'))
  await page.getByRole('combobox', { name: '语言', exact: true }).selectOption('en')
  await expect(page.locator('html')).toHaveAttribute('lang', 'en')
  const englishRecord = objects(page).getByRole('navigation', { name: 'Record list: Change control', exact: true })
    .getByRole('button', { name: title, exact: true })
  await expect(englishRecord).toBeVisible()
  await englishRecord.click()
  await expect(objects(page).locator('dialog.record-drawer[open]').getByRole('heading', { name: title, exact: true })).toBeVisible()
  await expect(objects(page).locator('.object-record-payload')).toContainText(title)
  await expect(objects(page).locator('.object-record-payload')).toContainText('"change_type": "PROCESS"')
  await expect(objects(page).getByText('Status Effective · Version 5', { exact: true })).toBeVisible()
  await expect(objects(page).getByRole('list', { name: 'Signatures', exact: true })).toContainText('Approval')
  await expect(objects(page).getByRole('list', { name: 'Signatures', exact: true })).toContainText('Release')
  await expect(objects(page).getByRole('list', { name: 'Linked records', exact: true }))
    .toContainText(new RegExp(`Training records\\s*·\\s*${training.id}`))
})

test('风险接受：没有理由被拒，补齐理由后以 APPROVAL 签署接受', async ({ page }) => {
  const title = uniqueRef('E2E 风险')

  await loginAs(page)
  await openType(page, 'RiskItem')
  await addRecord(objects(page))
  await objects(page).getByLabel('标题', { exact: true }).fill(title)
  await objects(page).getByLabel('类别', { exact: true }).fill('PROCESS')
  await objects(page).getByLabel('严重程度', { exact: true }).fill('MAJOR')
  await objects(page).getByRole('button', { name: '创建记录' }).click()
  await expect(objects(page).locator('dialog.record-drawer[open]')).toHaveCount(0)

  await openRecord(page, 'RiskItem', title)
  await expect(objects(page).getByText(/^状态 已识别 · 版本 1$/)).toBeVisible()

  await objects(page).getByLabel('变更原因').fill('assessed')
  await objects(page).getByRole('button', { name: '流转到已评估', exact: true }).click()
  await expect(objects(page).getByText(/^状态 已评估 · 版本 2$/)).toBeVisible()

  await objects(page).getByRole('button', { name: '签署并流转到已接受', exact: true }).click()
  await objects(page).getByLabel('签名密码').fill(QA.password)
  await objects(page).getByRole('button', { name: '确认签署' }).click()
  await expect(objects(page).locator('dialog[open]').getByRole('alert')).toContainText('RISK_ACCEPTANCE_REASON_REQUIRED')
  await expect(objects(page).getByText(/^状态 已评估 · 版本 2$/)).toBeVisible()

  await objects(page).getByRole('button', { name: '高级 JSON 编辑', exact: true }).click()
  await objects(page)
    .getByLabel('附加字段 JSON')
    .fill(JSON.stringify({ acceptance_reason: 'residual risk accepted by the QA manager' }))
  await objects(page).getByRole('button', { name: '确认签署' }).click()

  await expect(objects(page).getByText(/^状态 已接受 · 版本 3$/)).toBeVisible()
  await expect(objects(page).getByRole('list', { name: '签名记录' })).toContainText('批准')
})

test('来源系统主账不允许人工新建，智能体不能写对象记录', async ({ page }) => {
  const qa = await loginApi(QA)

  await loginAs(page)
  await openType(page, 'TrainingRecord')
  await expect(objects(page).getByText(/来源系统主账：只能由来源系统写入/)).toBeVisible()
  await expect(objects(page).getByRole('button', { name: /^(新增记录|创建记录)$/ })).toHaveCount(0)
  await expect(objects(page).locator('dialog, .object-create')).toHaveCount(0)

  const human = await call('POST', '/api/v1/objects/TrainingRecord/records', {
    token: qa.token,
    body: {
      employee_ref: uniqueRef('EMP'),
      course_ref: 'COURSE-RETORT',
      source_system: 'LMS',
      source_record_ref: uniqueRef('LMS'),
      dry_run: false,
    },
  })
  expect(human.status).toBe(403)
  expect(errorCode(human.body)).toBe('HUMAN_NOT_PERMITTED')

  const agent = await call('POST', '/api/v1/objects/ChangeControl/records', {
    token: AGENT_TOKEN,
    body: { title: uniqueRef('agent'), change_type: 'PROCESS', dry_run: false },
  })
  expect(agent.status).toBe(403)
  expect(errorCode(agent.body)).toBe('AGENT_NOT_PERMITTED')
})
