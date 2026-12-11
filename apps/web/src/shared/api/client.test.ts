import { describe, expect, it, vi } from 'vitest'
import { z } from 'zod'
import { ApiError, createApiClient } from './client'
import { createQmsApi } from './qms'

const eventSchema = z.object({ id: z.string(), status: z.string() })

describe('API client', () => {
  it('sends company name with email and password in the login JSON body', async () => {
    const credentials = {
      company_name: 'Synthetic Tenant A (development only)', email: 'qa@example.test', password: 'QaPass123!',
    }
    const fetchImpl = vi.fn<typeof fetch>().mockResolvedValue(new Response(JSON.stringify({
      token: 'session-token',
      actor: { id: 'actor-qa', tenant_id: 'tenant-a', kind: 'HUMAN', display_name: 'QA', max_gate: 'G3' },
    }), { status: 200 }))
    const api = createQmsApi(createApiClient({ baseUrl: '', getToken: () => null, fetchImpl }))

    await api.login(credentials)

    expect(fetchImpl.mock.calls[0]?.[0]).toBe('/api/v1/auth/login')
    expect(JSON.parse(String(fetchImpl.mock.calls[0]?.[1]?.body))).toEqual(credentials)
  })

  it('sends the server session token and a stable idempotency key', async () => {
    const fetchImpl = vi.fn<typeof fetch>().mockResolvedValue(
      new Response(JSON.stringify({ id: 'event-1', status: 'AI_DRAFTED' }), {
        status: 201,
        headers: { 'Content-Type': 'application/json' },
      }),
    )
    const client = createApiClient({ baseUrl: '', getToken: () => 'session-token', fetchImpl })

    const result = await client.request('/api/v1/events/drafts', {
      method: 'POST',
      idempotencyKey: 'draft-1',
      body: { title: 'CCP 越限' },
      schema: eventSchema,
    })

    expect(result).toEqual({ id: 'event-1', status: 'AI_DRAFTED' })
    const [, init] = fetchImpl.mock.calls[0] ?? []
    const headers = new Headers(init?.headers)
    expect(headers.get('Authorization')).toBe('Bearer session-token')
    expect(headers.get('Idempotency-Key')).toBe('draft-1')
    expect(headers.get('Content-Type')).toBe('application/json')
  })

  it('turns the backend error envelope into a typed ApiError', async () => {
    const fetchImpl = vi.fn<typeof fetch>().mockResolvedValue(
      new Response(
        JSON.stringify({
          code: 'G3_AGENT_ESIGN_FORBIDDEN',
          message: 'Agent 不得签署',
          details: { gate: 'G3' },
          request_id: 'req-1',
        }),
        { status: 403, headers: { 'Content-Type': 'application/json' } },
      ),
    )
    const client = createApiClient({ baseUrl: '', getToken: () => null, fetchImpl })

    await expect(client.request('/api/v1/events/event-1/esign', { method: 'POST', body: {} })).rejects.toMatchObject({
      name: 'ApiError',
      code: 'G3_AGENT_ESIGN_FORBIDDEN',
      status: 403,
      requestId: 'req-1',
    } satisfies Partial<ApiError>)
  })

  it('rejects a successful response that violates the contract', async () => {
    const fetchImpl = vi.fn<typeof fetch>().mockResolvedValue(
      new Response(JSON.stringify({ id: 42 }), {
        status: 200,
        headers: { 'Content-Type': 'application/json' },
      }),
    )
    const client = createApiClient({ baseUrl: '', getToken: () => null, fetchImpl })

    await expect(
      client.request('/api/v1/events/event-1', { method: 'GET', schema: eventSchema }),
    ).rejects.toThrow('errors.contract')
  })
})
