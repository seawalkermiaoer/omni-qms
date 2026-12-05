import { useState } from 'react'
import { useMutation, useQuery, useQueryClient } from '@tanstack/react-query'
import { RecallPanel } from '@/features/recalls/RecallPanel'
import type { QmsDataApi } from '@/shared/api/data'
import type { CreateRecallInput, RecallBalanceResult, RecallQuantitiesInput } from '@/shared/types'

export interface RecallSectionProps {
  api: QmsDataApi
}

const recallLevels = ['LEVEL_1', 'LEVEL_2', 'LEVEL_3']

function errorMessage(cause: unknown): string {
  return cause instanceof Error ? cause.message : '召回操作失败'
}

export function RecallSection({ api }: RecallSectionProps) {
  const queryClient = useQueryClient()
  const [recallLevel, setRecallLevel] = useState('LEVEL_2')
  const [scope, setScope] = useState('')
  const [startedAt, setStartedAt] = useState('')
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [balance, setBalance] = useState<RecallBalanceResult | null>(null)
  const [error, setError] = useState<string | null>(null)

  const recallsQuery = useQuery({ queryKey: ['recalls'], queryFn: () => api.listRecalls() })
  const recalls = recallsQuery.data ?? []
  const activeId = selectedId ?? recalls[0]?.id ?? null
  const activeRecall = recalls.find((item) => item.id === activeId) ?? null

  const createMutation = useMutation({
    mutationFn: (input: CreateRecallInput) => api.createRecall(input),
    onSuccess: async (created) => {
      setSelectedId(created.id)
      setBalance(null)
      setError(null)
      await queryClient.invalidateQueries({ queryKey: ['recalls'] })
    },
    onError: (cause) => setError(errorMessage(cause)),
  })

  const quantitiesMutation = useMutation({
    mutationFn: (input: RecallQuantitiesInput) => api.submitRecallQuantities(input),
    onSuccess: (result) => {
      setBalance(result)
      setError(null)
    },
    onError: (cause) => setError(errorMessage(cause)),
  })

  return (
    <section className="recall-section">
      <h2>召回协调与数量平衡</h2>

      {error !== null && <p role="alert">{error}</p>}

      <div className="recall-create">
        <label htmlFor="recall-level">召回级别</label>
        <select
          id="recall-level"
          value={recallLevel}
          onChange={(event) => setRecallLevel(event.target.value)}
        >
          {recallLevels.map((level) => (
            <option key={level} value={level}>
              {level}
            </option>
          ))}
        </select>

        <label htmlFor="recall-scope">召回范围</label>
        <input
          id="recall-scope"
          type="text"
          value={scope}
          onChange={(event) => setScope(event.target.value)}
        />

        <label htmlFor="recall-started-at">启动时间</label>
        <input
          id="recall-started-at"
          type="text"
          value={startedAt}
          onChange={(event) => setStartedAt(event.target.value)}
        />

        <button
          type="button"
          onClick={() => {
            setError(null)
            createMutation.mutate({
              recallLevel,
              scope: scope.trim(),
              startedAt: startedAt.trim(),
            })
          }}
        >
          创建召回
        </button>
      </div>

      <nav className="recall-list" aria-label="召回案件">
        {recalls.map((item) => (
          <button
            type="button"
            key={item.id}
            aria-current={item.id === activeId}
            onClick={() => {
              setSelectedId(item.id)
              setBalance(null)
            }}
          >
            {item.recallLevel} · {item.scope}
          </button>
        ))}
      </nav>

      {activeRecall !== null && (
        <RecallPanel
          recall={activeRecall}
          onSubmitQuantities={(input) => {
            setError(null)
            quantitiesMutation.mutate(input)
          }}
        />
      )}

      {balance !== null && (
        <p className="recall-balance-result">
          {balance.balanced ? '后端核对：已平衡' : `后端核对：差异 ${balance.difference}`}
          {balance.explanationsCount > 0 && `（具名说明 ${balance.explanationsCount} 条）`}
        </p>
      )}
    </section>
  )
}
