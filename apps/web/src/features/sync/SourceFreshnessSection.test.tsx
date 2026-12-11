import { describe, expect, it, vi } from 'vitest'
import { act, render, screen } from '@testing-library/react'
import { formatDateTime, i18n } from '@/shared/i18n'
import { QueryClient, QueryClientProvider } from '@tanstack/react-query'
import { SourceFreshnessSection } from '@/features/sync/SourceFreshnessSection'
import type { QmsDataApi } from '@/shared/api/data'
import type { SourceFreshness, SourceResponsibility } from '@/shared/types'

const responsibility: SourceResponsibility = {
  sourceSystem: 'LIMS',
  dataset: 'microbiological inspection results',
  masterSystem: 'LIMS',
  businessOwner: 'qa-lims-owner@example.test',
  interfaceOwner: 'lims-data-owner@example.test',
  accessScope: 'read inspection results for SITE-A',
  qualityPurpose: 'release decisions and CAPA evidence',
  retentionRequirement: 'keep 3 years after the batch shelf life',
  riskLevel: 'HIGH',
}

function fakeApi(items: SourceFreshness[]): QmsDataApi {
  return {
    createEventFromSource: vi.fn(async () => { throw new Error('unused') }),
    listCapas: vi.fn(async () => []),
    listEvents: vi.fn(async () => []),
    getEvent: vi.fn(async () => {
      throw new Error('unused')
    }),
    reviseEvent: vi.fn(async () => undefined),
    signEvent: vi.fn(async () => undefined),
    transitionEvent: vi.fn(async () => undefined),
    listContainmentActions: vi.fn(async () => []),
    createContainmentAction: vi.fn(async () => {
      throw new Error('unused')
    }),
    listAuditEntries: vi.fn(async () => []),
    verifyAuditChain: vi.fn(async () => {
      throw new Error('unused')
    }),
    runAutoOq: vi.fn(async () => {
      throw new Error('unused')
    }),
    createCapa: vi.fn(async () => {
      throw new Error('unused')
    }),
    submitCapaEffectiveness: vi.fn(async () => {
      throw new Error('unused')
    }),
    createRecall: vi.fn(async () => {
      throw new Error('unused')
    }),
    listRecalls: vi.fn(async () => []),
    submitRecallQuantities: vi.fn(async () => {
      throw new Error('unused')
    }),
    listOutboxMessages: vi.fn(async () => []),
    replayOutboxMessage: vi.fn(async () => {
      throw new Error('unused')
    }),
    listSourceFreshness: vi.fn(async () => items),
  }
}

function renderSection(api: QmsDataApi) {
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false }, mutations: { retry: false } },
  })
  return render(
    <QueryClientProvider client={queryClient}>
      <SourceFreshnessSection api={api} />
    </QueryClientProvider>,
  )
}

