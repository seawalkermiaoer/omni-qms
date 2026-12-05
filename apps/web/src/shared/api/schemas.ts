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
})

export type Actor = z.infer<typeof actorSchema>

export const loginResponseSchema = z.object({
  token: z.string().min(1),
  actor: actorSchema,
})

export type LoginResponse = z.infer<typeof loginResponseSchema>

export const meResponseSchema = z.object({ actor: actorSchema })
