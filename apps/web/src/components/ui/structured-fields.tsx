import { useState } from 'react'
import { ChevronDown, Code2 } from 'lucide-react'
import { formatDateTime, useTranslation } from '@/shared/i18n'
import { Badge } from '@/components/ui/badge'
import { Collapsible, CollapsibleContent, CollapsibleTrigger } from '@/components/ui/collapsible'
import { cn } from '@/lib/utils'

const ISO_DATE_RE = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2})$/

const WIDE_FIELDS = new Set([
  'summary',
  'description',
  'impact',
  'mitigation',
  'acceptance_reason',
  'scope',
  'qualification',
  'payload_hash',
  'root_cause',
  'criteria',
  'hold_reason',
  'course_name',
  'title',
  'spec',
  'limit',
  'method',
])

const MONO_FIELDS = new Set([
  'employee_ref',
  'course_ref',
  'assessment_ref',
  'product_ref',
  'lot_ref',
  'doc_no',
  'spec_no',
  'test_code',
  'change_ref',
  'site_id',
  'object_id',
  'payload_hash',
  'version',
  'standard',
  'source_record_ref',
  'score',
  'shelf_life_days',
])

function formatFallbackKey(key: string): string {
  return key
    .replace(/_/g, ' ')
    .replace(/\b\w/g, (ch) => ch.toUpperCase())
}

function badgeVariantForEnum(value: string): 'destructive' | 'warning' | 'success' | 'info' | 'accent' | 'default' | null {
  switch (value) {
    case 'CRITICAL':
    case 'EXPIRED':
    case 'FAILED':
    case 'REVOKED':
    case 'OBSOLETE':
      return 'destructive'
    case 'MAJOR':
    case 'UNDER_REVIEW':
    case 'ASSESSED':
    case 'DRAFT':
    case 'PENDING':
    case 'AI_DRAFTED':
    case 'CAPA_IN_PROGRESS':
    case 'EFFECTIVENESS_REVIEW':
      return 'warning'
    case 'EFFECTIVE':
    case 'QUALIFIED':
    case 'VERIFIED':
    case 'CLOSED':
    case 'ACTIVE':
    case 'APPROVED':
    case 'MITIGATED':
    case 'ACCEPTED':
      return 'success'
    case 'MINOR':
    case 'OPEN':
    case 'CONTAINMENT_IN_PROGRESS':
    case 'INVESTIGATION':
    case 'SUPPLIER':
    case 'CUSTOMER':
    case 'FINISHED':
    case 'RAW':
    case 'EQUIPMENT':
    case 'PROCESS':
    case 'FOOD_SAFETY':
    case 'PACKAGING':
    case 'SOP':
    case 'WI':
      return 'info'
    default:
      return null
  }
}

export interface StructuredFieldsProps {
  data: Record<string, unknown>
  excludeKeys?: string[]
  rawClassName?: string
  showRawToggle?: boolean
  compact?: boolean
  disabled?: boolean
  className?: string
}

