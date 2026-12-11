import { expect, test } from '@playwright/test'
import { spawn, type ChildProcess } from 'node:child_process'
import { createServer, type Server } from 'node:http'
import type { AddressInfo } from 'node:net'
import {
  QA,
  call,
  createEventFromSource,
  createSourceRecord,
  inspectionPayload,
  isoOffsetDays,
  listAuditEntries,
  listContainmentActions,
  loginApi,
  must,
  uniqueRef,
} from './support/api'
import { closeRecordDrawer, loginAs, openBusinessPage } from './support/ui'

/**
 * 持久化 Outbox worker：指令经源系统业务 API 写回，租约是持久化检查点，
 * 重试有界并退避，崩溃后由另一 worker 接管；投递成功不等于已隔离。
 * 源系统用一个本地 HTTP 桩代替，worker 以独立进程运行。
 */

const TENANT_A = process.env.E2E_TENANT_A ?? '11111111-1111-1111-1111-111111111111'
const WORKER_BIN = process.env.E2E_WORKER_BIN ?? ''
const WORKER_DATABASE_URL = process.env.E2E_WORKER_DATABASE_URL ?? ''

interface Received {
  method: string
  url: string
  idempotencyKey: string | undefined
  body: string
}

interface SourceStub {
  url: string
  received: Received[]
  setStatus: (status: number) => void
  close: () => Promise<void>
}

const running: ChildProcess[] = []
const servers: SourceStub[] = []

/** A source-system business API stand-in; `hang` never answers at all. */
async function startSourceStub(initialStatus: number, hang = false): Promise<SourceStub> {
  const received: Received[] = []
  let status = initialStatus
  const server: Server = createServer((request, response) => {
    const chunks: Buffer[] = []
    request.on('data', (chunk: Buffer) => chunks.push(chunk))
    request.on('end', () => {
      received.push({
        method: request.method ?? '',
        url: request.url ?? '',
        idempotencyKey: request.headers['idempotency-key'] as string | undefined,
        body: Buffer.concat(chunks).toString('utf8'),
      })
      if (hang) return
      response.writeHead(status, { 'content-type': 'application/json' })
      response.end(JSON.stringify({ accepted: status < 300 }))
    })
  })
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve))
  const port = (server.address() as AddressInfo).port
  const stub: SourceStub = {
    url: `http://127.0.0.1:${port}/api/v1/commands`,
    received,
    setStatus: (next: number) => {
      status = next
    },
    close: async () => {
      server.closeAllConnections()
      await new Promise<void>((resolve) => server.close(() => resolve()))
    },
  }
  servers.push(stub)
  return stub
}

function startWorker(
  endpointUrl: string,
  workerId: string,
  options: { leaseSeconds?: number; timeoutMs?: number; system: string },
): ChildProcess {
  if (WORKER_BIN === '') {
    throw new Error('E2E_WORKER_BIN must point at the pre-built qms-outbox-worker binary')
  }
  if (WORKER_DATABASE_URL === '') {
    throw new Error('E2E_WORKER_DATABASE_URL must be the application-role connection string')
  }
  const child = spawn(WORKER_BIN, [], {
    env: {
      ...process.env,
      QMS_DATABASE_URL: WORKER_DATABASE_URL,
      QMS_OUTBOX_TENANT_ID: TENANT_A,
      QMS_OUTBOX_ENDPOINTS: `${options.system}=${endpointUrl}`,
      QMS_OUTBOX_WORKER_ID: workerId,
      QMS_OUTBOX_POLL_MS: '200',
      QMS_OUTBOX_BATCH_SIZE: '1',
      QMS_OUTBOX_LEASE_SECONDS: String(options.leaseSeconds ?? 30),
      QMS_OUTBOX_TIMEOUT_MS: String(options.timeoutMs ?? 3000),
    },
    stdio: ['ignore', 'pipe', 'pipe'],
  })
  running.push(child)
  return child
}

