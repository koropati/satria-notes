// REST adapters implementing the application ports. Encryption happens here, at the edge:
// stores and views work with plaintext; only ciphertext and blind-index tokens leave the device.
import type {
  AuthGateway,
  AuthResult,
  EntryRepository,
  LabelRepository,
  RestoredSession,
} from '@/application/ports'
import { ApiError } from '@/domain/errors'
import { toggled } from '@/domain/entries'
import type {
  Entry,
  EntryContent,
  EntryKind,
  EntryPatch,
  FeedFilter,
  Label,
  NewEntry,
  Page,
  User,
} from '@/domain/types'
import {
  createAccountKeys,
  DecryptError,
  deriveFromPassword,
  documentTokens,
  exactToken,
  fromB64,
  importUserKey,
  type Kdf,
  open,
  openWithRecoveryKey,
  queryTokens,
  rewrapForPassword,
  seal,
  toB64,
  unwrapUserKey,
} from './crypto'
import type { HttpClient } from './http'
import type { KeyRing } from './keyring'

export const API = '/api/v1'
const te = new TextEncoder()
const td = new TextDecoder()

export interface KdfWire {
  salt: string
  m: number
  t: number
  p: number
}

export const kdfFromWire = (k: KdfWire): Kdf => ({ salt: fromB64(k.salt), m: k.m, t: k.t, p: k.p })
export const kdfToWire = (k: Kdf): KdfWire => ({ salt: toB64(k.salt), m: k.m, t: k.t, p: k.p })

export interface TokenWire {
  access_token: string
  user: User & { has_keys: boolean }
  wrapped_key: string | null
}

export const user = (u: User): User => ({
  id: u.id,
  email: u.email,
  name: u.name,
  role: u.role,
  avatar_version: u.avatar_version ?? null,
})

export class HttpAuthGateway implements AuthGateway {
  constructor(
    private readonly http: HttpClient,
    private readonly keys: KeyRing,
  ) {}

  get captchaUrl() {
    return this.http.url(`${API}/captcha`)
  }

  private async prelogin(email: string): Promise<Kdf> {
    return kdfFromWire(await this.http.request<KdfWire>('POST', `${API}/auth/prelogin`, { email }))
  }

  async login(email: string, password: string, captcha: string): Promise<AuthResult> {
    const kdf = await this.prelogin(email)
    const { authKey, kek } = await deriveFromPassword(password, kdf)
    const t = await this.http.request<TokenWire>('POST', `${API}/auth/login`, {
      email,
      auth_key: toB64(authKey),
      captcha,
    })
    this.http.setToken(t.access_token)
    if (t.wrapped_key) {
      await this.keys.set(t.user.id, await importUserKey(await unwrapUserKey(kek, fromB64(t.wrapped_key))))
      return { user: user(t.user) }
    }
    // Account created by the server (admin seed): generate its keys now, on this device.
    const account = await createAccountKeys(password, kdf)
    await this.http.request<void>('POST', `${API}/me/keys`, account.keys)
    await this.keys.set(t.user.id, account.content)
    return { user: user(t.user), recoveryKey: account.recoveryKey }
  }

  async register(name: string, email: string, password: string, captcha: string): Promise<AuthResult> {
    const account = await createAccountKeys(password)
    const t = await this.http.request<TokenWire>('POST', `${API}/auth/register`, {
      name,
      email,
      auth_key: toB64(account.authKey),
      kdf: kdfToWire(account.kdf),
      keys: account.keys,
      captcha,
    })
    this.http.setToken(t.access_token)
    await this.keys.set(t.user.id, account.content)
    return { user: user(t.user), recoveryKey: account.recoveryKey }
  }

  async restore(): Promise<RestoredSession | null> {
    const t = (await this.http.refresh()) as TokenWire | null
    if (!t) return null
    const unlocked = await this.keys.load(t.user.id)
    return { user: user(t.user), locked: !unlocked }
  }

  async unlock(password: string): Promise<void> {
    const me = await this.http.request<User>('GET', `${API}/me`)
    const k = await this.http.request<{ kdf: KdfWire; wrapped_key: string | null }>('GET', `${API}/me/keys`)
    if (!k.wrapped_key) throw new Error('Akun ini belum punya kunci enkripsi.')
    const { kek } = await deriveFromPassword(password, kdfFromWire(k.kdf))
    try {
      await this.keys.set(me.id, await importUserKey(await unwrapUserKey(kek, fromB64(k.wrapped_key))))
    } catch (e) {
      if (e instanceof DecryptError) throw new Error('Kata sandi salah.')
      throw e
    }
  }

