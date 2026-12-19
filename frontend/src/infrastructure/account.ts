// The signed-in user's profile and the admin console. Profile photos are encrypted like any
// other content; password changes re-wrap the same content key, so notes stay readable.
import type { AdminGateway, Invitation, ProfileGateway } from '@/application/ports'
import type { ManagedUser, Page, Role, SystemMetrics, User, UserQuery, UserStatus } from '@/domain/types'
import { API, type KdfWire, kdfFromWire, kdfToWire, type TokenWire, user } from './api'
import { DecryptError, deriveFromPassword, open, rewrapForPassword, seal, toB64, unwrapUserKey, fromB64 } from './crypto'
import type { HttpClient } from './http'
import { squareJpeg } from './image'
import type { KeyRing } from './keyring'

const avatarAad = (userId: string) => `users:avatar:${userId}`

export class HttpProfileGateway implements ProfileGateway {
  constructor(
    private readonly http: HttpClient,
    private readonly keys: KeyRing,
  ) {}

  /** Derives from the current password and proves it locally by unwrapping the content key. */
  private async current(password: string) {
    const k = await this.http.request<{ kdf: KdfWire; wrapped_key: string | null }>('GET', `${API}/me/keys`)
    if (!k.wrapped_key) throw new Error('Akun ini belum punya kunci enkripsi.')
    const { authKey, kek } = await deriveFromPassword(password, kdfFromWire(k.kdf))
    try {
      const userKey = await unwrapUserKey(kek, fromB64(k.wrapped_key))
      return { authKey, userKey }
    } catch (e) {
      if (e instanceof DecryptError) throw new Error('Kata sandi saat ini salah.')
      throw e
    } finally {
      kek.fill(0)
    }
  }

  async update(name: string, email: string, currentPassword?: string): Promise<User> {
    let current_auth_key: string | undefined
    if (currentPassword) {
      const { authKey, userKey } = await this.current(currentPassword)
      userKey.fill(0)
      current_auth_key = toB64(authKey)
    }
    return user(await this.http.request<User>('PATCH', `${API}/me`, { name, email, current_auth_key }))
  }

  async changePassword(currentPassword: string, newPassword: string): Promise<void> {
    const { authKey, userKey } = await this.current(currentPassword)
    const re = await rewrapForPassword(newPassword, userKey)
    userKey.fill(0)
    const t = await this.http.request<TokenWire>('POST', `${API}/me/password`, {
      current_auth_key: toB64(authKey),
      auth_key: toB64(re.authKey),
      kdf: kdfToWire(re.kdf),
      wrapped_key: toB64(re.wrapped),
    })
    this.http.setToken(t.access_token)
  }

  async avatar(userId: string): Promise<Blob | null> {
    const sealed = await this.http.bytes(`${API}/me/avatar`)
    if (!sealed) return null
    return new Blob([await open(this.keys.current().enc, avatarAad(userId), sealed)], { type: 'image/jpeg' })
  }

  async setAvatar(userId: string, image: Blob): Promise<number> {
    const sealed = await seal(this.keys.current().enc, avatarAad(userId), await squareJpeg(image))
    const r = await this.http.request<{ avatar_version: number }>('PUT', `${API}/me/avatar`, sealed)
    return r.avatar_version
  }

  removeAvatar(): Promise<void> {
    return this.http.request<void>('DELETE', `${API}/me/avatar`)
  }
}

export class HttpAdminGateway implements AdminGateway {
  constructor(private readonly http: HttpClient) {}

  metrics() {
    return this.http.request<SystemMetrics>('GET', `${API}/admin/metrics`)
  }

  users(query: UserQuery, cursor?: string | null) {
    const q = new URLSearchParams({ limit: '25' })
    if (query.q?.trim()) q.set('q', query.q.trim())
    if (query.role) q.set('role', query.role)
    if (query.status) q.set('status', query.status)
    if (cursor) q.set('cursor', cursor)
    return this.http.request<Page<ManagedUser>>('GET', `${API}/admin/users?${q}`)
  }

  update(id: string, change: { role?: Role; status?: UserStatus }) {
    return this.http.request<ManagedUser>('PATCH', `${API}/admin/users/${id}`, change)
  }

  async invite(name: string, email: string, role: Role): Promise<Invitation> {
    const r = await this.http.request<{ user: ManagedUser; activation_link: string }>(
      'POST',
      `${API}/admin/users/invite`,
      { name, email, role },
    )
    return { user: r.user, link: r.activation_link }
  }

  sendReset(id: string) {
    return this.http.request<void>('POST', `${API}/admin/users/${id}/reset-password`)
  }

  remove(id: string) {
    return this.http.request<void>('DELETE', `${API}/admin/users/${id}`)
  }
}
