import { Save, Trash2 } from 'lucide-react'
import type { DraftController } from '@/shared/lib/useDraftState'
import { useTranslation } from '@/shared/i18n'
import { Button } from '@/components/ui/button'

export function DraftActions({ draft, busy = false }: { draft: DraftController; busy?: boolean }) {
  const { t } = useTranslation()
  return (
    <div className="draft-actions">
      <div className="draft-actions-buttons">
        <Button
          type="button"
          variant="outline"
          size="sm"
          className="secondary-button"
          disabled={busy}
          onClick={(event) => {
            if (draft.save()) event.currentTarget.dispatchEvent(new CustomEvent('qms-draft-saved', { bubbles: true }))
          }}
        >
          <Save aria-hidden="true" className="h-3.5 w-3.5" />
          {t('records.saveDraft')}
        </Button>
        {draft.hasDraft && (
          <Button
            type="button"
            variant="ghost"
            size="sm"
            className="text-button"
            disabled={busy}
            onClick={() => draft.clear()}
          >
            <Trash2 aria-hidden="true" className="h-3.5 w-3.5" />
            {t('records.deleteDraft')}
          </Button>
        )}
      </div>
      <p role={draft.status === 'error' ? 'alert' : 'status'}>
        {t(draft.status === 'saved' ? 'records.draftSaved' : draft.status === 'error' ? 'records.draftError' : draft.hasDraft ? 'records.draftRestored' : 'records.draftHint')}
      </p>
    </div>
  )
}