  async logout() {
    try {
      await this.http.request<void>('POST', `${API}/auth/logout`)
    } finally {
      this.http.setToken(null)
      await this.keys.clear()
    }
  }

  forgotPassword(email: string, captcha: string) {
    return this.http.request<void>('POST', `${API}/auth/forgot`, { email, captcha })
  }

  async resetPassword(token: string, password: string, recoveryKey: string | null): Promise<string | null> {
    const info = await this.http.request<{ recovery_wrapped_key: string | null }>(
      'POST',
      `${API}/auth/reset/info`,
      { token },
    )
    if (recoveryKey !== null) {
      if (!info.recovery_wrapped_key) throw new Error('Akun ini belum punya recovery key.')
      let userKey: Uint8Array<ArrayBuffer>
      try {
        userKey = await openWithRecoveryKey(recoveryKey, fromB64(info.recovery_wrapped_key))
      } catch {
        throw new Error('Recovery key salah. Periksa lagi penulisannya.')
      }
      const re = await rewrapForPassword(password, userKey)
      userKey.fill(0)
      await this.http.request<void>('POST', `${API}/auth/reset`, {
        token,
        auth_key: toB64(re.authKey),
        kdf: kdfToWire(re.kdf),
        wrapped_key: toB64(re.wrapped),
        key_check: toB64(re.keyCheck),
      })
      return null
    }
    const account = await createAccountKeys(password)
    await this.http.request<void>('POST', `${API}/auth/reset`, {
      token,
      auth_key: toB64(account.authKey),
      kdf: kdfToWire(account.kdf),
      new_keys: account.keys,
    })
    return account.recoveryKey
  }

  async resetKind(token: string): Promise<'recover' | 'setup'> {
    const info = await this.http.request<{ recovery_wrapped_key: string | null }>(
      'POST',
      `${API}/auth/reset/info`,
      { token },
    )
    return info.recovery_wrapped_key ? 'recover' : 'setup'
  }

  onExpired(handler: () => void) {
    this.http.onExpired(handler)
  }
}

interface EntryWire {
  id: string
  kind: EntryKind
  title_enc: string
  body_enc: string
  color: Entry['color']
  pinned: boolean
  archived: boolean
  trashed_at: string | null
  entry_date: string | null
  reminder_at: string | null
  version: number
  label_ids: string[]
  created_at: string
  updated_at: string
}

/** Everything searchable, as one string for the blind index. */
export function indexText(title: string, c: EntryContent): string {
  return [title, c.text, ...c.items.map((i) => i.text), c.mood ?? ''].join('\n')
}

export class EncryptedEntryRepository implements EntryRepository {
  constructor(
    private readonly http: HttpClient,
    private readonly keys: KeyRing,
  ) {}

  private async decrypt(w: EntryWire): Promise<Entry> {
    const { enc } = this.keys.current()
    const [title, body] = await Promise.all([
      open(enc, `entries:title:${w.id}`, fromB64(w.title_enc)),
      open(enc, `entries:body:${w.id}`, fromB64(w.body_enc)),
    ])
    const { title_enc: _t, body_enc: _b, ...meta } = w
    return { ...meta, title: td.decode(title), content: JSON.parse(td.decode(body)) as EntryContent }
  }

  private async encrypt(id: string, title: string, content: EntryContent) {
    const { enc, idx } = this.keys.current()
    const [titleEnc, bodyEnc, tokens] = await Promise.all([
      seal(enc, `entries:title:${id}`, te.encode(title)),
      seal(enc, `entries:body:${id}`, te.encode(JSON.stringify(content))),
      documentTokens(idx, indexText(title, content)),
    ])
    return { title_enc: toB64(titleEnc), body_enc: toB64(bodyEnc), tokens: tokens.map(toB64) }
  }

  private decryptAll(ws: EntryWire[]) {
    return Promise.all(ws.map((w) => this.decrypt(w)))
  }

