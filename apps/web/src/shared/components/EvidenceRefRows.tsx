import type { EvidenceRefInput } from '@/shared/types'

export interface EvidenceDraft {
  refType: string
  refId: string
  version: string
}

export const evidenceRefTypes = [
  'SOURCE_RECORD_VERSION',
  'CONTROLLED_DOCUMENT',
  'EVIDENCE_SNAPSHOT',
] as const

export function emptyEvidenceDraft(): EvidenceDraft {
  return { refType: evidenceRefTypes[0], refId: '', version: '' }
}

export function toEvidenceRefs(rows: EvidenceDraft[]): EvidenceRefInput[] | null {
  if (rows.length === 0) return null
  const refs: EvidenceRefInput[] = []
  for (const row of rows) {
    const refId = row.refId.trim()
    const version = row.version.trim()
    if (refId === '' || version === '') return null
    refs.push({ refType: row.refType, refId, version })
  }
  return refs
}

export interface EvidenceRefRowsProps {
  labelPrefix: string
  rows: EvidenceDraft[]
  onChange: (rows: EvidenceDraft[]) => void
}

export function EvidenceRefRows({ labelPrefix, rows, onChange }: EvidenceRefRowsProps) {
  const update = (index: number, patch: Partial<EvidenceDraft>) => {
    onChange(rows.map((row, rowIndex) => (rowIndex === index ? { ...row, ...patch } : row)))
  }

  return (
    <div className="evidence-rows">
      <table>
        <thead>
          <tr>
            <th scope="col">类型</th>
            <th scope="col">编号</th>
            <th scope="col">版本</th>
            <th scope="col">操作</th>
          </tr>
        </thead>
        <tbody>
          {rows.map((row, index) => {
            const position = index + 1
            return (
              <tr key={position}>
                <td>
                  <select
                    aria-label={`${labelPrefix}类型 ${position}`}
                    value={row.refType}
                    onChange={(event) => update(index, { refType: event.target.value })}
                  >
                    {evidenceRefTypes.map((refType) => (
                      <option key={refType} value={refType}>
                        {refType}
                      </option>
                    ))}
                  </select>
                </td>
                <td>
                  <input
                    type="text"
                    aria-label={`${labelPrefix}编号 ${position}`}
                    value={row.refId}
                    onChange={(event) => update(index, { refId: event.target.value })}
                  />
                </td>
                <td>
                  <input
                    type="text"
                    aria-label={`${labelPrefix}版本 ${position}`}
                    value={row.version}
                    onChange={(event) => update(index, { version: event.target.value })}
                  />
                </td>
                <td>
                  <button
                    type="button"
                    aria-label={`移除${labelPrefix} ${position}`}
                    disabled={rows.length === 1}
                    onClick={() => onChange(rows.filter((_, rowIndex) => rowIndex !== index))}
                  >
                    移除
                  </button>
                </td>
              </tr>
            )
          })}
        </tbody>
      </table>
      <button type="button" onClick={() => onChange([...rows, emptyEvidenceDraft()])}>
        新增{labelPrefix}
      </button>
    </div>
  )
}
