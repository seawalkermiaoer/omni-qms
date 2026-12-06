import { useState } from 'react'
import { describe, expect, it } from 'vitest'
import { act, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { EvidenceRefRows, toEvidenceRefs } from '@/shared/components/EvidenceRefRows'
import { i18n } from '@/shared/i18n'

function EvidenceEditor() {
  const [rows, setRows] = useState([
    { refType: 'SOURCE_RECORD_VERSION', refId: '原始证据 <001>', version: 'v1.0' },
  ])
  return <EvidenceRefRows labelPrefix="Evidence" rows={rows} onChange={setRows} />
}

describe('EvidenceRefRows localization', () => {
  it('switches table and aria labels without translating evidence values', async () => {
    render(<EvidenceEditor />)
    expect(screen.getByRole('columnheader', { name: '类型' })).toBeInTheDocument()
    expect(screen.getByLabelText('Evidence编号 1')).toHaveValue('原始证据 <001>')
    expect(screen.getByRole('button', { name: '移除Evidence 1' })).toBeDisabled()

    await act(async () => { await i18n.changeLanguage('en') })
    expect(screen.getByRole('columnheader', { name: 'Type' })).toBeInTheDocument()
    expect(screen.getByLabelText('Evidence ID 1')).toHaveValue('原始证据 <001>')
    expect(screen.getByLabelText('Evidence version 1')).toHaveValue('v1.0')
    expect(screen.getByRole('option', { name: 'Source record version' })).toHaveValue('SOURCE_RECORD_VERSION')
    expect(screen.getByRole('button', { name: 'Remove Evidence 1' })).toBeDisabled()

    await userEvent.selectOptions(screen.getByLabelText('Evidence type 1'), 'CONTROLLED_DOCUMENT')
    expect(screen.getByLabelText('Evidence type 1')).toHaveValue('CONTROLLED_DOCUMENT')
    await userEvent.click(screen.getByRole('button', { name: 'Add Evidence' }))
    expect(screen.getByLabelText('Evidence ID 2')).toHaveValue('')
    expect(screen.getByLabelText('Evidence type 2')).toHaveValue('SOURCE_RECORD_VERSION')
    await userEvent.click(screen.getByRole('button', { name: 'Remove Evidence 2' }))
    expect(screen.queryByLabelText('Evidence ID 2')).not.toBeInTheDocument()
    expect(screen.getByLabelText('Evidence ID 1')).toHaveValue('原始证据 <001>')
  })

  it('retains the same evidence conversion and validation in either language', async () => {
    const row = { refType: 'CONTROLLED_DOCUMENT', refId: ' 原始证据 <001> ', version: ' 1.0 ' }
    const rows = [row]
    const expected = [{ refType: 'CONTROLLED_DOCUMENT', refId: '原始证据 <001>', version: '1.0' }]
    expect(toEvidenceRefs(rows)).toEqual(expected)
    await i18n.changeLanguage('en')
    expect(toEvidenceRefs(rows)).toEqual(expected)
    expect(toEvidenceRefs([])).toBeNull()
    expect(toEvidenceRefs([{ ...row, refId: '' }])).toBeNull()
    expect(toEvidenceRefs([{ ...row, version: ' ' }])).toBeNull()
  })
})
