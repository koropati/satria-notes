// HTTP adapter. The access token lives only in memory; the refresh token is an HttpOnly cookie
// the browser sends to /api/v1/auth. A 401 triggers one refresh and one retry.
import { ApiError } from '@/domain/errors'
import type { User } from '@/domain/types'

export interface TokenResponse {
  access_token: string
  expires_in: number
  user: User
}

type Fetch = typeof fetch

export class HttpClient {
  private token: string | null = null
  private refreshing: Promise<TokenResponse | null> | null = null
  private expiredHandlers: Array<() => void> = []

  constructor(
    readonly base: string,
    private readonly clientId: string,
    private readonly fetchImpl: Fetch = (...a) => globalThis.fetch(...a),
    private readonly locks: LockManager | undefined = globalThis.navigator?.locks,
  ) {}

  setToken(token: string | null) {
    this.token = token
  }

  onExpired(handler: () => void) {
    this.expiredHandlers.push(handler)
  }

  url(path: string): string {
    return `${this.base}${path}`
  }

  private headers(contentType: string | null): Record<string, string> {
    const h: Record<string, string> = { Accept: 'application/json', 'X-Client-Id': this.clientId }
    if (contentType) h['Content-Type'] = contentType
    if (this.token) h.Authorization = `Bearer ${this.token}`
    return h
  }

  /** Bytes are sent as-is (encrypted blobs); anything else as JSON. */
  private async send(method: string, path: string, body?: unknown): Promise<Response> {
    const raw = body instanceof Uint8Array
    try {
      return await this.fetchImpl(this.url(path), {
        method,
        headers: this.headers(body === undefined ? null : raw ? 'application/octet-stream' : 'application/json'),
        body: body === undefined ? undefined : raw ? (body as Uint8Array<ArrayBuffer>) : JSON.stringify(body),
        credentials: 'include',
      })
    } catch {
      throw new ApiError(0, 'Tidak dapat terhubung ke server. Periksa koneksi internet.')
    }
  }

  private async authed(method: string, path: string, body?: unknown): Promise<Response> {
    let res = await this.send(method, path, body)
    if (res.status === 401 && !path.startsWith('/api/v1/auth/')) {
      if (await this.refresh()) res = await this.send(method, path, body)
      else this.expire()
    }
    return res
  }

  async request<T>(method: string, path: string, body?: unknown): Promise<T> {
    return HttpClient.parse<T>(await this.authed(method, path, body))
  }

  /** Raw response body; `null` on 404. */
  async bytes(path: string): Promise<Uint8Array<ArrayBuffer> | null> {
    const res = await this.authed('GET', path)
    if (res.status === 404) return null
    if (!res.ok) await HttpClient.parse(res)
    return new Uint8Array(await res.arrayBuffer())
  }

  static async parse<T>(res: Response): Promise<T> {
    if (res.ok) {
      if (res.status === 204) return undefined as T
      const text = await res.text()
      return (text ? JSON.parse(text) : undefined) as T
    }
    let detail = res.statusText || `HTTP ${res.status}`
    try {
      const problem = (await res.json()) as { detail?: string }
      if (problem.detail) detail = problem.detail
    } catch {
      /* not JSON */
    }
    const retry = Number(res.headers.get('Retry-After'))
    throw new ApiError(res.status, detail, Number.isFinite(retry) && retry > 0 ? retry : undefined)
  }

  /** Exchanges the refresh cookie for a new access token. Concurrent callers share one
   *  request, and tabs take turns through a Web Lock so they never replay a rotated token. */
  refresh(): Promise<TokenResponse | null> {
    this.refreshing ??= (async () => {
      const run = async () => {
        const res = await this.fetchImpl(this.url('/api/v1/auth/refresh'), {
          method: 'POST',
          headers: { Accept: 'application/json', 'X-Client-Id': this.clientId },
          credentials: 'include',
        }).catch(() => null)
        if (!res?.ok) {
          this.token = null
          return null
        }
        const t = (await res.json()) as TokenResponse
        this.token = t.access_token
        return t
      }
      try {
        return this.locks ? await this.locks.request('satria-notes-refresh', run) : await run()
      } finally {
        this.refreshing = null
      }
    })()
    return this.refreshing
  }

  private expire() {
    this.token = null
    this.expiredHandlers.forEach((h) => h())
  }
}
