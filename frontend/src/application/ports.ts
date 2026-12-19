// Ports: what the application needs from the outside world. Implemented in `infrastructure/`,
// replaced by fakes in tests. Stores depend on these interfaces only.
import type {
  Entry,
  EntryKind,
  EntryPatch,
  FeedFilter,
  Label,
  ManagedUser,
  NewEntry,
  Page,
  RealtimeEvent,
  Role,
  SystemMetrics,
  User,
  UserQuery,
  UserStatus,
} from '@/domain/types'

/** A new recovery key is returned exactly when the user must be shown it (once). */
export interface AuthResult {
  user: User
  recoveryKey?: string
}

/** `locked`: the session is valid but this device has no key yet (password needed). */
export interface RestoredSession {
  user: User
  locked: boolean
}

/** End-to-end encrypted accounts: passwords and keys never leave the device in usable form. */
export interface AuthGateway {
  /** URL the CAPTCHA widget fetches challenges from. */
  readonly captchaUrl: string
  login(email: string, password: string, captcha: string): Promise<AuthResult>
  register(name: string, email: string, password: string, captcha: string): Promise<AuthResult>
  /** Resumes a session from the refresh cookie; `null` when there is none. */
  restore(): Promise<RestoredSession | null>
  /** Re-derives the content key from the password on a device that has a session only. */
  unlock(password: string): Promise<void>
  logout(): Promise<void>
  forgotPassword(email: string, captcha: string): Promise<void>
  /** With the recovery key the notes are kept; without it (`null`) they are deleted and a new
   *  recovery key is returned. */
  resetPassword(token: string, password: string, recoveryKey: string | null): Promise<string | null>
  /** `setup`: the account has no keys yet (invitation), so there is nothing to recover. */
  resetKind(token: string): Promise<'recover' | 'setup'>
  /** Called when the session can no longer be refreshed (revoked, suspended, expired). */
  onExpired(handler: () => void): void
}

/** The signed-in user's own account. */
export interface ProfileGateway {
  /** A new email needs the current password; the name does not. */
  update(name: string, email: string, currentPassword?: string): Promise<User>
  /** Same notes, new password. Other devices are signed out; this one stays signed in. */
  changePassword(currentPassword: string, newPassword: string): Promise<void>
  /** Decrypted photo, `null` when none. */
  avatar(userId: string): Promise<Blob | null>
  /** Crops, shrinks and encrypts the image; returns the new photo version. */
  setAvatar(userId: string, image: Blob): Promise<number>
  removeAvatar(): Promise<void>
}

export interface Invitation {
  user: ManagedUser
  /** Single-use activation link (also emailed), valid 7 days. */
  link: string
}

export interface AdminGateway {
  metrics(): Promise<SystemMetrics>
  users(query: UserQuery, cursor?: string | null): Promise<Page<ManagedUser>>
  update(id: string, change: { role?: Role; status?: UserStatus }): Promise<ManagedUser>
  invite(name: string, email: string, role: Role): Promise<Invitation>
  sendReset(id: string): Promise<void>
  remove(id: string): Promise<void>
}

/** `unsupported`: no service worker/push here (dev server, old browser, iOS outside the
 *  installed app). `denied`: blocked in browser settings. */
export type NotifyStatus = 'unsupported' | 'denied' | 'off' | 'on'

/** Reminder notifications on this device (Web Push). */
export interface ReminderNotifications {
  status(): Promise<NotifyStatus>
  /** Must be called from a click (the browser asks for permission). */
  enable(): Promise<NotifyStatus>
  disable(): Promise<void>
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
  profile: ProfileGateway
  notifications: ReminderNotifications
  admin: AdminGateway
  entries: EntryRepository
  labels: LabelRepository
  realtime: RealtimeChannel
  prefs: PreferenceStore
  /** Identifies this tab; the server echoes it so we can skip our own realtime events. */
  clientId: string
}
