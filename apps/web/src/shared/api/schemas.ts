import { z } from 'zod'

export const actorTypeSchema = z.enum(['HUMAN', 'AGENT', 'SYSTEM'])

export const actorSchema = z.object({
  id: z.string(),
  tenant_id: z.string(),
  kind: actorTypeSchema,
  display_name: z.string(),
  roles: z.array(z.string()).default([]),
  max_gate: z.string(),
  allowed_source_systems: z.array(z.string()).default([]),
  branding: z.object({ display_name: z.string().nullable().optional(), short_name: z.string().nullable().optional(), subtitle: z.string().nullable().optional(), logo_badge: z.string().nullable().optional() }).optional(),
  site_scope: z.array(z.string()).optional(),
  is_tenant_admin: z.boolean().optional(),
  has_signing_password: z.boolean().optional(),
  has_login_password: z.boolean().optional(),
  auth_method: z.string().optional(),
})

export type Actor = z.infer<typeof actorSchema>

export const loginResponseSchema = z.object({
  token: z.string().min(1),
  actor: actorSchema,
})

export type LoginResponse = z.infer<typeof loginResponseSchema>

export const brandingSchema = z.object({
  display_name: z.string().nullable().optional(),
  short_name: z.string().nullable().optional(),
  subtitle: z.string().nullable().optional(),
  logo_badge: z.string().nullable().optional(),
})

export const meResponseSchema = z.object({
  actor: actorSchema,
  branding: brandingSchema.optional(),
  site_scope: z.array(z.string()).optional(),
  is_tenant_admin: z.boolean().optional(),
  has_signing_password: z.boolean().optional(),
  has_login_password: z.boolean().optional(),
  auth_method: z.string().optional(),
})
