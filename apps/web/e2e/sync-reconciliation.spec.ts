import { expect, test } from '@playwright/test'
import {
  AGENT_TOKEN,
  DIRECTOR,
  QA,
  call,
  createEventFromSource,
  createSourceRecord,
  declareSyncRun,
  errorCode,
  getEvent,
  getSyncRun,
  inspectionPayload,
  listAuditEntries,
  listSourceFreshness,
  loginApi,
  must,
  recordSyncExplanation,
  setFreshnessPolicy,
  shiftHours,
  sourceCheckpoint,
  uniqueRef,
} from './support/api'
import { loginAs, openBusinessPage } from './support/ui'

const FIRST_WINDOW_START = '2026-12-01T00:00:00Z'
const RECORD_QUANTITY = 480

function blockerCodes(event: Record<string, unknown>): string[] {
  const assessment = event.closure_assessment as { blockers: Array<{ code: string }> }
  return assessment.blockers.map((blocker) => blocker.code)
}

test('同步运行对账：差异必须由具名负责人逐项解释，智能体不得解释', async () => {
  const qa = await loginApi(QA)
  const syncRunId = uniqueRef('SYNC-E2E')
  const windowStart = (await sourceCheckpoint(qa.token, 'LIMS')) ?? FIRST_WINDOW_START
  const windowEnd = shiftHours(windowStart, 24)

  await createSourceRecord({
    sourceSystem: 'LIMS',
    sourceRecordId: uniqueRef('REC-SYNC'),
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
  const reconciliation = declared.reconciliation as Record<string, unknown>
  expect(reconciliation.status).toBe('DIFFERENCE_UNEXPLAINED')
  expect(reconciliation.difference).toBe(1)
  expect(reconciliation.quantity_difference).toBe(RECORD_QUANTITY)
  expect(reconciliation.reconciled).toBe(false)
  const runId = String(declared.id)

  const agent = await recordSyncExplanation(
    runId,
    {
      dimension: 'RECORD_COUNT',
      difference: 1,
      reason: 'the agent thinks this is fine',
      named_owner: 'nobody@example.test',
    },
    AGENT_TOKEN,
  )
  expect(agent.status).toBe(403)
  expect(errorCode(agent.body)).toBe('SYNC_EXPLANATION_HUMAN_ONLY')

  const anonymous = await recordSyncExplanation(
    runId,
    {
      dimension: 'RECORD_COUNT',
      difference: 1,
      reason: 'one sample was cancelled by the lab',
      named_owner: '',
    },
    qa.token,
  )
  expect(anonymous.status).toBe(422)
  expect(errorCode(anonymous.body)).toBe('SYNC_EXPLANATION_OWNER_REQUIRED')

  const recordExplained = must(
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
  // The business quantity of the missing sample is a difference of its own.
  expect((recordExplained.reconciliation as Record<string, unknown>).status).toBe(
    'DIFFERENCE_UNEXPLAINED',
  )

  const explained = must(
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
  const afterExplanation = explained.reconciliation as Record<string, unknown>
  expect(afterExplanation.status).toBe('EXPLAINED')
  expect(afterExplanation.reconciled).toBe(true)

  const detail = must(await getSyncRun(qa.token, runId), 200, 'sync run detail')
  const explanations = detail.explanations as Array<Record<string, unknown>>
  expect(explanations).toHaveLength(2)
  expect(explanations[0]?.dimension).toBe('RECORD_COUNT')
  expect(explanations[1]?.dimension).toBe('QUANTITY')
  expect(explanations[0]?.named_owner).toBe('lims-data-owner@example.test')

  const audit = await listAuditEntries(qa.token)
  expect(audit.some((entry) => entry.action === 'SYNC_RUN_DECLARED')).toBe(true)
  expect(audit.some((entry) => entry.action === 'SYNC_EXPLANATION_RECORDED')).toBe(true)
  expect(audit.some((entry) => entry.action === 'SECURITY_SYNC_EXPLANATION_REJECTED')).toBe(true)
})

test('断流监测与关闭阻断：未对账的运行与沉默的源系统都阻断签署关闭', async () => {
  const qa = await loginApi(QA)
  const director = await loginApi(DIRECTOR)
  const syncRunId = uniqueRef('SYNC-E2E-BLOCK')
  const windowStart = (await sourceCheckpoint(qa.token, 'LIMS')) ?? FIRST_WINDOW_START
  const windowEnd = shiftHours(windowStart, 24)

  const record = await createSourceRecord({
    sourceSystem: 'LIMS',
    sourceRecordId: uniqueRef('REC-SYNC-BLOCK'),
    occurredAt: shiftHours(windowStart, 8),
    payload: inspectionPayload('ABNORMAL', RECORD_QUANTITY),
    syncRunId,
    quantity: RECORD_QUANTITY,
  })
  const event = await createEventFromSource({
    sourceRecordId: String(record.id),
    title: 'abnormal inspection result',
    description: 'gate 1 evidence',
  })
  const eventId = String(event.id)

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

  expect(blockerCodes(await getEvent(qa.token, eventId))).toContain('SOURCE_SYNC_UNRECONCILED')

  const refused = await call('POST', `/api/v1/events/${eventId}/esign`, {
    token: director.token,
    body: {
      password: DIRECTOR.password,
      signing_meaning: 'CLOSE',
      to_state: 'CLOSED',
      dry_run: false,
    },
  })
  expect(refused.status).toBe(409)
  expect(errorCode(refused.body)).toBe('CLOSURE_BLOCKED')
  const refusedBlockers = (refused.body as { details: { blockers: Array<{ code: string }> } }).details
    .blockers
  expect(refusedBlockers.map((blocker) => blocker.code)).toContain('SOURCE_SYNC_UNRECONCILED')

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
  // The missing sample also carries business quantity that has to be explained.
  expect(blockerCodes(await getEvent(qa.token, eventId))).toContain('SOURCE_SYNC_UNRECONCILED')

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
  expect(blockerCodes(await getEvent(qa.token, eventId))).not.toContain('SOURCE_SYNC_UNRECONCILED')

  const agentPolicy = await setFreshnessPolicy('LIMS', 1, AGENT_TOKEN)
  expect(agentPolicy.status).toBe(403)
  expect(errorCode(agentPolicy.body)).toBe('FRESHNESS_POLICY_HUMAN_ONLY')

  try {
    must(await setFreshnessPolicy('LIMS', 1, qa.token), 200, 'set freshness policy')

    // The feed stops delivering: the newest record ages past the agreed limit.
    await new Promise((resolve) => setTimeout(resolve, 2000))

    const freshness = must(await listSourceFreshness(qa.token), 200, 'list source freshness')
    const lims = freshness.items.find((item) => item.source_system === 'LIMS')
    expect(lims).toBeDefined()
    expect(lims?.status).toBe('STALE')
    expect(Number(lims?.age_seconds)).toBeGreaterThan(1)

    expect(blockerCodes(await getEvent(qa.token, eventId))).toContain('SOURCE_EVIDENCE_STALE')
  } finally {
    await setFreshnessPolicy('LIMS', 86_400, qa.token)
  }
})

test('工作台展示每个源系统的最后成功同步时间与未对账运行', async ({ page }) => {
  const qa = await loginApi(QA)
  const syncRunId = uniqueRef('SYNC-E2E-UI')
  const windowStart = (await sourceCheckpoint(qa.token, 'LIMS')) ?? FIRST_WINDOW_START
  const windowEnd = shiftHours(windowStart, 24)

  await createSourceRecord({
    sourceSystem: 'LIMS',
    sourceRecordId: uniqueRef('REC-SYNC-UI'),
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
    await loginAs(page, QA)
    await openBusinessPage(page, '来源同步')

    await expect(page.getByRole('heading', { name: '源系统同步与证据新鲜度' })).toBeVisible()
    // The cell joins every unreconciled run, so match on the run id itself.
    await expect(page.getByRole('cell', { name: syncRunId })).toBeVisible()
    const limsRow = page.locator('tbody tr').filter({ hasText: 'LIMS' }).first()
    // The timestamp is localized; it must still show a complete date and time.
    await expect(limsRow.getByRole('cell').nth(2)).toHaveText(/\d{4}年\d{1,2}月\d{1,2}日.*\d{2}:\d{2}:\d{2}/)
  } finally {
    // A run left unreconciled here would block a later spec that closes an event
    // on the same source system.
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
  await expect(page.getByRole('cell', { name: syncRunId })).toHaveCount(0)
})

test('历史导入与检查点：导入快照边界成为检查点，跨导入窗口的增量既不漏记也不重复计数', async () => {
  const qa = await loginApi(QA)
  // The checkpoint is per source system and both projects share one database,
  // so each project imports into a system of its own.
  const system = test.info().project.name === 'mobile' ? 'WMS' : 'MES'
  const importRunId = uniqueRef('IMPORT-E2E')
  const incrementalRunId = uniqueRef('INC-E2E')
  // Earlier specs may already have moved this system's checkpoint, so the
  // import continues from wherever it stands instead of assuming a clean
  // database; a window that starts after the checkpoint would leave a gap.
  const windowStart = (await sourceCheckpoint(qa.token, system)) ?? '2026-11-01T00:00:00Z'
  const windowEnd = shiftHours(windowStart, 24 * 30)
  const boundary = shiftHours(windowStart, 24 * 14)

  await createSourceRecord({
    sourceSystem: system,
    sourceRecordId: uniqueRef('REC-IMPORT'),
    occurredAt: shiftHours(windowStart, 8),
    payload: inspectionPayload('ABNORMAL', RECORD_QUANTITY),
    syncRunId: importRunId,
    quantity: RECORD_QUANTITY,
  })

  // An import that does not say where its snapshot ends cannot be reconciled.
  const withoutBoundary = await declareSyncRun({
    sourceSystem: system,
    syncRunId: importRunId,
    declaredRecordCount: 1,
    declaredQuantity: RECORD_QUANTITY,
    unit: 'cfu_per_25g',
    windowStart,
    windowEnd,
    runKind: 'HISTORICAL_IMPORT',
  })
  expect(withoutBoundary.status).toBe(422)
  expect(errorCode(withoutBoundary.body)).toBe('SYNC_IMPORT_BOUNDARY_REQUIRED')

  const imported = must(
    await declareSyncRun({
      sourceSystem: system,
      syncRunId: importRunId,
      declaredRecordCount: 1,
      declaredQuantity: RECORD_QUANTITY,
      unit: 'cfu_per_25g',
      windowStart,
      windowEnd,
      runKind: 'HISTORICAL_IMPORT',
      snapshotBoundary: boundary,
    }),
    201,
    'declare historical import',
  )
  expect(imported.run_kind).toBe('HISTORICAL_IMPORT')
  expect((imported.reconciliation as Record<string, unknown>).status).toBe('MATCHED')

  const freshness = must(await listSourceFreshness(qa.token), 200, 'list source freshness')
  const imported_system = freshness.items.find((item) => item.source_system === system)
  const checkpoint = imported_system?.checkpoint as Record<string, unknown>
  expect(checkpoint.covered_through).toBe(boundary)
  expect(checkpoint.last_sync_run_id).toBe(importRunId)

  // The incremental run starts before the boundary and delivers one record in
  // the covered range and one after it.
  await createSourceRecord({
    sourceSystem: system,
    sourceRecordId: uniqueRef('REC-COVERED'),
    occurredAt: shiftHours(windowStart, 24 * 9 + 8),
    payload: inspectionPayload('ABNORMAL', RECORD_QUANTITY),
    syncRunId: incrementalRunId,
    quantity: RECORD_QUANTITY,
  })
  await createSourceRecord({
    sourceSystem: system,
    sourceRecordId: uniqueRef('REC-NEW'),
    occurredAt: shiftHours(windowStart, 24 * 19 + 8),
    payload: inspectionPayload('ABNORMAL', RECORD_QUANTITY),
    syncRunId: incrementalRunId,
    quantity: RECORD_QUANTITY,
  })

  const crossing = must(
    await declareSyncRun({
      sourceSystem: system,
      syncRunId: incrementalRunId,
      declaredRecordCount: 2,
      declaredQuantity: RECORD_QUANTITY * 2,
      unit: 'cfu_per_25g',
      windowStart,
      windowEnd,
    }),
    201,
    'declare crossing run',
  )
  expect(crossing.covered_through).toBe(boundary)
  const reconciliation = crossing.reconciliation as Record<string, unknown>
  expect(reconciliation.effective_window_start).toBe(boundary)
  // The covered record is reported, never counted a second time.
  expect(reconciliation.ingested_record_count).toBe(1)
  expect(reconciliation.already_covered_records).toBe(1)
  expect(reconciliation.status).toBe('DIFFERENCE_UNEXPLAINED')
  const runId = String(crossing.id)

  must(
    await recordSyncExplanation(
      runId,
      {
        dimension: 'RECORD_COUNT',
        difference: 1,
        reason: 'the record belongs to the imported snapshot',
        named_owner: 'mes-data-owner@example.test',
      },
      qa.token,
    ),
    201,
    'record explanation',
  )
  const explained = must(
    await recordSyncExplanation(
      runId,
      {
        dimension: 'QUANTITY',
        difference: RECORD_QUANTITY,
        reason: 'the covered record carried 480 cfu_per_25g',
        named_owner: 'mes-data-owner@example.test',
      },
      qa.token,
    ),
    201,
    'record quantity explanation',
  )
  expect((explained.reconciliation as Record<string, unknown>).status).toBe('EXPLAINED')

  const advanced = must(await listSourceFreshness(qa.token), 200, 'list source freshness')
  const advancedCheckpoint = advanced.items.find((item) => item.source_system === system)
    ?.checkpoint as Record<string, unknown>
  expect(advancedCheckpoint.covered_through).toBe(windowEnd)
  expect(advancedCheckpoint.last_sync_run_id).toBe(incrementalRunId)

  // A run that starts after the checkpoint would leave a gap and is refused.
  const gap = await declareSyncRun({
    sourceSystem: system,
    syncRunId: uniqueRef('INC-GAP-E2E'),
    declaredRecordCount: 1,
    declaredQuantity: RECORD_QUANTITY,
    unit: 'cfu_per_25g',
    windowStart: shiftHours(windowEnd, 24),
    windowEnd: shiftHours(windowEnd, 48),
  })
  expect(gap.status).toBe(422)
  expect(errorCode(gap.body)).toBe('SYNC_RUN_WINDOW_GAP')
})
