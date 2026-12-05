import { useState } from 'react'
import {
  EvidenceRefRows,
  emptyEvidenceDraft,
  toEvidenceRefs,
  type EvidenceDraft,
} from '@/shared/components/EvidenceRefRows'
import type { CapaPlanInput } from '@/shared/types'

export interface CapaPlanFormProps {
  eventId: string | null
  onSubmit: (input: CapaPlanInput) => void
}

export function CapaPlanForm({ eventId, onSubmit }: CapaPlanFormProps) {
  const [title, setTitle] = useState('')
  const [rootCause, setRootCause] = useState('')
  const [criteria, setCriteria] = useState('')
  const [metric, setMetric] = useState('')
  const [windowStart, setWindowStart] = useState('')
  const [windowEnd, setWindowEnd] = useState('')
  const [ownerActorId, setOwnerActorId] = useState('')
  const [reviewerActorId, setReviewerActorId] = useState('')
  const [dueDate, setDueDate] = useState('')
  const [evidence, setEvidence] = useState<EvidenceDraft[]>([emptyEvidenceDraft()])
  const [errors, setErrors] = useState<string[]>([])

  const handleSubmit = () => {
    const nextErrors: string[] = []
    if (title.trim() === '') nextErrors.push('必须填写 CAPA 标题')
    if (rootCause.trim() === '') nextErrors.push('必须填写根因')
    if (criteria.trim() === '') nextErrors.push('缺少有效性判定标准')
    if (metric.trim() === '') nextErrors.push('缺少度量指标')

    const rootCauseEvidence = toEvidenceRefs(evidence)
    if (rootCauseEvidence === null) nextErrors.push('必须附根因证据')

    if (windowStart.trim() === '' || windowEnd.trim() === '') {
      nextErrors.push('必须填写观察窗口')
    } else if (Date.parse(windowEnd) <= Date.parse(windowStart)) {
      nextErrors.push('观察窗口必须有序')
    }

    if (ownerActorId.trim() === '') nextErrors.push('必须指定责任人')
    if (reviewerActorId.trim() === '') nextErrors.push('必须指定审核人')
    else if (reviewerActorId.trim() === ownerActorId.trim()) {
      nextErrors.push('审核人必须独立于责任人')
    }
    if (dueDate.trim() === '') nextErrors.push('必须填写到期日')

    setErrors(nextErrors)
    if (nextErrors.length > 0 || rootCauseEvidence === null) return

    onSubmit({
      eventId,
      title: title.trim(),
      rootCause: rootCause.trim(),
      rootCauseEvidence,
      criteria: criteria.trim(),
      metric: metric.trim(),
      observationWindowStart: windowStart.trim(),
      observationWindowEnd: windowEnd.trim(),
      ownerActorId: ownerActorId.trim(),
      reviewerActorId: reviewerActorId.trim(),
      dueDate: dueDate.trim(),
    })
  }

  return (
    <section className="capa-plan-form">
      <h3>新建 CAPA 计划</h3>

      {errors.length > 0 && (
        <div role="alert">
          <ul>
            {errors.map((message) => (
              <li key={message}>{message}</li>
            ))}
          </ul>
        </div>
      )}

      <label htmlFor="capa-title">CAPA 标题</label>
      <input
        id="capa-title"
        type="text"
        value={title}
        onChange={(event) => setTitle(event.target.value)}
      />

      <label htmlFor="capa-root-cause">根因</label>
      <input
        id="capa-root-cause"
        type="text"
        value={rootCause}
        onChange={(event) => setRootCause(event.target.value)}
      />

      <label htmlFor="capa-criteria">判定标准</label>
      <input
        id="capa-criteria"
        type="text"
        value={criteria}
        onChange={(event) => setCriteria(event.target.value)}
      />

      <label htmlFor="capa-metric">度量指标</label>
      <input
        id="capa-metric"
        type="text"
        value={metric}
        onChange={(event) => setMetric(event.target.value)}
      />

      <label htmlFor="capa-window-start">观察窗口开始</label>
      <input
        id="capa-window-start"
        type="text"
        value={windowStart}
        onChange={(event) => setWindowStart(event.target.value)}
      />

      <label htmlFor="capa-window-end">观察窗口结束</label>
      <input
        id="capa-window-end"
        type="text"
        value={windowEnd}
        onChange={(event) => setWindowEnd(event.target.value)}
      />

      <label htmlFor="capa-owner">责任人</label>
      <input
        id="capa-owner"
        type="text"
        value={ownerActorId}
        onChange={(event) => setOwnerActorId(event.target.value)}
      />

      <label htmlFor="capa-reviewer">审核人</label>
      <input
        id="capa-reviewer"
        type="text"
        value={reviewerActorId}
        onChange={(event) => setReviewerActorId(event.target.value)}
      />

      <label htmlFor="capa-due-date">到期日</label>
      <input
        id="capa-due-date"
        type="text"
        value={dueDate}
        onChange={(event) => setDueDate(event.target.value)}
      />

      <h4>根因证据</h4>
      <EvidenceRefRows labelPrefix="根因证据" rows={evidence} onChange={setEvidence} />

      <button type="button" onClick={handleSubmit}>
        提交 CAPA 计划
      </button>
    </section>
  )
}
