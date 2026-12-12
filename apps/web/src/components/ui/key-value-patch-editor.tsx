import { useMemo, useState } from 'react'
import { ChevronDown, Code2, Plus, Trash2 } from 'lucide-react'
import { useTranslation } from '@/shared/i18n'
import { Button } from '@/components/ui/button'
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible'
import { cn } from '@/lib/utils'

interface KvRow {
  key: string
  value: string
}

function tryParseFlatRows(text: string): KvRow[] | null {
  const trimmed = text.trim()
  if (trimmed === '') return []
  try {
    const parsed: unknown = JSON.parse(trimmed)
    if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) return null
    const rows: KvRow[] = []
    for (const [k, v] of Object.entries(parsed as Record<string, unknown>)) {
      if (v !== null && typeof v === 'object') return null
      rows.push({ key: k, value: v === null ? '' : String(v) })
    }
    return rows
  } catch {
    return null
  }
}

function serializeRows(rows: KvRow[]): string {
  const obj: Record<string, unknown> = {}
  let hasAny = false
  for (const row of rows) {
    const k = row.key.trim()
    if (!k) continue
    hasAny = true
    const raw = row.value
    if (raw === 'true') obj[k] = true
    else if (raw === 'false') obj[k] = false
    else if (/^-?\d+$/.test(raw.trim())) obj[k] = Number(raw.trim())
    else obj[k] = raw
  }
  return hasAny ? JSON.stringify(obj) : ''
}

export interface KeyValuePatchEditorProps {
  id: string
  value: string
  onChange: (next: string) => void
  disabled?: boolean
}

export function KeyValuePatchEditor({ id, value, onChange, disabled = false }: KeyValuePatchEditorProps) {
  const { t } = useTranslation()
  const [extraEmptyRows, setExtraEmptyRows] = useState(0)
  const [jsonOpen, setJsonOpen] = useState(false)

  const parsedRows = useMemo(() => tryParseFlatRows(value), [value])
  const hasComplexOrInvalidJson = value.trim() !== '' && parsedRows === null
  const effectiveJsonOpen = jsonOpen || hasComplexOrInvalidJson

  const displayRows: KvRow[] = useMemo(() => {
    const base = parsedRows ?? []
    if (extraEmptyRows <= 0) return base
    return [...base, ...Array.from({ length: extraEmptyRows }, () => ({ key: '', value: '' }))]
  }, [parsedRows, extraEmptyRows])

  function updateRow(index: number, field: 'key' | 'value', nextVal: string) {
    const next = displayRows.map((row, i) => (i === index ? { ...row, [field]: nextVal } : row))
    const nonEmptyCount = next.filter((r) => r.key.trim() !== '').length
    const emptyTail = next.length - nonEmptyCount
    setExtraEmptyRows(Math.max(0, emptyTail))
    onChange(serializeRows(next))
  }

  function removeRow(index: number) {
    const next = displayRows.filter((_, i) => i !== index)
    const nonEmptyCount = next.filter((r) => r.key.trim() !== '').length
    setExtraEmptyRows(Math.max(0, next.length - nonEmptyCount))
    onChange(serializeRows(next))
  }

  function addRow() {
    setExtraEmptyRows((count) => count + 1)
  }

  return (
    <div className="flex flex-col gap-2.5">
      <div className="flex items-center justify-between gap-2">
        <span className="text-xs font-semibold text-[var(--slate)]">{t('objects.patchVisualLabel')}</span>
        {!hasComplexOrInvalidJson && (
          <Button
            type="button"
            variant="outline"
            size="xs"
            disabled={disabled}
            onClick={addRow}
          >
            <Plus aria-hidden="true" className="h-3.5 w-3.5" />
            {t('objects.addPatchField')}
          </Button>
        )}
      </div>

      {!hasComplexOrInvalidJson && displayRows.length > 0 && (
        <div className="flex flex-col gap-2">
          {displayRows.map((row, idx) => (
            <div key={idx} className="grid grid-cols-[minmax(0,1fr)_minmax(0,1.25fr)_auto] items-center gap-2">
              <input
                type="text"
                disabled={disabled}
                placeholder={t('objects.patchKeyPlaceholder')}
                aria-label={`${t('objects.patchKeyPlaceholder')} ${idx + 1}`}
                value={row.key}
                onChange={(e) => updateRow(idx, 'key', e.target.value)}
                className="ui-compact-input"
              />
              <input
                type="text"
                disabled={disabled}
                placeholder={t('objects.patchValuePlaceholder')}
                aria-label={`${t('objects.patchValuePlaceholder')} ${idx + 1}`}
                value={row.value}
                onChange={(e) => updateRow(idx, 'value', e.target.value)}
                className="ui-compact-input"
              />
              <Button
                type="button"
                variant="ghost"
                size="icon"
                disabled={disabled}
                aria-label={t('objects.removePatchField')}
                onClick={() => removeRow(idx)}
              >
                <Trash2 aria-hidden="true" className="h-3.5 w-3.5 text-[var(--subtle)]" />
              </Button>
            </div>
          ))}
        </div>
      )}

      <Collapsible open={effectiveJsonOpen} onOpenChange={setJsonOpen}>
        <CollapsibleTrigger asChild>
          <button
            type="button"
            disabled={disabled}
            className="ui-raw-toggle inline-flex items-center gap-1.5 rounded-md border border-[var(--rule)] bg-[var(--surface-subtle)] px-2.5 py-1 text-[11px] font-medium text-[var(--muted)] transition-colors hover:bg-[var(--hover)] hover:text-[var(--ink)] cursor-pointer disabled:opacity-50"
          >
            <Code2 aria-hidden="true" className="h-3.5 w-3.5" />
            <span>{t('objects.advancedJsonMode')}</span>
            <ChevronDown
              aria-hidden="true"
              className={cn('h-3.5 w-3.5 transition-transform duration-150', effectiveJsonOpen && 'rotate-180')}
            />
          </button>
        </CollapsibleTrigger>
        <CollapsibleContent forceMount className="mt-2 flex flex-col gap-1.5 data-[state=closed]:hidden">
          <label htmlFor={id} className="block text-[11px] font-semibold text-[var(--subtle)]">
            {t('objects.patch')}
          </label>
          <textarea
            id={id}
            disabled={disabled}
            value={value}
            rows={3}
            placeholder='{"remark": "..."}'
            onChange={(event) => {
              setExtraEmptyRows(0)
              onChange(event.target.value)
            }}
            className="ui-compact-textarea font-mono text-xs"
          />
        </CollapsibleContent>
      </Collapsible>
    </div>
  )
}
