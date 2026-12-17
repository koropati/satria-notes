// REST adapters implementing the application ports on top of HttpClient.
import type { AuthGateway, EntryRepository, LabelRepository } from '@/application/ports'
import type {
  Entry,
  EntryKind,
  EntryPatch,
  FeedFilter,
  Label,
  NewEntry,
  Page,
  User,
} from '@/domain/types'
import type { HttpClient, TokenResponse } from './http'

const API = '/api/v1'

export class HttpAuthGateway implements AuthGateway {
  constructor(private readonly http: HttpClient) {}

  get captchaUrl() {
    return this.http.url(`${API}/captcha`)
  }

  private accept(t: TokenResponse): User {
    this.http.setToken(t.access_token)
    return t.user
  }

  async login(email: string, password: string, captcha: string) {
    return this.accept(
      await this.http.request<TokenResponse>('POST', `${API}/auth/login`, { email, password, captcha }),
    )
  }

  async register(name: string, email: string, password: string, captcha: string) {
    return this.accept(
      await this.http.request<TokenResponse>('POST', `${API}/auth/register`, {
        name,
        email,
        password,
        captcha,
      }),
    )
  }

  async restore() {
    return (await this.http.refresh())?.user ?? null
  }

  async logout() {
    try {
      await this.http.request<void>('POST', `${API}/auth/logout`)
    } finally {
      this.http.setToken(null)
    }
  }

  forgotPassword(email: string, captcha: string) {
    return this.http.request<void>('POST', `${API}/auth/forgot`, { email, captcha })
  }

  resetPassword(token: string, password: string) {
    return this.http.request<void>('POST', `${API}/auth/reset`, { token, password })
  }

  onExpired(handler: () => void) {
    this.http.onExpired(handler)
  }
}

export class HttpEntryRepository implements EntryRepository {
  constructor(private readonly http: HttpClient) {}

  list(f: FeedFilter, cursor?: string | null) {
    const q = new URLSearchParams({ view: f.view, limit: '40' })
    if (f.kind) q.set('kind', f.kind)
    if (f.label) q.set('label', f.label)
    if (cursor) q.set('cursor', cursor)
    return this.http.request<Page<Entry>>('GET', `${API}/entries?${q}`)
  }

  get(id: string) {
    return this.http.request<Entry>('GET', `${API}/entries/${id}`)
  }

  create(entry: NewEntry) {
    return this.http.request<Entry>('POST', `${API}/entries`, entry)
  }

  update(id: string, patch: EntryPatch) {
    return this.http.request<Entry>('PATCH', `${API}/entries/${id}`, patch)
  }

  trash(id: string) {
    return this.http.request<Entry>('DELETE', `${API}/entries/${id}`)
  }

  restore(id: string) {
    return this.http.request<Entry>('POST', `${API}/entries/${id}/restore`)
  }

  purge(id: string) {
    return this.http.request<void>('DELETE', `${API}/entries/${id}/purge`)
  }

  async emptyTrash() {
    await this.http.request<unknown>('POST', `${API}/entries/trash/empty`)
  }

  toggleItem(id: string, itemId: string, checked?: boolean) {
    return this.http.request<Entry>(
      'POST',
      `${API}/entries/${id}/checklist/${itemId}/toggle`,
      checked === undefined ? undefined : { checked },
    )
  }

  setLabels(id: string, labelIds: string[]) {
    return this.http.request<Entry>('PUT', `${API}/entries/${id}/labels`, { label_ids: labelIds })
  }

  search(query: string, kind?: EntryKind) {
    const q = new URLSearchParams({ q: query })
    if (kind) q.set('kind', kind)
    return this.http.request<Entry[]>('GET', `${API}/search?${q}`)
  }
}

export class HttpLabelRepository implements LabelRepository {
  constructor(private readonly http: HttpClient) {}

  list() {
    return this.http.request<Label[]>('GET', `${API}/labels`)
  }

  create(name: string) {
    return this.http.request<Label>('POST', `${API}/labels`, { name })
  }

  rename(id: string, name: string) {
    return this.http.request<Label>('PATCH', `${API}/labels/${id}`, { name })
  }

  remove(id: string) {
    return this.http.request<void>('DELETE', `${API}/labels/${id}`)
  }
}
