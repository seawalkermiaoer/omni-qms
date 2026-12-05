import { describe, expect, it, vi } from 'vitest'
import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { ErrorBoundary } from '@/shared/components/ErrorBoundary'

function Boom({ explode }: { explode: boolean }) {
  if (explode) throw new Error('渲染失败')
  return <p>正常内容</p>
}

describe('错误边界', () => {
  it('子组件正常时透传渲染', () => {
    render(
      <ErrorBoundary>
        <Boom explode={false} />
      </ErrorBoundary>,
    )

    expect(screen.getByText('正常内容')).toBeInTheDocument()
  })

  it('捕获渲染异常并展示可读信息', () => {
    const spy = vi.spyOn(console, 'error').mockImplementation(() => {})
    render(
      <ErrorBoundary>
        <Boom explode />
      </ErrorBoundary>,
    )

    expect(screen.getByRole('alert')).toHaveTextContent('渲染失败')
    spy.mockRestore()
  })

  it('点击重试后重新渲染子组件', async () => {
    const spy = vi.spyOn(console, 'error').mockImplementation(() => {})
    let explode = true
    function Toggle() {
      if (explode) throw new Error('渲染失败')
      return <p>恢复成功</p>
    }

    render(
      <ErrorBoundary>
        <Toggle />
      </ErrorBoundary>,
    )

    explode = false
    await userEvent.click(screen.getByRole('button', { name: '重试' }))

    expect(screen.getByText('恢复成功')).toBeInTheDocument()
    spy.mockRestore()
  })
})
