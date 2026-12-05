import { describe, expect, it, vi } from 'vitest'
import { render, screen } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { LoginForm } from './LoginForm'

describe('LoginForm', () => {
  it('rejects an invalid email before calling the API', async () => {
    const onSubmit = vi.fn()
    const user = userEvent.setup()
    render(<LoginForm onSubmit={onSubmit} />)

    await user.type(screen.getByLabelText('邮箱'), 'not-an-email')
    await user.type(screen.getByLabelText('密码'), 'short')
    await user.click(screen.getByRole('button', { name: '登录质量工作台' }))

    expect(await screen.findByText('请输入有效邮箱')).toBeInTheDocument()
    expect(screen.getByText('密码至少 8 位')).toBeInTheDocument()
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('submits valid credentials', async () => {
    const onSubmit = vi.fn()
    const user = userEvent.setup()
    render(<LoginForm onSubmit={onSubmit} />)

    await user.type(screen.getByLabelText('邮箱'), 'qa@example.test')
    await user.type(screen.getByLabelText('密码'), 'QaPass123!')
    await user.click(screen.getByRole('button', { name: '登录质量工作台' }))

    expect(onSubmit).toHaveBeenCalledWith({ email: 'qa@example.test', password: 'QaPass123!' })
  })
})
