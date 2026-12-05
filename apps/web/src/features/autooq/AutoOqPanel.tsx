import type { AutoOqReport } from '@/shared/types'

export interface AutoOqPanelProps {
  pending: boolean
  report: AutoOqReport | null
  onRun: () => void
}

export function AutoOqPanel({ pending, report, onRun }: AutoOqPanelProps) {
  const passed = report?.cases.filter((item) => item.status === 'PASSED').length ?? 0
  const failed = report?.cases.filter((item) => item.status === 'FAILED').length ?? 0

  return (
    <section className="auto-oq-panel">
      <h3>Auto-OQ 验证报告</h3>
      <button type="button" disabled={pending} onClick={onRun}>
        运行 Auto-OQ 验证报告
      </button>

      {report === null ? (
        <p>尚未运行</p>
      ) : (
        <>
          {failed > 0 && <p role="alert">存在失败用例</p>}
          <p>
            <span>通过 {passed}</span>
            <span>失败 {failed}</span>
          </p>
          <ul className="auto-oq-cases">
            {report.cases.map((item) => (
              <li key={item.id}>
                <span>{item.title}</span>
                <span>{item.status}</span>
                <span>{item.detail}</span>
              </li>
            ))}
          </ul>
          <p className="auto-oq-disclaimer">{report.disclaimer}</p>
        </>
      )}
    </section>
  )
}