async function outboxMessage(token: string, id: string): Promise<Record<string, unknown> | undefined> {
  const listed = await call<{ items: Array<Record<string, unknown>> }>('GET', '/api/v1/outbox?limit=500', {
    token,
  })
  return must(listed, 200, 'list outbox').items.find((item) => item.id === id)
}

async function issueHoldCommand(
  token: string,
  system: string,
): Promise<{ actionId: string; outboxId: string; targetRef: string }> {
  const lims = await createSourceRecord({
    sourceSystem: 'LIMS',
    sourceRecordId: uniqueRef('LIMS-WORKER'),
    occurredAt: new Date().toISOString(),
    payload: inspectionPayload('ABNORMAL', 42),
  })
  const event = await createEventFromSource({
    sourceRecordId: String(lims.id),
    title: uniqueRef('E2E 持久化 worker'),
    description: '持久化 Outbox worker 用例：确定性规则触发',
  })
  const targetRef = uniqueRef('LOT-2026')
  const created = await call('POST', '/api/v1/containment-actions', {
    token,
    body: {
      event_id: String(event.id),
      action_type: 'LOT_HOLD',
      hold_reason: 'MICROBIOLOGICAL',
      target_source_system: system,
      target_ref: targetRef,
      target_version: '1',
      authorization_basis: { kind: 'HUMAN_DECISION', reference: 'QA-DECISION-0001' },
      quantity: 100,
      unit: 'kg',
      deadline_at: isoOffsetDays(30),
      dry_run: false,
    },
  })
  const action = must(created, 201, 'hold command')
  return { actionId: String(action.id), outboxId: String(action.outbox_message_id), targetRef }
}

test.afterEach(async () => {
  for (const child of running.splice(0)) {
    child.kill()
  }
  for (const server of servers.splice(0)) {
    await server.close()
  }
})

test('worker 经源系统业务 API 写回指令，投递成功不等于已隔离', async () => {
  const qa = await loginApi(QA)
  const stub = await startSourceStub(200)
  const system = uniqueRef('E2E-WORKER-DELIVERY')
  startWorker(stub.url, 'e2e-worker-a', { system })
  const { actionId, outboxId, targetRef } = await issueHoldCommand(qa.token, system)

  await expect
    .poll(async () => (await outboxMessage(qa.token, outboxId))?.status, { timeout: 30_000 })
    .toBe('PUBLISHED')

  const message = await outboxMessage(qa.token, outboxId)
  expect(message?.attempts).toBe(1)
  expect(message?.published_at).toBeTruthy()
  expect(message?.claimed_by ?? null).toBeNull()
  expect(message?.last_error ?? null).toBeNull()

  const ours = stub.received.find((item) => item.method === 'POST' && item.body.includes(targetRef))
  expect(ours, `the command must reach the business API: ${JSON.stringify(stub.received)}`).toBeTruthy()
  expect(ours?.url).toBe('/api/v1/commands')
  expect(ours?.body).toContain('qms.containment.command_issued')
  expect(ours?.idempotencyKey, 'the source system must be able to deduplicate').toBeTruthy()
  expect(stub.received).toHaveLength(1)

  const actions = await listContainmentActions(qa.token)
  const action = actions.find((item) => String(item.id) === actionId)
  expect(action?.status, '发送成功不等于已隔离').toBe('PENDING')
  expect(action?.verified_at ?? null).toBeNull()

  const audit = await listAuditEntries(qa.token)
  const entry = audit.find(
    (item) =>
      item.action === 'OUTBOX_DELIVERY_ATTEMPT' &&
      String((item.payload as Record<string, unknown>)?.outbox_message_id) === outboxId,
  )
  expect(entry, 'worker 的每次投递都必须留痕').toBeTruthy()
  expect(entry?.actor_kind).toBe('SYSTEM')
})

