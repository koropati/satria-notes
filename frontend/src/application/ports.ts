// Ports: what the application needs from the outside world. Implemented in `infrastructure/`,
// replaced by fakes in tests. Stores depend on these interfaces only.
import type {
  Entry,
  EntryKind,
  EntryPatch,
  FeedFilter,
  Label,
  NewEntry,
  Page,
  RealtimeEvent,
  User,
} from '@/domain/types'

export interface AuthGateway {
  /** URL the CAPTCHA widget fetches challenges from. */
  readonly captchaUrl: string
  login(email: string, password: string, captcha: string): Promise<User>
  register(name: string, email: string, password: string, captcha: string): Promise<User>
  /** Resumes a session from the refresh cookie; `null` when there is none. */
  restore(): Promise<User | null>
  logout(): Promise<void>
  forgotPassword(email: string, captcha: string): Promise<void>
  resetPassword(token: string, password: string): Promise<void>
  /** Called when the session can no longer be refreshed (revoked, suspended, expired). */
  onExpired(handler: () => void): void
}

export interface EntryRepository {
  list(filter: FeedFilter, cursor?: string | null): Promise<Page<Entry>>
  get(id: string): Promise<Entry>
  create(entry: NewEntry): Promise<Entry>
  update(id: string, patch: EntryPatch): Promise<Entry>
  trash(id: string): Promise<Entry>
  restore(id: string): Promise<Entry>
  purge(id: string): Promise<void>
  emptyTrash(): Promise<void>
  toggleItem(id: string, itemId: string, checked?: boolean): Promise<Entry>
  setLabels(id: string, labelIds: string[]): Promise<Entry>
  search(query: string, kind?: EntryKind): Promise<Entry[]>
}

export interface LabelRepository {
  list(): Promise<Label[]>
  create(name: string): Promise<Label>
  rename(id: string, name: string): Promise<Label>
  remove(id: string): Promise<void>
}

export type ConnectionState = 'connecting' | 'online' | 'offline'

export interface RealtimeHandlers {
  event(e: RealtimeEvent): void
  /** Events may have been missed (reconnect, slow consumer): refetch what is on screen. */
  resync(): void
  state(s: ConnectionState): void
}

export interface RealtimeChannel {
  connect(handlers: RealtimeHandlers): void
  disconnect(): void
}

/** Small persistent preferences (theme, layout). May silently fail (private mode). */
export interface PreferenceStore {
  get(key: string): string | null
  set(key: string, value: string): void
}

export interface Services {
  auth: AuthGateway
  entries: EntryRepository
  labels: LabelRepository
  realtime: RealtimeChannel
  prefs: PreferenceStore
  /** Identifies this tab; the server echoes it so we can skip our own realtime events. */
  clientId: string
}
