import { expect, test } from '@playwright/test'
import {
  AGENT_TOKEN,
  QA,
  createSourceRecord,
  declareSyncRun,
  errorCode,
  inspectionPayload,
  listAuditEntries,
  listSourceFreshness,
  listSourceResponsibilities,
  loginApi,
  must,
  recordSyncExplanation,
  setFreshnessPolicy,
  setSourceResponsibility,
  shiftHours,
  sourceCheckpoint,
  uniqueRef,
} from './support/api'
import { loginAs, openBusinessPage } from './support/ui'

const FIRST_WINDOW_START = '2026-12-01T00:00:00Z'
const RECORD_QUANTITY = 480

const MATRIX = {
  dataset: 'microbiological inspection results',
  masterSystem: 'LIMS',
  businessOwner: 'qa-lims-owner@example.test',
  interfaceOwner: 'lims-data-owner@example.test',
  accessScope: 'read inspection results for SITE-A',
  qualityPurpose: 'release decisions and CAPA evidence',
  retentionRequirement: 'keep 3 years after the batch shelf life',
  riskLevel: 'HIGH' as const,
}

test('数据源责任矩阵只能由人工登记，智能体不得登记', async () => {
  const qa = await loginApi(QA)

  const agent = await setSourceResponsibility('LIMS', MATRIX, AGENT_TOKEN)
  expect(agent.status).toBe(403)
  expect(errorCode(agent.body)).toBe('RESPONSIBILITY_HUMAN_ONLY')

  const missingOwner = await setSourceResponsibility(
    'LIMS',
    { ...MATRIX, businessOwner: '  ' },
    qa.token,
  )
  expect(missingOwner.status).toBe(422)
  expect(errorCode(missingOwner.body)).toBe('RESPONSIBILITY_BUSINESS_OWNER_REQUIRED')

  const registered = must(
    await setSourceResponsibility('LIMS', MATRIX, qa.token),
    200,
    'register responsibility',
  )
  expect(registered.risk_level).toBe('HIGH')
  expect(registered.business_owner).toBe('qa-lims-owner@example.test')

  const listed = must(await listSourceResponsibilities(qa.token), 200, 'list responsibilities')
  // The acceptance database is shared, so other systems may carry their own
  // matrix; this test owns LIMS.
  const lims = listed.items.filter((item) => item.source_system === 'LIMS')
  expect(lims).toHaveLength(1)
  expect(lims[0]?.dataset).toBe('microbiological inspection results')

  const audit = await listAuditEntries(qa.token)
  expect(audit.some((entry) => entry.action === 'SOURCE_RESPONSIBILITY_SET')).toBe(true)
  expect(audit.some((entry) => entry.action === 'SECURITY_RESPONSIBILITY_REJECTED')).toBe(true)
})

test('未对账的同步运行必须升级到责任矩阵里的具名责任人', async ({ page }) => {
  const qa = await loginApi(QA)
  const syncRunId = uniqueRef('SYNC-RESP')
  // A reconciled run moves the LIMS checkpoint forward, so this run continues
  // from wherever the previous one stopped.
  const windowStart = (await sourceCheckpoint(qa.token, 'LIMS')) ?? FIRST_WINDOW_START
  const windowEnd = shiftHours(windowStart, 24)

  // The tenant agrees a freshness limit for LIMS, so the row is not marked as
  // running on an unagreed default.
  must(await setFreshnessPolicy('LIMS', 86_400, qa.token), 200, 'agree freshness limit')

  await createSourceRecord({
    sourceSystem: 'LIMS',
    sourceRecordId: uniqueRef('REC-RESP'),
    occurredAt: shiftHours(windowStart, 8),
    payload: inspectionPayload('ABNORMAL', RECORD_QUANTITY),
    syncRunId,
    quantity: RECORD_QUANTITY,
  })

  const declared = must(
    await declareSyncRun({
      sourceSystem: 'LIMS',
      syncRunId,
      declaredRecordCount: 2,
      declaredQuantity: RECORD_QUANTITY * 2,
      unit: 'cfu_per_25g',
      windowStart,
      windowEnd,
    }),
    201,
    'declare sync run',
  )
  const runId = String(declared.id)

  try {
    must(await setSourceResponsibility('LIMS', MATRIX, qa.token), 200, 'register responsibility')

    const after = must(await listSourceFreshness(qa.token), 200, 'freshness after')
    const lims = after.items.find((item) => item.source_system === 'LIMS')
    const escalation = lims?.escalation as {
      business_owner: string
      interface_owner: string
      reasons: Array<{ reason: string; sync_run_id?: string }>
    }
    expect(escalation.business_owner).toBe('qa-lims-owner@example.test')
    expect(escalation.interface_owner).toBe('lims-data-owner@example.test')
    expect(escalation.reasons[0]?.reason).toBe('UNRECONCILED_RUN')
    expect(escalation.reasons[0]?.sync_run_id).toBe(syncRunId)

    await loginAs(page, QA)
    await openBusinessPage(page, '来源同步')

    const limsRow = page.locator('tbody tr').filter({ hasText: 'LIMS' }).first()
    await expect(limsRow).toContainText('高')
    await expect(limsRow).toContainText(
      '升级至 qa-lims-owner@example.test、lims-data-owner@example.test',
    )
    await expect(limsRow).toContainText('同步运行未对账')
    await expect(limsRow).not.toContainText('未约定时效')
  } finally {
    // The run must never stay unreconciled: a later spec links its own event to
    // LIMS and would inherit this blocker.
    must(
      await recordSyncExplanation(
        runId,
        {
          dimension: 'RECORD_COUNT',
          difference: 1,
          reason: 'one sample was cancelled by the lab before analysis',
          named_owner: 'lims-data-owner@example.test',
        },
        qa.token,
      ),
      201,
      'record explanation',
    )
    must(
      await recordSyncExplanation(
        runId,
        {
          dimension: 'QUANTITY',
          difference: RECORD_QUANTITY,
          reason: 'the cancelled sample carried 480 cfu_per_25g',
          named_owner: 'lims-data-owner@example.test',
        },
        qa.token,
      ),
      201,
      'record quantity explanation',
    )
  }

  await page.reload()
  await expect(page.getByRole('heading', { name: '源系统同步与证据新鲜度' })).toBeVisible()
  await expect(page.locator('tbody tr').filter({ hasText: 'LIMS' }).first()).not.toContainText(
    '升级至',
  )
})
