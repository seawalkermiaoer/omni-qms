import { useEffect, useId, useRef, useState, type ReactNode } from 'react'
import { useTranslation } from '@/shared/i18n'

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
  useEffect(() => {
    if (!open || !ref.current) return
    const dialog = ref.current
    const trigger = document.activeElement instanceof HTMLElement ? document.activeElement : null
    if (openDrawers === 0) originalOverflow = document.body.style.overflow
    openDrawers += 1
    document.body.style.overflow = 'hidden'
    dirty.current.clear()
    setConfirmClose(false)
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
    <dialog ref={ref} className="record-drawer" aria-labelledby={titleId} aria-modal="true"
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
        <div><p className="eyebrow">{t('records.workspace')}</p><h2 id={titleId}>{title}</h2></div>
        <button className="drawer-close" type="button" aria-label={t('records.close')} disabled={busy} onClick={requestClose}>
          <svg aria-hidden="true" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8"><path d="m6 6 12 12M18 6 6 18" /></svg>
        </button>
      </header>
      {confirmClose && <div className="drawer-close-confirm" role="alert">
        <p>{t('records.unsaved')}</p>
        <button type="button" className="secondary-button" disabled={busy} onClick={() => setConfirmClose(false)}>{t('records.keepEditing')}</button>
        <button type="button" className="secondary-button" disabled={busy} onClick={() => { if (!busy) onClose() }}>{t('records.discardChanges')}</button>
      </div>}
      <div className="record-drawer-body">{children}</div>
    </dialog>
  )
}
