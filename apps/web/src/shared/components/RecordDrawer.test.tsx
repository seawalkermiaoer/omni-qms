import { fireEvent, render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { describe, expect, it, vi } from 'vitest'
import { RecordDrawer } from './RecordDrawer'

describe('记录抽屉', () => {
  it('Tab 与 Shift Tab 在当前抽屉首尾回环，不进入后台', () => {
    const rects = vi.spyOn(HTMLElement.prototype, 'getClientRects').mockReturnValue([new DOMRect()] as unknown as DOMRectList)
    try {
      render(<><button>后台</button><RecordDrawer open onClose={() => {}} title="记录"><input aria-label="最后输入" /><button disabled>禁用</button><button tabIndex={-1}>不参与导航</button></RecordDrawer></>)
      const first = screen.getByRole('button', { name: '关闭抽屉' })
      const last = screen.getByRole('textbox', { name: '最后输入' })
      last.focus()
      fireEvent.keyDown(last, { key: 'Tab' })
      expect(first).toHaveFocus()
      fireEvent.keyDown(first, { key: 'Tab', shiftKey: true })
      expect(last).toHaveFocus()
    } finally {
      rects.mockRestore()
    }
  })

  it('未保存的修改关闭前需要确认，提交中不能关闭', async () => {
    const close = vi.fn()
    const view = render(<RecordDrawer open onClose={close} title="新增记录"><label>标题<input /></label></RecordDrawer>)
    await userEvent.type(screen.getByLabelText('标题'), '未保存')
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(close).not.toHaveBeenCalled()
    expect(screen.getByRole('alert')).toHaveTextContent('有未保存的修改')
    await userEvent.click(screen.getByRole('button', { name: '继续编辑' }))
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
    view.rerender(<RecordDrawer open busy onClose={close} title="新增记录"><label>标题<input /></label></RecordDrawer>)
    expect(screen.getByRole('button', { name: '关闭抽屉' })).toBeDisabled()
  })

  it('已显示关闭确认后开始提交，不能放弃修改或关闭抽屉', async () => {
    const close = vi.fn()
    const children = <label>标题<input /></label>
    const view = render(<RecordDrawer open onClose={close} title="新增记录">{children}</RecordDrawer>)
    await userEvent.type(screen.getByLabelText('标题'), '未保存')
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    view.rerender(<RecordDrawer open busy onClose={close} title="新增记录">{children}</RecordDrawer>)
    const discard = screen.getByRole('button', { name: '放弃修改并关闭' })
    expect(discard).toBeDisabled()
    expect(screen.getByRole('button', { name: '继续编辑' })).toBeDisabled()
    await userEvent.click(discard)
    expect(close).not.toHaveBeenCalled()
    view.rerender(<RecordDrawer open onClose={close} title="新增记录">{children}</RecordDrawer>)
    await userEvent.click(screen.getByRole('button', { name: '放弃修改并关闭' }))
    expect(close).toHaveBeenCalledOnce()
  })

  it('保存一个表单不能丢弃同抽屉里其他表单的修改', async () => {
    const close = vi.fn()
    render(<RecordDrawer open onClose={close} title="记录">
      <section data-draft-form><label>描述<input /></label></section>
      <section data-draft-form><label>流转原因<input /></label><button type="button" onClick={(event) => event.currentTarget.dispatchEvent(new CustomEvent('qms-draft-saved', { bubbles: true }))}>保存流转草稿</button></section>
    </RecordDrawer>)
    await userEvent.type(screen.getByLabelText('描述'), '尚未保存')
    await userEvent.type(screen.getByLabelText('流转原因'), '已保存')
    await userEvent.click(screen.getByRole('button', { name: '保存流转草稿' }))
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(close).not.toHaveBeenCalled()
    expect(screen.getByRole('alert')).toHaveTextContent('有未保存的修改')
  })

  it('正式提交仅清理对应表单的关闭保护，不误清其他表单', async () => {
    const close = vi.fn()
    render(<RecordDrawer open onClose={close} title="记录">
      <section data-draft-form><label>描述<input /></label></section>
      <section data-draft-form><label>流转原因<input /></label><button type="button" onClick={(event) => event.currentTarget.dispatchEvent(new CustomEvent('qms-form-submitted', { bubbles: true }))}>正式提交</button></section>
    </RecordDrawer>)
    await userEvent.type(screen.getByLabelText('流转原因'), '已提交')
    await userEvent.click(screen.getByRole('button', { name: '正式提交' }))
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(close).toHaveBeenCalledOnce()
    close.mockClear()
    await userEvent.type(screen.getByLabelText('描述'), '未保存')
    await userEvent.type(screen.getByLabelText('流转原因'), '再次提交')
    await userEvent.click(screen.getByRole('button', { name: '正式提交' }))
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(close).not.toHaveBeenCalled()
    expect(screen.getByRole('alert')).toHaveTextContent('有未保存的修改')
  })

  it('增加和删除表单行也属于未保存修改', async () => {
    const close = vi.fn()
    render(<RecordDrawer open onClose={close} title="记录"><section data-draft-form><button type="button" data-draft-change>增加证据行</button></section></RecordDrawer>)
    await userEvent.click(screen.getByRole('button', { name: '增加证据行' }))
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(close).not.toHaveBeenCalled()
  })

  it('嵌套抽屉卸载后恢复页面滚动', () => {
    document.body.style.overflow = 'auto'
    const view = render(<RecordDrawer open onClose={() => {}} title="记录"><RecordDrawer open onClose={() => {}} title="动作">内容</RecordDrawer></RecordDrawer>)
    expect(document.body.style.overflow).toBe('hidden')
    view.unmount()
    expect(document.body.style.overflow).toBe('auto')
    document.body.style.overflow = ''
  })

  it('默认不显示，打开后有名称、关闭入口与表单', async () => {
    const close = vi.fn()
    const view = render(<RecordDrawer open={false} onClose={close} title="新增记录"><label>标题<input /></label></RecordDrawer>)
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument()
    view.rerender(<RecordDrawer open onClose={close} title="新增记录"><label>标题<input /></label></RecordDrawer>)
    expect(screen.getByRole('dialog', { name: '新增记录' })).toBeInTheDocument()
    await userEvent.click(screen.getByRole('button', { name: '关闭抽屉' }))
    expect(close).toHaveBeenCalledOnce()
  })
})
