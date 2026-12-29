import { expect, test } from '@playwright/test'
import {
  DIRECTOR,
  QA,
  SOURCE_B_TOKEN,
  call,
  createEventFromSource,
  createSourceRecord,
  errorCode,
  listAuditEntries,
  loginApi,
  must,
  uniqueRef,
} from './support/api'
import { loginAs, openEvent } from './support/ui'

/**
 * 方案 7.1：证照过期、撤权、岗位不匹配不仅要报警，还要阻断相关审批。
 * 阻断只作用于被点名的人，且只能由他人解除。
 */
test.describe('资质失效阻断审批', () => {
  test('证照过期的人员被阻断签署，由他人解除后恢复', async ({ page }) => {
    const qa = await loginApi(QA)
    const director = await loginApi(DIRECTOR)
    const title = uniqueRef('证照过期')

    const record = await createSourceRecord(
      {
        sourceSystem: 'ERP',
        sourceRecordId: uniqueRef('ERP-QUAL'),
        occurredAt: '2026-12-01T08:00:00Z',
        unit: 'n/a',
        payload: {
          subject_ref: QA.email,
          licence_no: 'LIC-2026-0001',
          expires_at: '2026-01-01T00:00:00Z',
          as_of: '2026-12-01T00:00:00Z',
        },
      },
      SOURCE_B_TOKEN,
    )

    const event = await createEventFromSource({
      sourceRecordId: String(record.id),
      ruleId: 'RULE_LICENSE_EXPIRED',
      title,
      description: '验收用例注入的过期证照事实',
      token: SOURCE_B_TOKEN,
    })
    expect(event.subject_ref).toBe(QA.email)
    expect(event.subject_actor_id).toBe(qa.actorId)

    const blocked = await call('POST', `/api/v1/events/${event.id}/esign`, {
      token: qa.token,
      body: { password: QA.password, signing_meaning: 'REVIEW', dry_run: false },
    })
    expect(blocked.status).toBe(409)
    expect(errorCode(blocked.body)).toBe('ACTOR_QUALIFICATION_BLOCKED')

    const blocks = must(
      await call('GET', '/api/v1/qualification/blocks', { token: qa.token }),
      200,
      'qualification blocks',
    )
    expect(blocks.blocked).toBe(true)

    // 被阻断的人不得自行解除，否则阻断形同虚设。
    const selfResolve = await call('POST', `/api/v1/events/${event.id}/transition`, {
      token: qa.token,
      body: { to_state: 'CANCELLED', reason: '自行解除', dry_run: false },
    })
    expect(selfResolve.status).toBe(403)
    expect(errorCode(selfResolve.body)).toBe('QUALIFICATION_SELF_RESOLUTION_FORBIDDEN')

    const audit = await listAuditEntries(qa.token)
    expect(audit.some((item) => item.action === 'SECURITY_QUALIFICATION_BLOCKED')).toBe(true)
    expect(
      audit.some((item) => item.action === 'SECURITY_QUALIFICATION_SELF_RESOLUTION'),
    ).toBe(true)

    const resolved = await call('POST', `/api/v1/events/${event.id}/transition`, {
      token: director.token,
      body: { to_state: 'CANCELLED', reason: '已核实证照续期', dry_run: false },
    })
    expect(resolved.status).toBe(200)

    const signed = await call('POST', `/api/v1/events/${event.id}/esign`, {
      token: qa.token,
      body: { password: QA.password, signing_meaning: 'REVIEW', dry_run: false },
    })
    expect(signed.status).toBe(200)

    // 已取消的事件必须仍能在工作台列出并显示状态，否则整张事件列表会解析失败。
    await loginAs(page)
    await expect(page.getByText('事件列表载入失败')).toHaveCount(0)
    await openEvent(page, title)
    await expect(page.locator('.event-workbench .status-cancelled')).toHaveText('已取消')
  })

  test('过程类发现不会阻断任何人的审批', async () => {
    const director = await loginApi(DIRECTOR)

    const record = await createSourceRecord({
      sourceSystem: 'MES',
      sourceRecordId: uniqueRef('MES-QUAL'),
      occurredAt: '2026-12-01T08:00:00Z',
      unit: 'seconds',
      payload: { subject_ref: DIRECTOR.email, gap_seconds: 7200, max_gap_seconds: 900 },
    })

    const event = await createEventFromSource({
      sourceRecordId: String(record.id),
      ruleId: 'RULE_DATA_GAP',
      title: '监测断流',
      description: '验收用例注入的断流事实',
    })

    const signed = await call('POST', `/api/v1/events/${event.id}/esign`, {
      token: director.token,
      body: { password: DIRECTOR.password, signing_meaning: 'REVIEW', dry_run: false },
    })
    expect(signed.status).toBe(200)

    const blocks = must(
      await call('GET', '/api/v1/qualification/blocks', { token: director.token }),
      200,
      'qualification blocks',
    )
    expect(blocks.blocked).toBe(false)
  })
})
