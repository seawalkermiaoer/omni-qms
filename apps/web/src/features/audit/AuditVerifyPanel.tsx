import type { AuditVerifyResult } from '@/shared/types'

export interface AuditVerifyPanelProps {
  pending: boolean
  result: AuditVerifyResult | null
  onVerify: () => void
}

export function AuditVerifyPanel({ pending, result, onVerify }: AuditVerifyPanelProps) {
  return (
    <section className="audit-verify-panel">
      <h3>审计哈希链</h3>
      <button type="button" disabled={pending} onClick={onVerify}>
        SM3 哈希链一键验真
      </button>

      {result === null ? (
        <p>尚未验真</p>
      ) : (
        <>
          {result.valid ? (
            <div className="audit-valid">
              <span>哈希链完整</span>
              <span>已校验 {result.checkedRows} 条</span>
              {result.tipHash !== null && <code>{result.tipHash}</code>}
            </div>
          ) : (
            <div role="alert" className="audit-broken">
              检测到篡改，断裂位置 seq_id={result.brokenSeqId ?? '未知'}
              <span>已校验 {result.checkedRows} 条</span>
              {result.tipHash !== null && <code>{result.tipHash}</code>}
            </div>
          )}
          <p className="audit-limitation">{result.limitation}</p>
        </>
      )}
    </section>
  )
}
