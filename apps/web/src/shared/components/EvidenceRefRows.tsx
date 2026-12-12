import { Plus, Trash2 } from 'lucide-react'
import { useTranslation } from '@/shared/i18n'
import type { EvidenceRefInput } from '@/shared/types'
import { Button } from '@/components/ui/button'
import { CustomSelect } from '@/components/ui/custom-select'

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
  const { t } = useTranslation()
  const update = (index: number, patch: Partial<EvidenceDraft>) => {
    onChange(rows.map((row, rowIndex) => (rowIndex === index ? { ...row, ...patch } : row)))
  }

  return (
    <div className="flex flex-col gap-2">
      <div className="evidence-rows !m-0">
        <table>
          <thead>
            <tr>
              <th scope="col">{t('evidence.type')}</th>
              <th scope="col">{t('evidence.id')}</th>
              <th scope="col">{t('evidence.version')}</th>
              <th scope="col">{t('evidence.actions')}</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((row, index) => {
              const position = index + 1
              return (
                <tr key={position}>
                  <td>
                    <CustomSelect
                      ariaLabel={t('evidence.rowType', { labelPrefix, position })}
                      value={row.refType}
                      onChange={(next) => update(index, { refType: next })}
                      options={evidenceRefTypes.map((refType) => ({
                        value: refType,
                        label: t(`evidence.refType.${refType}`),
                      }))}
                    />
                  </td>
                  <td>
                    <input
                      type="text"
                      className="ui-compact-input"
                      aria-label={t('evidence.rowId', { labelPrefix, position })}
                      value={row.refId}
                      onChange={(event) => update(index, { refId: event.target.value })}
                    />
                  </td>
                  <td>
                    <input
                      type="text"
                      className="ui-compact-input"
                      aria-label={t('evidence.rowVersion', { labelPrefix, position })}
                      value={row.version}
                      onChange={(event) => update(index, { version: event.target.value })}
                    />
                  </td>
                  <td>
                    <Button
                      type="button"
                      variant="ghost"
                      size="xs"
                      data-draft-change
                      aria-label={t('evidence.removeRow', { labelPrefix, position })}
                      disabled={rows.length === 1}
                      onClick={() => onChange(rows.filter((_, rowIndex) => rowIndex !== index))}
                    >
                      <Trash2 aria-hidden="true" className="h-3.5 w-3.5" />
                      {t('evidence.remove')}
                    </Button>
                  </td>
                </tr>
              )
            })}
          </tbody>
        </table>
      </div>
      <Button
        type="button"
        variant="outline"
        size="xs"
        data-draft-change
        onClick={() => onChange([...rows, emptyEvidenceDraft()])}
      >
        <Plus aria-hidden="true" className="h-3.5 w-3.5" />
        {t('evidence.add', { labelPrefix })}
      </Button>
    </div>
  )
}