test('失败有界重试至死信，死信不自动重试，人工重放后恢复投递', async () => {
  // The bound is five attempts and the backoff is real: 2 + 4 + 8 + 16 seconds.
  test.setTimeout(180_000)
  const qa = await loginApi(QA)
  const stub = await startSourceStub(503)
  const system = uniqueRef('E2E-WORKER-RETRY')
  startWorker(stub.url, 'e2e-worker-a', { system })
  const { outboxId, targetRef } = await issueHoldCommand(qa.token, system)

  await expect
    .poll(async () => (await outboxMessage(qa.token, outboxId))?.status, { timeout: 120_000 })
    .toBe('DEAD_LETTER')

  const dead = await outboxMessage(qa.token, outboxId)
  expect(dead?.attempts).toBe(5)
  expect(String(dead?.last_error ?? '')).toContain('503')
  expect(dead?.dead_lettered_at).toBeTruthy()

  const ours = () => stub.received.filter((item) => item.body.includes(targetRef)).length
  expect(ours(), '重试次数必须正好等于上限').toBe(5)

  // A dead letter is never retried automatically, not even after the backoff.
  await new Promise((resolve) => setTimeout(resolve, 4_000))
  expect(ours(), '死信不得被自动重试').toBe(5)

  stub.setStatus(200)
  const replayed = await call('POST', `/api/v1/outbox/${outboxId}/replay`, {
    token: qa.token,
    body: { reason: '源系统恢复，人工重放', dry_run: false },
  })
  expect(must(replayed, 200, 'replay').status).toBe('PENDING')

  await expect
    .poll(async () => (await outboxMessage(qa.token, outboxId))?.status, { timeout: 30_000 })
    .toBe('PUBLISHED')
  const delivered = await outboxMessage(qa.token, outboxId)
  expect(delivered?.attempts).toBe(1)
  expect(stub.received).toHaveLength(6)
  expect(stub.received.every((item) => item.body.includes(targetRef))).toBe(true)
})

test('worker 崩溃后租约过期，另一 worker 接管且不重复投递', async () => {
  const qa = await loginApi(QA)
  const system = uniqueRef('E2E-WORKER-TAKEOVER')
  const hanging = await startSourceStub(200, true)
  const crashed = startWorker(hanging.url, 'e2e-worker-crashed', {
    leaseSeconds: 2,
    timeoutMs: 60_000,
    system,
  })
  const { outboxId, targetRef } = await issueHoldCommand(qa.token, system)

  await expect
    .poll(async () => (await outboxMessage(qa.token, outboxId))?.claimed_by, { timeout: 30_000 })
    .toBe('e2e-worker-crashed')

  // The process dies while it is blocked on the source system.
  crashed.kill()
  const index = running.indexOf(crashed)
  if (index >= 0) running.splice(index, 1)

  const stranded = await outboxMessage(qa.token, outboxId)
  expect(stranded?.status, '崩溃不得丢失指令').toBe('PENDING')
  expect(stranded?.attempts).toBe(0)

  await expect
    .poll(
      async () => {
        const message = await outboxMessage(qa.token, outboxId)
        const expires = message?.claim_expires_at
        return typeof expires === 'string' ? new Date(expires).getTime() <= Date.now() : false
      },
      { timeout: 15_000 },
    )
    .toBe(true)

  const healthy = await startSourceStub(200)
  startWorker(healthy.url, 'e2e-worker-takeover', { system })

  await expect
    .poll(async () => (await outboxMessage(qa.token, outboxId))?.status, { timeout: 30_000 })
    .toBe('PUBLISHED')

  const delivered = await outboxMessage(qa.token, outboxId)
  expect(delivered?.attempts, '崩溃的那次尝试没有留下结果').toBe(1)
  const ours = healthy.received.filter((item) => item.body.includes(targetRef))
  expect(ours.length, '接管后只投递一次').toBe(1)
  expect(delivered?.claimed_by ?? null).toBeNull()
})

