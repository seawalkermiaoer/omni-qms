import type { ApiClient } from './client'
import {
  loginResponseSchema,
  meResponseSchema,
  type Actor,
  type LoginResponse,
} from './schemas'
import type { LoginCredentials } from '@/features/auth/LoginForm'

export interface QmsApi {
  login(credentials: LoginCredentials): Promise<LoginResponse>
  me(): Promise<Actor>
}

export function createQmsApi(client: ApiClient): QmsApi {
  return {
    login: (credentials) =>
      client.request('/api/v1/auth/login', {
        method: 'POST',
        body: credentials,
        schema: loginResponseSchema,
      }),
    me: async () => {
      const body = await client.request('/api/v1/auth/me', {
        method: 'GET',
        schema: meResponseSchema,
      })
      return { ...body.actor, branding: body.branding, site_scope: body.site_scope,
        is_tenant_admin: body.is_tenant_admin, has_signing_password: body.has_signing_password,
        has_login_password: body.has_login_password, auth_method: body.auth_method }
    },
  }
}
