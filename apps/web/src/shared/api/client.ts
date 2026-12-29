import { z } from 'zod'
import type { ApiErrorBody } from '@/shared/types'

const errorSchema = z.object({
  code: z.string(),
  message: z.string(),
  details: z.unknown().optional(),
  request_id: z.string(),
})

export class ApiError extends Error {
  readonly code: string
  readonly status: number
  readonly requestId: string
  readonly details: unknown

  constructor(status: number, body: ApiErrorBody) {
    super(body.message)
    this.name = 'ApiError'
    this.code = body.code
    this.status = status
    this.requestId = body.request_id
    this.details = body.details
  }
}

export interface RequestOptions<T> {
  method: 'GET' | 'POST' | 'PATCH' | 'PUT' | 'DELETE'
  body?: unknown
  idempotencyKey?: string
  ifMatch?: string
  schema?: z.ZodType<T>
  signal?: AbortSignal
}

export interface ApiClientOptions {
  baseUrl: string
  getToken: () => string | null
  fetchImpl?: typeof fetch
}

export interface ApiClient {
  request<T>(path: string, options: RequestOptions<T> & { schema: z.ZodType<T> }): Promise<T>
  request(path: string, options: RequestOptions<never>): Promise<never>
}

export function createApiClient({ baseUrl, getToken, fetchImpl = fetch }: ApiClientOptions): ApiClient {
  async function request<T>(path: string, options: RequestOptions<T>): Promise<T> {
    const headers = new Headers()
    const token = getToken()
    if (token) headers.set('Authorization', `Bearer ${token}`)
    if (options.idempotencyKey) headers.set('Idempotency-Key', options.idempotencyKey)
    if (options.ifMatch) headers.set('If-Match', options.ifMatch)
    if (options.body !== undefined) headers.set('Content-Type', 'application/json')

    const init: RequestInit = { method: options.method, headers }
    if (options.body !== undefined) init.body = JSON.stringify(options.body)
    if (options.signal !== undefined) init.signal = options.signal
    const response = await fetchImpl(`${baseUrl}${path}`, init)

    const text = await response.text()
    const data: unknown = text ? JSON.parse(text) : null

    if (!response.ok) {
      const parsedError = errorSchema.safeParse(data)
      if (!parsedError.success) {
        throw new ApiError(response.status, {
          code: 'INVALID_ERROR_ENVELOPE',
          message: `请求失败（HTTP ${response.status}）`,
          request_id: response.headers.get('x-request-id') ?? 'unknown',
        })
      }
      if (parsedError.data.code === 'SIGNING_PASSWORD_NOT_SET' && typeof window !== 'undefined') {
        window.dispatchEvent(new Event('qms:signing-password-required'))
      }
      throw new ApiError(response.status, parsedError.data)
    }

    if (!options.schema) throw new Error('成功响应必须提供 Zod 契约')
    const parsed = options.schema.safeParse(data)
    if (!parsed.success) throw new Error('errors.contract')
    return parsed.data
  }

  return { request } as ApiClient
}