test('人工在界面上带原因重放死信：预算恢复且重放留痕', async ({ page }) => {
  const qa = await loginApi(QA)
  const system = uniqueRef('E2E-WORKER-UI-REPLAY')
  const { outboxId, targetRef } = await issueHoldCommand(qa.token, system)

  // The connector records the failures; the replay itself is a human decision.
  for (let attempt = 1; attempt <= 5; attempt += 1) {
    const recorded = await call('POST', `/api/v1/outbox/${outboxId}/delivery-attempt`, {
      token: qa.token,
      body: { outcome: 'FAILED', detail: '源系统连接超时', dry_run: false },
    })
    must(recorded, 200, 'delivery attempt')
  }
  expect((await outboxMessage(qa.token, outboxId))?.status).toBe('DEAD_LETTER')

  await loginAs(page)
  await openBusinessPage(page, '指令投递')
  const section = page.locator('.outbox-section')
  await expect(section.locator('dialog[open]')).toHaveCount(0)
  await expect(section.getByLabel('重放原因')).toHaveCount(0)
  await section.locator('.outbox-list').getByRole('button', { name: `${system} · ${targetRef}`, exact: true }).click()
  const outbox = section.locator('dialog.record-drawer[open]')
  await expect(outbox).toHaveCount(1)
  await expect(outbox.getByText('尝试 5 / 5')).toBeVisible()

  // An empty reason is refused in the UI, so the budget is never reset silently.
  await outbox.getByRole('button', { name: '人工重放' }).click()
  await expect(outbox.getByRole('alert')).toContainText('重放必须填写原因')
  expect((await outboxMessage(qa.token, outboxId))?.status).toBe('DEAD_LETTER')

  const beforeReplay = await outboxMessage(qa.token, outboxId)
  expect(typeof beforeReplay?.created_at).toBe('string')
  const draftKey = `qms.draft.v1:${qa.tenantId}:${qa.actorId}:outbox:${outboxId}:${beforeReplay?.created_at}:replay`
  await outbox.getByLabel('重放原因').fill('源系统恢复，人工重放')
  await outbox.getByRole('button', { name: '保存草稿', exact: true }).click()
  await expect.poll(() => page.evaluate((key) => JSON.parse(localStorage.getItem(key) ?? 'null'), draftKey))
    .toEqual({ value: { reason: '源系统恢复，人工重放' } })
  await closeRecordDrawer(outbox)
  await page.reload()
  await expect(section.getByLabel('重放原因')).toHaveCount(0)
  await section.locator('.outbox-list').getByRole('button', { name: `${system} · ${targetRef}`, exact: true }).click()
  await expect(outbox.getByLabel('重放原因')).toHaveValue('源系统恢复，人工重放')
  await outbox.getByRole('button', { name: '人工重放' }).click()
  await expect(outbox.getByText('已重放：待发送 · 尝试 0 / 5')).toBeVisible()
  await expect.poll(() => page.evaluate((key) => localStorage.getItem(key), draftKey)).toBeNull()

  const replayed = await outboxMessage(qa.token, outboxId)
  expect(replayed?.status).toBe('PENDING')
  expect(replayed?.attempts).toBe(0)
  expect(replayed?.dead_lettered_at ?? null).toBeNull()

  const audit = await listAuditEntries(qa.token)
  const entry = audit.find(
    (item) =>
      item.action === 'OUTBOX_REPLAYED' &&
      String((item.payload as Record<string, unknown>)?.outbox_message_id) === outboxId,
  )
  expect(entry, '人工重放必须留痕').toBeTruthy()
  expect((entry?.payload as Record<string, unknown>)?.reason).toBe('源系统恢复，人工重放')
  expect(entry?.actor_kind).toBe('HUMAN')

  const delivered = await call('POST', `/api/v1/outbox/${outboxId}/delivery-attempt`, {
    token: qa.token,
    body: { outcome: 'DELIVERED', dry_run: false },
  })
  const published = must(delivered, 200, 'deliver the replayed command')
  expect(published.status).toBe('PUBLISHED')
  expect(published.attempts).toBe(1)
  await page.reload()
  await expect(section.locator('dialog[open]')).toHaveCount(0)
  await expect(section.locator('.outbox-list').getByRole('button', { name: `${system} · ${targetRef}`, exact: true })).toHaveCount(0)
})
