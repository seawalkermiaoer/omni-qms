import { describe, expect, it, vi } from 'vitest'
import { act, render, screen, waitFor } from '@testing-library/react'
import userEvent from '@testing-library/user-event'
import { i18n } from '@/shared/i18n'
import { LoginForm } from './LoginForm'

const companyName = 'Synthetic Tenant A (development only)'

describe('LoginForm', () => {
  it('renders an accessible company field without a default company', () => {
    render(<LoginForm onSubmit={vi.fn()} />)

    expect(screen.getByRole('textbox', { name: '企业名称' })).toHaveValue('')
    expect(screen.getByLabelText('企业名称')).toHaveAttribute('autocomplete', 'organization')
    expect(screen.getByLabelText('企业名称')).toBeRequired()
  })

  it.each(['', '   '])('rejects a missing or blank company (%j) before calling the API', async (company) => {
    const onSubmit = vi.fn()
    const user = userEvent.setup()
    render(<LoginForm onSubmit={onSubmit} />)

    if (company) await user.type(screen.getByLabelText('企业名称'), company)
    await user.type(screen.getByLabelText('邮箱'), 'qa@example.test')
    await user.type(screen.getByLabelText('密码'), 'QaPass123!')
    await user.click(screen.getByRole('button', { name: '登录质量工作台' }))

    expect(await screen.findByRole('alert')).toHaveTextContent('请输入企业名称')
    expect(screen.getByLabelText('企业名称')).toHaveAttribute('aria-invalid', 'true')
    expect(screen.getByLabelText('企业名称')).toHaveAccessibleDescription('请输入企业名称')
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('rejects an invalid email before calling the API', async () => {
    const onSubmit = vi.fn()
    const user = userEvent.setup()
    render(<LoginForm onSubmit={onSubmit} />)

    await user.type(screen.getByLabelText('企业名称'), companyName)
    await user.type(screen.getByLabelText('邮箱'), 'not-an-email')
    await user.type(screen.getByLabelText('密码'), 'short')
    await user.click(screen.getByRole('button', { name: '登录质量工作台' }))

    expect(await screen.findByText('请输入有效邮箱')).toBeInTheDocument()
    expect(screen.getByText('密码至少 8 位')).toBeInTheDocument()
    expect(onSubmit).not.toHaveBeenCalled()
  })

  it('submits trimmed company and email without changing the password', async () => {
    const onSubmit = vi.fn()
    const user = userEvent.setup()
    render(<LoginForm onSubmit={onSubmit} />)

    await user.type(screen.getByLabelText('企业名称'), `  ${companyName}  `)
    await user.type(screen.getByLabelText('邮箱'), '  qa@example.test  ')
    await user.type(screen.getByLabelText('密码'), ' QaPass123! ')
    await user.click(screen.getByRole('button', { name: '登录质量工作台' }))

    expect(onSubmit).toHaveBeenCalledWith({
      company_name: companyName, email: 'qa@example.test', password: ' QaPass123! ',
    })
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
  })

  it('switches company label and validation errors between Chinese and English without losing input', async () => {
    const user = userEvent.setup()
    render(<LoginForm onSubmit={vi.fn()} />)
    await user.type(screen.getByLabelText('企业名称'), '   ')
    await user.type(screen.getByLabelText('邮箱'), 'not-an-email')
    await user.click(screen.getByRole('button', { name: '登录质量工作台' }))
    expect(screen.getByText('请输入企业名称')).toBeInTheDocument()

    await act(async () => { await i18n.changeLanguage('en') })
    expect(screen.getByRole('textbox', { name: 'Company name' })).toHaveValue('   ')
    expect(screen.getByLabelText('Email')).toHaveValue('not-an-email')
    expect(screen.getByLabelText('Company name')).toHaveAccessibleDescription('Enter your company name')
    expect(screen.getByText('Enter a valid email address')).toBeInTheDocument()
    expect(screen.getByText('Password must contain at least 8 characters')).toBeInTheDocument()

    await act(async () => { await i18n.changeLanguage('zh-CN') })
    expect(screen.getByLabelText('企业名称')).toHaveAccessibleDescription('请输入企业名称')
  })

  it('clears validation errors after correction and keeps the button pending until submit settles', async () => {
    let resolveSubmit!: () => void
    const onSubmit = vi.fn(() => new Promise<void>((resolve) => { resolveSubmit = resolve }))
    const user = userEvent.setup()
    render(<LoginForm onSubmit={onSubmit} />)
    const button = screen.getByRole('button', { name: '登录质量工作台' })
    await user.click(button)
    expect(screen.getByText('请输入企业名称')).toBeInTheDocument()

    await user.type(screen.getByLabelText('企业名称'), companyName)
    await user.type(screen.getByLabelText('邮箱'), 'qa@example.test')
    await user.type(screen.getByLabelText('密码'), 'QaPass123!')
    await user.click(button)
    expect(screen.queryByRole('alert')).not.toBeInTheDocument()
    expect(button).toBeDisabled()
    expect(button).toHaveAttribute('aria-busy', 'true')
    await user.click(button)
    expect(onSubmit).toHaveBeenCalledTimes(1)

    await act(async () => { resolveSubmit() })
    await waitFor(() => expect(button).toBeEnabled())
    expect(button).toHaveAttribute('aria-busy', 'false')
  })
})
