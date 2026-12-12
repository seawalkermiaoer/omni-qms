import { useEffect, useId, useRef, useState, type ReactNode } from 'react'
import { Maximize2, Minimize2, X } from 'lucide-react'
import { useTranslation } from '@/shared/i18n'
import { Button } from '@/components/ui/button'

let openDrawers = 0
let originalOverflow = ''

export interface RecordDrawerProps {
  open: boolean
  onClose(): void
  title: string
  children: ReactNode
  busy?: boolean
}

export function RecordDrawer({ open, onClose, title, children, busy = false }: RecordDrawerProps) {
  const { t } = useTranslation()
  const titleId = useId()
  const ref = useRef<HTMLDialogElement>(null)
  const dirty = useRef(new Set<Element>())
  const [confirmClose, setConfirmClose] = useState(false)
  const [expanded, setExpanded] = useState(false)
  useEffect(() => {
    if (!open || !ref.current) return
    const dialog = ref.current
    const trigger = document.activeElement instanceof HTMLElement ? document.activeElement : null
    if (openDrawers === 0) originalOverflow = document.body.style.overflow
    openDrawers += 1
    document.body.style.overflow = 'hidden'
    dirty.current.clear()
    setConfirmClose(false)
    setExpanded(false)
    if (typeof dialog.showModal === 'function') dialog.showModal()
    else dialog.setAttribute('open', '')
    const saved = (event: Event) => {
      if (!(event.target instanceof Element) || event.target.closest('dialog') !== dialog) return
      const group = event.target instanceof Element ? event.target.closest('[data-draft-form]') : null
      dirty.current.delete(group ?? dialog)
      if (dirty.current.size === 0) setConfirmClose(false)
    }
    dialog.addEventListener('qms-draft-saved', saved)
    dialog.addEventListener('qms-form-submitted', saved)
    return () => {
      dialog.removeEventListener('qms-draft-saved', saved)
      dialog.removeEventListener('qms-form-submitted', saved)
      if (typeof dialog.close === 'function') dialog.close()
      openDrawers -= 1
      if (openDrawers === 0) document.body.style.overflow = originalOverflow
      if (trigger?.isConnected) trigger.focus({ preventScroll: true })
    }
  }, [open])
  if (!open) return null
  function requestClose() {
    if (busy) return
    for (const group of dirty.current) if (!group.isConnected) dirty.current.delete(group)
    if (dirty.current.size > 0) setConfirmClose(true)
    else onClose()
  }
  function markDirty(target: EventTarget) {
    if (!(target instanceof Element) || !ref.current || target.closest('dialog') !== ref.current) return
    dirty.current.add(target.closest('[data-draft-form]') ?? ref.current)
  }
  return (
    <dialog ref={ref} className={`record-drawer${expanded ? ' is-expanded' : ''}`} aria-labelledby={titleId} aria-modal="true"
      onChangeCapture={(event) => markDirty(event.target)}
      onClickCapture={(event) => {
        if (event.target instanceof Element && event.target.closest('[data-draft-change]')) markDirty(event.target)
      }}
      onKeyDown={(event) => {
        if (event.key !== 'Tab' || event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey
          || !(event.target instanceof Element) || event.target.closest('dialog') !== event.currentTarget) return
        const dialog = event.currentTarget
        const controls = [...dialog.querySelectorAll<HTMLElement>('a[href], button, input, select, textarea, [tabindex]')]
          .filter((element) => element.tabIndex >= 0 && !element.matches(':disabled')
            && element.getClientRects().length > 0 && element.closest('dialog') === dialog)
        const first = controls[0]
        const last = controls.at(-1)
        if (event.shiftKey && document.activeElement === first && last) {
          event.preventDefault()
          last.focus()
        } else if (!event.shiftKey && document.activeElement === last && first) {
          event.preventDefault()
          first.focus()
        }
      }}
      onCancel={(event) => { event.preventDefault(); requestClose() }}
      onClick={(event) => { if (event.target === event.currentTarget) {
        const rect = event.currentTarget.getBoundingClientRect()
        if (event.clientX < rect.left || event.clientX > rect.right || event.clientY < rect.top || event.clientY > rect.bottom) requestClose()
      } }}>
      <header className="record-drawer-header">
        <div className="min-w-0 flex-1">
          <p className="eyebrow">{t('records.workspace')}</p>
          <h2 id={titleId}>{title}</h2>
        </div>
        <div className="drawer-header-actions">
          <Button
            className="drawer-close"
            type="button"
            variant="outline"
            size="icon"
            aria-label={t('records.close')}
            disabled={busy}
            onClick={requestClose}
          >
            <X aria-hidden="true" className="h-4 w-4" />
          </Button>
          <Button
            className="drawer-expand"
            type="button"
            variant="outline"
            size="icon"
            disabled={busy}
            aria-label={t(expanded ? 'records.restoreDrawer' : 'records.expandDrawer')}
            title={t(expanded ? 'records.restoreDrawer' : 'records.expandDrawer')}
            aria-pressed={expanded}
            onClick={() => setExpanded((current) => !current)}
          >
            {expanded ? (
              <Minimize2 aria-hidden="true" className="h-3.5 w-3.5" />
            ) : (
              <Maximize2 aria-hidden="true" className="h-3.5 w-3.5" />
            )}
          </Button>
        </div>
      </header>
      {confirmClose && <div className="drawer-close-confirm" role="alert">
        <p>{t('records.unsaved')}</p>
        <div className="flex flex-wrap gap-2">
          <Button type="button" variant="outline" size="xs" disabled={busy} onClick={() => setConfirmClose(false)}>{t('records.keepEditing')}</Button>
          <Button type="button" variant="destructive" size="xs" disabled={busy} onClick={() => { if (!busy) onClose() }}>{t('records.discardChanges')}</Button>
        </div>
      </div>}
      <div className="record-drawer-body">{children}</div>
    </dialog>
  )
}