export function StructuredFields({
  data,
  excludeKeys = [],
  rawClassName,
  showRawToggle = true,
  compact = false,
  disabled = false,
  className,
}: StructuredFieldsProps) {
  const { t } = useTranslation()
  const [rawOpen, setRawOpen] = useState(false)

  const excluded = new Set(excludeKeys)
  const entries = Object.entries(data).filter(
    ([key, value]) => !excluded.has(key) && value !== undefined && value !== null && value !== '',
  )

  const renderValue = (key: string, value: unknown) => {
    if (typeof value === 'boolean') {
      return (
        <Badge variant={value ? 'success' : 'default'}>
          {value ? t('objects.boolYes') : t('objects.boolNo')}
        </Badge>
      )
    }
    if (typeof value === 'number') {
      return (
        <span className="font-mono text-[13px] font-semibold tabular-nums text-[var(--ink)]">
          {value}
        </span>
      )
    }
    if (typeof value === 'string') {
      if (ISO_DATE_RE.test(value)) {
        return (
          <time dateTime={value} className="font-mono text-[12.5px] tabular-nums text-[var(--ink)]">
            {formatDateTime(value)}
          </time>
        )
      }
      const enumTone = badgeVariantForEnum(value)
      if (enumTone !== null && value.length <= 24 && /^[A-Z0-9_]+$/.test(value)) {
        const translated = t(`objects.values.${value}`, {
          defaultValue: t(`objects.status.${value}`, { defaultValue: value }),
        })
        return <Badge variant={enumTone}>{translated}</Badge>
      }
      return (
        <span
          className={cn(
            'text-[13px] leading-relaxed text-[var(--ink)] break-words',
            MONO_FIELDS.has(key) && 'font-mono text-[12.5px] font-medium',
          )}
        >
          {value}
        </span>
      )
    }
    if (Array.isArray(value)) {
      if (value.length === 0) return <span className="text-xs text-[var(--subtle)]">—</span>
      return (
        <div className="flex flex-wrap gap-1.5">
          {value.map((item, idx) => (
            <Badge key={idx} variant="outline" className="font-normal">
              {typeof item === 'object' && item !== null ? JSON.stringify(item) : String(item)}
            </Badge>
          ))}
        </div>
      )
    }
    if (typeof value === 'object' && value !== null) {
      const subEntries = Object.entries(value as Record<string, unknown>)
      return (
        <div className="flex flex-wrap gap-1.5">
          {subEntries.map(([subKey, subVal]) => (
            <span
              key={subKey}
              className="inline-flex items-center gap-1 rounded-md border border-[var(--rule)] bg-[var(--surface)] px-2 py-0.5 text-xs"
            >
              <span className="text-[var(--subtle)]">
                {t(`objects.fields.${subKey}`, { defaultValue: formatFallbackKey(subKey) })}:
              </span>
              <span className="font-medium text-[var(--ink)]">{String(subVal)}</span>
            </span>
          ))}
        </div>
      )
    }
    return <span className="text-[13px] text-[var(--ink)]">{String(value)}</span>
  }

  return (
    <div className={cn('flex flex-col gap-3', className)}>
      {entries.length === 0 ? (
        <p className="rounded-lg border border-dashed border-[var(--rule)] bg-[var(--surface-subtle)] px-3.5 py-3 text-xs text-[var(--subtle)]">
          {t('objects.noStructuredFields')}
        </p>
      ) : (
        <dl
          className={cn(
            'm-0 grid grid-cols-1 gap-2.5 sm:grid-cols-2',
            compact && 'gap-2',
          )}
        >
          {entries.map(([key, value]) => {
            const isWide =
              WIDE_FIELDS.has(key) ||
              (typeof value === 'string' && value.length > 42) ||
              Array.isArray(value) ||
              (typeof value === 'object' && value !== null)
            return (
              <div
                key={key}
                className={cn(
                  'rounded-lg border border-[var(--rule)] bg-[var(--surface-subtle)] px-3 py-2.5 transition-colors hover:border-[var(--rule-strong)]',
                  compact && 'px-2.5 py-2',
                  isWide && 'sm:col-span-2',
                )}
              >
                <dt className="mb-1 text-[11px] font-semibold tracking-wide text-[var(--subtle)]">
                  {t(`objects.fields.${key}`, { defaultValue: formatFallbackKey(key) })}
                </dt>
                <dd className="m-0">{renderValue(key, value)}</dd>
              </div>
            )
          })}
        </dl>
      )}

      {showRawToggle && (
        <Collapsible open={rawOpen} onOpenChange={setRawOpen}>
          <CollapsibleTrigger asChild>
            <button
              type="button"
              disabled={disabled}
              className="ui-raw-toggle inline-flex items-center gap-1.5 rounded-md border border-[var(--rule)] bg-[var(--surface-subtle)] px-2.5 py-1 text-[11px] font-medium text-[var(--muted)] transition-colors hover:bg-[var(--hover)] hover:text-[var(--ink)] cursor-pointer disabled:opacity-50"
            >
              <Code2 aria-hidden="true" className="h-3.5 w-3.5" />
              <span>{t(rawOpen ? 'objects.hideRawData' : 'objects.viewRawData')}</span>
              <ChevronDown
                aria-hidden="true"
                className={cn('h-3.5 w-3.5 transition-transform duration-150', rawOpen && 'rotate-180')}
              />
            </button>
          </CollapsibleTrigger>
          <CollapsibleContent forceMount className="mt-2 data-[state=closed]:hidden">
            <pre
              className={cn(
                'm-0 max-h-64 overflow-auto rounded-lg border border-[var(--rule)] bg-[var(--surface-subtle)] p-3 font-mono text-[11.5px] leading-relaxed text-[var(--slate)]',
                rawClassName,
              )}
            >
              {JSON.stringify(data, null, 2)}
            </pre>
          </CollapsibleContent>
        </Collapsible>
      )}
    </div>
  )
}