describe('源系统同步与证据新鲜度', () => {
  it('switches freshness, risks, escalation reasons, numbers and dates while preserving owners', async () => {
    const api = fakeApi([{
      sourceSystem: 'LIMS', status: 'STALE', lastIngestedAt: '2026-12-01T08:00:00Z',
      maxAgeSeconds: 3600, ageSeconds: 7200, declaredRunCount: 1,
      unreconciledRuns: ['SYNC-原始-1'], freshnessLimitAgreed: false, responsibility,
      escalation: {
        sourceSystem: 'LIMS', riskLevel: 'HIGH',
        businessOwner: responsibility.businessOwner, interfaceOwner: responsibility.interfaceOwner,
        reasons: [
          { reason: 'UNRECONCILED_RUN', syncRunId: 'SYNC-原始-1', ageSeconds: null, maxAgeSeconds: null, gaps: [] },
          { reason: 'EVIDENCE_STALE', syncRunId: null, ageSeconds: 7200, maxAgeSeconds: 3600, gaps: [] },
          { reason: 'CONTRACT_NOT_READY', syncRunId: null, ageSeconds: null, maxAgeSeconds: null, gaps: [] },
        ],
      },
    }])
    renderSection(api)
    expect(await screen.findByRole('row', { name: /LIMS/ })).toHaveTextContent('已断流')
    await act(async () => { await i18n.changeLanguage('en') })
    const row = screen.getByRole('row', { name: /LIMS/ })
    expect(row).toHaveTextContent('Stale')
    expect(row).toHaveTextContent('High')
    expect(row).toHaveTextContent('3,600 seconds (freshness limit not agreed)')
    expect(row).toHaveTextContent(formatDateTime('2026-12-01T08:00:00Z'))
    expect(row).toHaveTextContent('SYNC-原始-1')
    expect(row).toHaveTextContent(`Escalate to ${responsibility.businessOwner}, ${responsibility.interfaceOwner}`)
    expect(row).toHaveTextContent('Unreconciled synchronization run, Stale evidence, Data contract not ready')
    expect(api.listSourceFreshness).toHaveBeenCalledTimes(1)
  })

  it('展示每个源系统的最后成功同步时间、状态与未对账运行', async () => {
    renderSection(
      fakeApi([
        {
          sourceSystem: 'LIMS',
          status: 'STALE',
          lastIngestedAt: '2026-12-01T08:00:00Z',
          maxAgeSeconds: 60,
          ageSeconds: 120,
          declaredRunCount: 2,
          unreconciledRuns: ['SYNC-2026-0001'],
          freshnessLimitAgreed: true,
          responsibility: null,
          escalation: null,
        },
        {
          sourceSystem: 'WMS',
          status: 'FRESH',
          lastIngestedAt: '2026-12-05T01:00:00Z',
          maxAgeSeconds: 86400,
          ageSeconds: null,
          declaredRunCount: 0,
          unreconciledRuns: [],
          freshnessLimitAgreed: true,
          responsibility: null,
          escalation: null,
        },
      ]),
    )

    expect(await screen.findByRole('heading', { name: '源系统同步与证据新鲜度' })).toBeInTheDocument()

    const lims = await screen.findByRole('row', { name: /LIMS/ })
    expect(lims).toHaveTextContent('已断流')
    expect(lims).toHaveTextContent(formatDateTime('2026-12-01T08:00:00Z'))
    expect(lims).toHaveTextContent('SYNC-2026-0001')
    expect(lims).toHaveTextContent('未登记责任矩阵')

    const wms = screen.getByRole('row', { name: /WMS/ })
    expect(wms).toHaveTextContent('新鲜')
    expect(wms).toHaveTextContent(formatDateTime('2026-12-05T01:00:00Z'))
    expect(wms).toHaveTextContent('无')
  })

  it('从未同步的源系统不得显示为新鲜', async () => {
    renderSection(
      fakeApi([
        {
          sourceSystem: 'MES',
          status: 'NEVER',
          lastIngestedAt: null,
          maxAgeSeconds: 86400,
          ageSeconds: null,
          declaredRunCount: 0,
          unreconciledRuns: [],
          freshnessLimitAgreed: false,
          responsibility: null,
          escalation: null,
        },
      ]),
    )

    const mes = await screen.findByRole('row', { name: /MES/ })
    expect(mes).toHaveTextContent('从未同步')
    expect(mes).not.toHaveTextContent('新鲜')
  })

  it('把未对账运行与断流升级到具名责任人', async () => {
    renderSection(
      fakeApi([
        {
          sourceSystem: 'LIMS',
          status: 'STALE',
          lastIngestedAt: '2026-12-01T08:00:00Z',
          maxAgeSeconds: 3600,
          ageSeconds: 7200,
          declaredRunCount: 1,
          unreconciledRuns: ['SYNC-2026-0001'],
          freshnessLimitAgreed: false,
          responsibility,
          escalation: {
            sourceSystem: 'LIMS',
            riskLevel: 'HIGH',
            businessOwner: 'qa-lims-owner@example.test',
            interfaceOwner: 'lims-data-owner@example.test',
            reasons: [
              { reason: 'UNRECONCILED_RUN', syncRunId: 'SYNC-2026-0001', ageSeconds: null, maxAgeSeconds: null, gaps: [] },
              { reason: 'EVIDENCE_STALE', syncRunId: null, ageSeconds: 7200, maxAgeSeconds: 3600, gaps: [] },
              { reason: 'CONTRACT_NOT_READY', syncRunId: null, ageSeconds: null, maxAgeSeconds: null, gaps: ['FIELD_ANOMALIES'] },
            ],
          },
        },
      ]),
    )

    const lims = await screen.findByRole('row', { name: /LIMS/ })
    expect(lims).toHaveTextContent('高')
    expect(lims).toHaveTextContent('qa-lims-owner@example.test')
    expect(lims).toHaveTextContent('lims-data-owner@example.test')
    expect(lims).toHaveTextContent('同步运行未对账')
    expect(lims).toHaveTextContent('证据已断流')
    expect(lims).toHaveTextContent('数据契约未达标')
    expect(lims).toHaveTextContent('未约定时效')
  })

  it('已对账且新鲜的源系统不升级任何人', async () => {
    renderSection(
      fakeApi([
        {
          sourceSystem: 'LIMS',
          status: 'FRESH',
          lastIngestedAt: '2026-12-05T01:00:00Z',
          maxAgeSeconds: 3600,
          ageSeconds: null,
          declaredRunCount: 1,
          unreconciledRuns: [],
          freshnessLimitAgreed: true,
          responsibility,
          escalation: null,
        },
      ]),
    )

    const lims = await screen.findByRole('row', { name: /LIMS/ })
    expect(lims).toHaveTextContent('高')
    expect(lims).not.toHaveTextContent('升级至')
  })

  it('没有任何源系统时如实说明', async () => {
    renderSection(fakeApi([]))

    expect(await screen.findByText('暂无源系统同步记录')).toBeInTheDocument()
  })

  it('读取失败时展示错误而不是空白', async () => {
    const api = fakeApi([])
    api.listSourceFreshness = vi.fn(async () => {
      throw new Error('SOURCE_FRESHNESS_UNAVAILABLE')
    })
    renderSection(api)

    expect(await screen.findByRole('alert')).toHaveTextContent('同步状态载入失败')
  })
})
