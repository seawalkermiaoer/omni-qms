import type { DraftController } from '@/shared/lib/useDraftState'
import { useTranslation } from '@/shared/i18n'

export function DraftActions({ draft, busy = false }: { draft: DraftController; busy?: boolean }) {
  const { t } = useTranslation()
  return (
    <div className="draft-actions">
      <div className="draft-actions-buttons">
        <button type="button" className="secondary-button" disabled={busy} onClick={(event) => {
          if (draft.save()) event.currentTarget.dispatchEvent(new CustomEvent('qms-draft-saved', { bubbles: true }))
        }}>{t('records.saveDraft')}</button>
        {draft.hasDraft && <button type="button" className="text-button" disabled={busy} onClick={() => draft.clear()}>{t('records.deleteDraft')}</button>}
      </div>
      <p role={draft.status === 'error' ? 'alert' : 'status'}>
        {t(draft.status === 'saved' ? 'records.draftSaved' : draft.status === 'error' ? 'records.draftError' : draft.hasDraft ? 'records.draftRestored' : 'records.draftHint')}
      </p>
    </div>
  )
}
