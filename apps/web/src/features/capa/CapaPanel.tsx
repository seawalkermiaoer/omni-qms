import { useState } from 'react'
import {
  EvidenceRefRows,
  emptyEvidenceDraft,
  toEvidenceRefs,
  type EvidenceDraft,
} from '@/shared/components/EvidenceRefRows'
import type { Capa, EffectivenessInput, EffectivenessResult } from '@/shared/types'

export interface CapaPanelProps {
  capa: Capa
  onSubmitEffectiveness: (input: EffectivenessInput) => void
  result: EffectivenessResult | null
}

export function CapaPanel({ capa, onSubmitEffectiveness, result }: CapaPanelProps) {
  const [outcome, setOutcome] = useState<'EFFECTIVE' | 'INEFFECTIVE'>('EFFECTIVE')
  const [evidence, setEvidence] = useState<EvidenceDraft[]>([emptyEvidenceDraft()])
  const [reviewerActorId, setReviewerActorId] = useState('')
  const [reviewedAt, setReviewedAt] = useState('')
  const [metricResult, setMetricResult] = useState('')
  const [errors, setErrors] = useState<string[]>([])

  const handleSubmit = () => {
    const nextErrors: string[] = []
    const refs = toEvidenceRefs(evidence)
    if (refs === null) nextErrors.push('必须附有效性证据')
    if (reviewerActorId.trim() === '') nextErrors.push('必须指定审核人')
    if (reviewedAt.trim() === '') nextErrors.push('必须填写评审时间')
    else if (Date.parse(reviewedAt) < Date.parse(capa.observationWindowEnd)) {
      nextErrors.push('评审时间不得早于观察窗口结束')
    }
    if (metricResult.trim() === '') nextErrors.push('必须填写指标结果')

    setErrors(nextErrors)
    if (nextErrors.length > 0 || refs === null) return

    onSubmitEffectiveness({
      capaId: capa.id,
      outcome,
      evidence: refs,
      reviewerActorId: reviewerActorId.trim(),
      reviewedAt: reviewedAt.trim(),
      metricResult: metricResult.trim(),
    })
  }

  return (
    <section className="capa-panel">
      <h3>{capa.title}</h3>
      <p>根因：{capa.rootCause}</p>
      <p>判定标准：{capa.criteria}</p>
      <p>度量指标：{capa.metric}</p>
      <p>
        观察窗口：{capa.observationWindowStart} 至 {capa.observationWindowEnd}
      </p>
      <p>责任人：{capa.ownerActorId}</p>

      {result !== null && (
        <div className="capa-result">
          <p>{result.status === 'EFFECTIVE' ? 'CAPA 判定有效' : 'CAPA 已重新打开'}</p>
          {result.reopen && <p>已重新打开 {result.reopenedCount} 次</p>}
          {result.escalate && <p>需要升级处理</p>}
        </div>
      )}

      {errors.length > 0 && (
        <div role="alert">
          <ul>
            {errors.map((message) => (
              <li key={message}>{message}</li>
            ))}
          </ul>
        </div>
      )}

      <label htmlFor="capa-verdict">有效性结论</label>
      <select
        id="capa-verdict"
        value={outcome}
        onChange={(event) =>
          setOutcome(event.target.value === 'INEFFECTIVE' ? 'INEFFECTIVE' : 'EFFECTIVE')
        }
      >
        <option value="EFFECTIVE">有效</option>
        <option value="INEFFECTIVE">无效</option>
      </select>

      {outcome === 'INEFFECTIVE' && <p className="capa-reopen-notice">判定无效将重新打开 CAPA</p>}

      <h4>有效性证据</h4>
      <EvidenceRefRows labelPrefix="有效性证据" rows={evidence} onChange={setEvidence} />

      <label htmlFor="capa-effectiveness-reviewer">审核人</label>
      <input
        id="capa-effectiveness-reviewer"
        type="text"
        value={reviewerActorId}
        onChange={(event) => setReviewerActorId(event.target.value)}
      />

      <label htmlFor="capa-reviewed-at">评审时间</label>
      <input
        id="capa-reviewed-at"
        type="text"
        value={reviewedAt}
        onChange={(event) => setReviewedAt(event.target.value)}
      />

      <label htmlFor="capa-metric-result">指标结果</label>
      <input
        id="capa-metric-result"
        type="text"
        value={metricResult}
        onChange={(event) => setMetricResult(event.target.value)}
      />

      <button type="button" onClick={handleSubmit}>
        提交有效性结论
      </button>
    </section>
  )
}
