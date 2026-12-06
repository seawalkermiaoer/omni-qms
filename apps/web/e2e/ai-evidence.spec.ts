import { expect, test } from '@playwright/test'
import {
  AGENT_TOKEN,
  QA,
  call,
  createAgentDraft,
  errorCode,
  findEffectiveDocument,
  loginApi,
  must,
  uniqueRef,
} from './support/api'

/**
 * 最终方案第 5 节：AI 留存输入、实际输出、模型／Prompt 版本及 RAG 切片，并支持审计回放。
 *
 * 没有这些证据的起草不可接受：审计无法回放当时到底用了什么。回放只读回留存，
 * 不宣称重新推理会得到逐字相同的结果。
 */

function draftBody(
  document: { id: string; version: string },
  title: string,
  aiGeneration: Record<string, unknown> | null,
): Record<string, unknown> {
  const body: Record<string, unknown> = {
    title,
    description: 'Agent 起草，必须留下生成证据',
    severity: 'MAJOR',
    site_id: 'SITE-A',
    trait_ref: 'food.temperature_excursion',
    trait_payload: {
      product_ref: 'PROD-001',
      lot_ref: 'LOT-2026-0001',
      measured_value: 92,
      limit_min: 80,
      limit_max: 90,
      unit: 'celsius',
      duration_seconds: 180,
      instrument_ref: 'TEMP-01',
    },
    citations: [
      {
        ref_type: 'CONTROLLED_DOCUMENT',
        ref_id: document.id,
        version: document.version,
        quote: '杀菌温度不得低于 72℃。',
      },
    ],
    source_refs: [],
    dry_run: false,
  }
  if (aiGeneration !== null) body.ai_generation = aiGeneration
  return body
}

test('缺少生成证据的起草必须被拒绝', async () => {
  const qa = await loginApi(QA)
  const document = await findEffectiveDocument(qa.token)

  const refused = await call('POST', '/api/v1/events/drafts', {
    token: AGENT_TOKEN,
    body: draftBody(document, uniqueRef('E2E 无生成证据'), null),
  })
  expect(refused.status).toBe(422)
  expect(errorCode(refused.body)).toBe('AI_GENERATION_EVIDENCE_REQUIRED')

  const withoutModel = await call('POST', '/api/v1/events/drafts', {
    token: AGENT_TOKEN,
    body: draftBody(document, uniqueRef('E2E 无模型版本'), {
      model: '  ',
      prompt_version: 'draft-v3',
      input: '冷链温度曲线',
      rag_slices: [],
    }),
  })
  expect(withoutModel.status).toBe(422)
  expect(errorCode(withoutModel.body)).toBe('AI_MODEL_REQUIRED')

  const withoutInput = await call('POST', '/api/v1/events/drafts', {
    token: AGENT_TOKEN,
    body: draftBody(document, uniqueRef('E2E 无输入'), {
      model: 'qms-drafter-2026-11',
      prompt_version: 'draft-v3',
      input: '',
      rag_slices: [],
    }),
  })
  expect(withoutInput.status).toBe(422)
  expect(errorCode(withoutInput.body)).toBe('AI_INPUT_REQUIRED')
})

test('生成证据被留存，且可以按审计回放读回', async () => {
  const qa = await loginApi(QA)
  const document = await findEffectiveDocument(qa.token)

  const draft = await createAgentDraft({
    title: uniqueRef('E2E 生成证据'),
    description: 'Agent 起草，等待人工复核',
    citations: [
      {
        ref_type: 'CONTROLLED_DOCUMENT',
        ref_id: document.id,
        version: document.version,
        quote: '杀菌温度不得低于 72℃。',
      },
    ],
  })

  const replay = must(
    await call<{
      event_id: string
      actor_kind: string
      model: string
      prompt_version: string
      input: string
      rag_slices: Array<{ source: string; text: string }>
    }>('GET', `/api/v1/events/${String(draft.id)}/ai-generation`, { token: qa.token }),
    200,
    '读回生成证据',
  )

  expect(replay.event_id).toBe(String(draft.id))
  expect(replay.actor_kind).toBe('AGENT')
  expect(replay.model).toBe('qms-drafter-2026-11')
  expect(replay.prompt_version).toBe('draft-v3')
  expect(replay.input).toBe('冷链温度曲线 2026-11-01 至 2026-11-03')
  expect(replay.rag_slices.map((slice) => slice.text)).toContain('clause 4.2 cold chain limit')
})