  async list(f: FeedFilter, cursor?: string | null): Promise<Page<Entry>> {
    const q = new URLSearchParams({ view: f.view, limit: '40' })
    if (f.kind) q.set('kind', f.kind)
    if (f.label) q.set('label', f.label)
    if (cursor) q.set('cursor', cursor)
    const page = await this.http.request<Page<EntryWire>>('GET', `${API}/entries?${q}`)
    return { items: await this.decryptAll(page.items), next_cursor: page.next_cursor }
  }

  async get(id: string) {
    return this.decrypt(await this.http.request<EntryWire>('GET', `${API}/entries/${id}`))
  }

  async create(e: NewEntry) {
    // The id is chosen here because it is bound into the ciphertext (AAD).
    const id = crypto.randomUUID()
    const { title, content, ...meta } = e
    const body = { id, ...meta, ...(await this.encrypt(id, title, content)) }
    return this.decrypt(await this.http.request<EntryWire>('POST', `${API}/entries`, body))
  }

  async update(id: string, patch: EntryPatch) {
    const { title, content, ...meta } = patch
    let body: Record<string, unknown> = meta
    if (title !== undefined || content !== undefined) {
      if (title === undefined || content === undefined) throw new Error('title and content are saved together')
      body = { ...meta, ...(await this.encrypt(id, title, content)) }
    }
    return this.decrypt(await this.http.request<EntryWire>('PATCH', `${API}/entries/${id}`, body))
  }

  async trash(id: string) {
    return this.decrypt(await this.http.request<EntryWire>('DELETE', `${API}/entries/${id}`))
  }

  async restore(id: string) {
    return this.decrypt(await this.http.request<EntryWire>('POST', `${API}/entries/${id}/restore`))
  }

  purge(id: string) {
    return this.http.request<void>('DELETE', `${API}/entries/${id}/purge`)
  }

  async emptyTrash() {
    await this.http.request<unknown>('POST', `${API}/entries/trash/empty`)
  }

  /** The server cannot edit encrypted content, so the toggle is a client-side read-modify-write;
   *  a concurrent edit (409) is retried on top of the latest version. */
  async toggleItem(id: string, itemId: string, checked?: boolean) {
    for (let attempt = 0; ; attempt++) {
      const latest = await this.get(id)
      try {
        return await this.update(id, {
          version: latest.version,
          title: latest.title,
          content: toggled(latest.content, itemId, checked),
        })
      } catch (e) {
        if (!(e instanceof ApiError && e.isConflict) || attempt >= 2) throw e
      }
    }
  }

  async setLabels(id: string, labelIds: string[]) {
    return this.decrypt(
      await this.http.request<EntryWire>('PUT', `${API}/entries/${id}/labels`, { label_ids: labelIds }),
    )
  }

  async search(query: string, kind?: EntryKind) {
    const tokens = (await queryTokens(this.keys.current().idx, query)).map(toB64)
    if (!tokens.length) return []
    const found = await this.http.request<EntryWire[]>('POST', `${API}/search`, { tokens, kind })
    return this.decryptAll(found)
  }
}

interface LabelWire {
  id: string
  name_enc: string
}

export class EncryptedLabelRepository implements LabelRepository {
  constructor(
    private readonly http: HttpClient,
    private readonly keys: KeyRing,
  ) {}

  private async decrypt(l: LabelWire): Promise<Label> {
    const name = await open(this.keys.current().enc, `labels:name:${l.id}`, fromB64(l.name_enc))
    return { id: l.id, name: td.decode(name) }
  }

  private async encrypt(id: string, name: string) {
    const { enc, idx } = this.keys.current()
    const [nameEnc, bidx] = await Promise.all([
      seal(enc, `labels:name:${id}`, te.encode(name.trim())),
      exactToken(idx, name),
    ])
    return { name_enc: toB64(nameEnc), name_bidx: toB64(bidx) }
  }

  async list() {
    const labels = await this.http.request<LabelWire[]>('GET', `${API}/labels`)
    return Promise.all(labels.map((l) => this.decrypt(l)))
  }

  async create(name: string) {
    const id = crypto.randomUUID()
    await this.http.request<LabelWire>('POST', `${API}/labels`, { id, ...(await this.encrypt(id, name)) })
    return { id, name: name.trim() }
  }

  async rename(id: string, name: string) {
    await this.http.request<LabelWire>('PATCH', `${API}/labels/${id}`, await this.encrypt(id, name))
    return { id, name: name.trim() }
  }

  remove(id: string) {
    return this.http.request<void>('DELETE', `${API}/labels/${id}`)
  }
}
