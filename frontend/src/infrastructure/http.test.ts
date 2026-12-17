import { describe, expect, it, vi } from 'vitest'

import { ApiError } from '@/domain/errors'
import { HttpClient } from './http'

const json = (status: number, body: unknown, headers: Record<string, string> = {}) =>
  new Response(JSON.stringify(body), { status, headers: { 'Content-Type': 'application/json', ...headers } })

describe('HttpClient', () => {
  it('refreshes once on 401 and retries with the new token', async () => {
    const seen: Array<string | null> = []
    const fetch = vi.fn(async (url: string | URL | Request, init?: RequestInit) => {
      const u = String(url)
      if (u.endsWith('/api/v1/auth/refresh')) return json(200, { access_token: 'fresh', expires_in: 600, user: { id: 'u' } })
      const auth = (init?.headers as Record<string, string>).Authorization ?? null
      seen.push(auth)
      return auth === 'Bearer fresh' ? json(200, { ok: true }) : json(401, { detail: 'expired' })
    })
    const http = new HttpClient('', 'tab-1', fetch as typeof globalThis.fetch, undefined)
    http.setToken('stale')
    await expect(http.request('GET', '/api/v1/me')).resolves.toEqual({ ok: true })
    expect(seen).toEqual(['Bearer stale', 'Bearer fresh'])
  })

  it('shares one refresh between concurrent requests', async () => {
    let refreshes = 0
    const fetch = vi.fn(async (url: string | URL | Request, init?: RequestInit) => {
      if (String(url).endsWith('/refresh')) {
        refreshes++
        await new Promise((r) => setTimeout(r, 10))
        return json(200, { access_token: 'fresh', expires_in: 600, user: { id: 'u' } })
      }
      const auth = (init?.headers as Record<string, string>).Authorization
      return auth === 'Bearer fresh' ? json(200, 1) : json(401, {})
    })
    const http = new HttpClient('', 'tab-1', fetch as typeof globalThis.fetch, undefined)
    await Promise.all([1, 2, 3].map(() => http.request('GET', '/api/v1/entries')))
    expect(refreshes).toBe(1)
  })

  it('reports expiry and maps problem+json to ApiError', async () => {
    const fetch = vi.fn(async (url: string | URL | Request) =>
      String(url).endsWith('/refresh')
        ? json(401, { detail: 'nope' })
        : json(401, { detail: 'authentication required' }),
    )
    const http = new HttpClient('', 'tab-1', fetch as typeof globalThis.fetch, undefined)
    const expired = vi.fn()
    http.onExpired(expired)
    const err = await http.request('GET', '/api/v1/me').catch((e: unknown) => e)
    expect(err).toBeInstanceOf(ApiError)
    expect((err as ApiError).status).toBe(401)
    expect(expired).toHaveBeenCalledOnce()

    const limited = new HttpClient('', 't', (async () => json(429, { detail: 'too many requests' }, { 'Retry-After': '30' })) as typeof globalThis.fetch, undefined)
    const e2 = (await limited.request('POST', '/api/v1/auth/login', {}).catch((e: unknown) => e)) as ApiError
    expect([e2.status, e2.message, e2.retryAfter]).toEqual([429, 'too many requests', 30])
  })

  it('sends the client id so realtime echoes can be ignored', async () => {
    const fetch = vi.fn(async () => new Response(null, { status: 204 }))
    await new HttpClient('https://api.example', 'tab-9', fetch as typeof globalThis.fetch, undefined).request('DELETE', '/x')
    const [url, init] = fetch.mock.calls[0] as unknown as [string, RequestInit]
    expect(url).toBe('https://api.example/x')
    expect((init.headers as Record<string, string>)['X-Client-Id']).toBe('tab-9')
  })
})
