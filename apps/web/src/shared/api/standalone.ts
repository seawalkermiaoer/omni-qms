import { z } from 'zod'
import type { ApiClient } from './client'
import { brandingSchema, loginResponseSchema } from './schemas'

export const bootstrapSchema = z.object({
  single_tenant: z.boolean(), company_name: z.string().nullable(), branding: brandingSchema,
  sso_providers: z.array(z.object({ provider: z.string(), display_name: z.string(), authorize_url: z.string() })),
})
export const siteSchema = z.object({ id: z.string(), code: z.string(), name: z.string(), short_name: z.string().nullable(), status: z.enum(['ACTIVE', 'INACTIVE']) })
export const identitySchema = z.object({ provider: z.string(), external_subject: z.string(), bound_by: z.string() })
export const adminActorSchema = z.object({
  id: z.string(), kind: z.string(), display_name: z.string(), email: z.string().nullable(), max_gate: z.string(),
  roles: z.array(z.string()), site_scope: z.array(z.string()), allowed_source_systems: z.array(z.string()),
  active: z.boolean(), has_login_password: z.boolean(), has_signing_password: z.boolean(), external_identities: z.array(identitySchema),
})
export const providerSchema = z.object({
  provider: z.string(), enabled: z.boolean(), display_name: z.string(), client_id: z.string(), has_secret: z.boolean(),
  corp_id: z.string().nullable(), agent_id: z.string().nullable(), callback_url: z.string(), extra_config: z.record(z.string(), z.unknown()),
})
export type Branding = z.infer<typeof brandingSchema>
export type Site = z.infer<typeof siteSchema>
export type AdminActor = z.infer<typeof adminActorSchema>
export type SsoProvider = z.infer<typeof providerSchema>

export function createStandaloneApi(client: ApiClient) {
  const write = (path: string, method: 'POST' | 'PUT' | 'PATCH' | 'DELETE', body?: unknown) =>
    client.request(path, { method, body, idempotencyKey: crypto.randomUUID(), schema: z.unknown() })
  return {
    bootstrap: () => client.request('/api/v1/platform/bootstrap', { method: 'GET', schema: bootstrapSchema }),
    sites: () => client.request('/api/v1/sites', { method: 'GET', schema: z.object({ items: z.array(siteSchema) }) }),
    adminSites: () => client.request('/api/v1/admin/sites', { method: 'GET', schema: z.object({ items: z.array(siteSchema) }) }),
    branding: () => client.request('/api/v1/admin/branding', { method: 'GET', schema: brandingSchema }),
    actors: () => client.request('/api/v1/admin/actors', { method: 'GET', schema: z.object({ items: z.array(adminActorSchema) }) }),
    providers: () => client.request('/api/v1/admin/sso/providers', { method: 'GET', schema: z.object({ items: z.array(providerSchema), encryption_ready: z.boolean() }) }),
    updateBranding: (body: Branding) => write('/api/v1/admin/branding', 'PUT', body),
    createSite: (body: unknown) => write('/api/v1/admin/sites', 'POST', body),
    updateSite: (id: string, body: unknown) => write(`/api/v1/admin/sites/${encodeURIComponent(id)}`, 'PATCH', body),
    createActor: (body: unknown) => write('/api/v1/admin/actors', 'POST', body),
    updateActor: (id: string, body: unknown) => write(`/api/v1/admin/actors/${encodeURIComponent(id)}`, 'PATCH', body),
    bindIdentity: (id: string, body: unknown) => write(`/api/v1/admin/actors/${encodeURIComponent(id)}/external-identities`, 'POST', body),
    unbindIdentity: (id: string, provider: string) => write(`/api/v1/admin/actors/${encodeURIComponent(id)}/external-identities/${encodeURIComponent(provider)}`, 'DELETE'),
    updateProvider: (provider: string, body: unknown) => write(`/api/v1/admin/sso/providers/${encodeURIComponent(provider)}`, 'PUT', body),
    setSigningPassword: (body: unknown) => write('/api/v1/auth/signing-password', 'PUT', body),
    logout: () => write('/api/v1/auth/logout', 'POST'),
    exchange: (ticket: string) => client.request('/api/v1/auth/sso/exchange', { method: 'POST', body: { ticket }, schema: loginResponseSchema }),
  }
}
export type StandaloneApi = ReturnType<typeof createStandaloneApi>
