import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { Check, ChevronDown } from 'lucide-react'
import { cn } from '@/lib/utils'

export interface SelectOption {
  value: string
  label: string
}

export interface CustomSelectProps {
  id?: string
  value: string
  onChange: (value: string) => void
  options: SelectOption[]
  disabled?: boolean
  ariaLabel?: string
  placeholder?: string
  className?: string
  triggerClassName?: string
}

interface MenuPosition {
  left: number
  width: number
  top?: number
  bottom?: number
}

export function CustomSelect({
  id,
  value,
  onChange,
  options,
  disabled = false,
  ariaLabel,
  placeholder,
  className,
  triggerClassName,
}: CustomSelectProps) {
  const [open, setOpen] = useState(false)
  const [activeIndex, setActiveIndex] = useState(-1)
  const [pos, setPos] = useState<MenuPosition | null>(null)
  const rootRef = useRef<HTMLDivElement>(null)
  const triggerRef = useRef<HTMLButtonElement>(null)
  const menuRef = useRef<HTMLDivElement>(null)
  const nativeSelectRef = useRef<HTMLSelectElement>(null)

  const selectedOption = options.find((opt) => opt.value === value)
  const displayLabel = selectedOption?.label ?? placeholder ?? ''

  const computePosition = () => {
    const trigger = triggerRef.current
    if (!trigger) return
    const rect = trigger.getBoundingClientRect()
    const spaceBelow = window.innerHeight - rect.bottom
    const estimatedHeight = Math.min(options.length * 32 + 12, 240)
    const openUpward = spaceBelow < estimatedHeight + 16 && rect.top > spaceBelow
    const width = Math.max(rect.width, 136)
    const left = Math.min(rect.left, Math.max(8, window.innerWidth - width - 8))
    if (openUpward) {
      setPos({ left, width, bottom: window.innerHeight - rect.top + 4 })
    } else {
      setPos({ left, width, top: rect.bottom + 4 })
    }
  }

  useLayoutEffect(() => {
    if (!open) return
    computePosition()
    const currentIdx = options.findIndex((opt) => opt.value === value)
    setActiveIndex(currentIdx >= 0 ? currentIdx : 0)
  }, [open, options.length])

  useEffect(() => {
    if (!open) return
    const handlePointerDown = (event: MouseEvent) => {
      const target = event.target as Node | null
      if (rootRef.current?.contains(target) || menuRef.current?.contains(target)) return
      setOpen(false)
    }
    const handleResizeOrScroll = (event: Event) => {
      if (menuRef.current && event.target instanceof Node && menuRef.current.contains(event.target)) return
      setOpen(false)
    }
    document.addEventListener('mousedown', handlePointerDown)
    window.addEventListener('resize', handleResizeOrScroll)
    window.addEventListener('scroll', handleResizeOrScroll, true)
    return () => {
      document.removeEventListener('mousedown', handlePointerDown)
      window.removeEventListener('resize', handleResizeOrScroll)
      window.removeEventListener('scroll', handleResizeOrScroll, true)
    }
  }, [open])

  function selectValue(nextValue: string) {
    setOpen(false)
    if (nextValue !== value) {
      onChange(nextValue)
    }
    triggerRef.current?.focus({ preventScroll: true })
  }

  function handleKeyDown(event: React.KeyboardEvent<HTMLButtonElement>) {
    if (disabled) return
    if (event.key === 'ArrowDown') {
      event.preventDefault()
      if (!open) {
        setOpen(true)
      } else {
        setActiveIndex((idx) => (idx + 1) % Math.max(options.length, 1))
      }
    } else if (event.key === 'ArrowUp') {
      event.preventDefault()
      if (!open) {
        setOpen(true)
      } else {
        setActiveIndex((idx) => (idx - 1 + options.length) % Math.max(options.length, 1))
      }
    } else if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault()
      if (!open) {
        setOpen(true)
      } else if (activeIndex >= 0 && activeIndex < options.length) {
        const chosen = options[activeIndex]
        if (chosen !== undefined) selectValue(chosen.value)
      }
    } else if (event.key === 'Escape' && open) {
      event.preventDefault()
      event.stopPropagation()
      setOpen(false)
    }
  }

  return (
    <div ref={rootRef} className={cn('relative w-full', className)}>
      {/* Synchronized native select for form accessibility, labels & test compatibility */}
      <select
        ref={nativeSelectRef}
        id={id}
        aria-label={ariaLabel}
        tabIndex={-1}
        disabled={disabled}
        value={value}
        onChange={(event) => onChange(event.target.value)}
        className="ui-sr-select"
      >
        {options.map((opt) => (
          <option key={opt.value} value={opt.value}>
            {opt.label}
          </option>
        ))}
      </select>

      <button
        ref={triggerRef}
        type="button"
        aria-expanded={open}
        aria-haspopup="listbox"
        disabled={disabled}
        onClick={() => {
          if (!disabled) setOpen((prev) => !prev)
        }}
        onKeyDown={handleKeyDown}
        className={cn(
          'ui-btn flex h-8 w-full items-center justify-between gap-2 rounded-[6px] border border-[var(--rule-strong)] bg-[var(--surface)] px-2.5 text-left text-xs font-normal text-[var(--ink)] shadow-[0_1px_2px_rgba(15,23,42,0.03)] transition-colors hover:border-[var(--subtle)] focus-visible:outline-none focus-visible:border-[var(--signal-bright)] focus-visible:ring-2 focus-visible:ring-[var(--signal-ring)] disabled:cursor-not-allowed disabled:opacity-50 cursor-pointer',
          open && 'border-[var(--signal-bright)] ring-2 ring-[var(--signal-ring)]',
          triggerClassName,
        )}
      >
        <span className={cn('truncate', !selectedOption && 'text-[var(--subtle)]')}>
          {displayLabel}
        </span>
        <ChevronDown
          aria-hidden="true"
          className={cn(
            'h-3.5 w-3.5 shrink-0 text-[var(--subtle)] transition-transform duration-150',
            open && 'rotate-180 text-[var(--signal-bright)]',
          )}
        />
      </button>

      {open && pos !== null && (
        <div
          ref={menuRef}
          role="listbox"
          style={{
            position: 'fixed',
            left: `${pos.left}px`,
            width: `${pos.width}px`,
            ...(pos.top !== undefined ? { top: `${pos.top}px` } : { bottom: `${pos.bottom}px` }),
          }}
          className="z-[100] max-h-60 overflow-y-auto rounded-[8px] border border-[var(--rule-strong)] bg-[var(--surface)] p-1 shadow-[0_12px_32px_-8px_rgba(15,23,42,0.18),0_4px_12px_-4px_rgba(15,23,42,0.08)]"
        >
          {options.map((opt, index) => {
            const isSelected = opt.value === value
            const isActive = index === activeIndex
            return (
              <button
                key={opt.value}
                type="button"
                role="option"
                data-draft-change
                aria-selected={isSelected}
                onMouseEnter={() => setActiveIndex(index)}
                onClick={() => selectValue(opt.value)}
                className={cn(
                  'ui-btn flex w-full items-center justify-between gap-2 rounded-[5px] border-0 bg-transparent px-2.5 py-1.5 text-left text-xs font-normal text-[var(--ink)] shadow-none transition-colors cursor-pointer',
                  isActive && 'bg-[var(--hover)]',
                  isSelected && 'bg-[var(--tint)] font-medium text-[var(--signal-text)]',
                )}
              >
                <span className="truncate">{opt.label}</span>
                {isSelected && (
                  <Check aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-[var(--signal-bright)]" />
                )}
              </button>
            )
          })}
        </div>
      )}
    </div>
  )
}
