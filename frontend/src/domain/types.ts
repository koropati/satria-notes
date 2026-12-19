// Domain model mirrored from the API (docs/ARCHITECTURE.md). No framework imports here.

export type Role = 'admin' | 'user'

export interface User {
  id: string
  email: string
  name: string
  role: Role
  /** Bumped on every profile-photo change; `null` = no photo. */
  avatar_version: number | null
}

export type UserStatus = 'active' | 'suspended'

/** An account as the admin sees it: metadata only, never content. */
export interface ManagedUser {
  id: string
  email: string
  name: string
  role: Role
  status: UserStatus
  created_at: string
  last_login_at: string | null
  storage_bytes: number
  /** `false` until the user has chosen a password (pending invitation). */
  activated: boolean
}

export interface UserQuery {
  q?: string
  role?: Role
  status?: UserStatus
}

export interface SystemMetrics {
  users: { total: number; active: number; suspended: number; admins: number }
  entries_total: number
  storage_bytes: number
  websocket_connections: number
  health: Record<'database' | 'redis', { ok: boolean; latency_ms: number }>
  version: string
}

export type EntryKind = 'note' | 'diary'
export type BodyFormat = 'text' | 'markdown' | 'checklist'
export type EntryView = 'active' | 'archived' | 'trash' | 'reminders'

export interface ChecklistItem {
  id: string
  text: string
  checked: boolean
}

export interface EntryContent {
  format: BodyFormat
  text: string
  items: ChecklistItem[]
  mood?: string | null
}

export const NOTE_COLORS = [
  'red',
  'orange',
  'yellow',
  'green',
  'teal',
  'blue',
  'purple',
  'pink',
  'brown',
  'gray',
] as const
export type NoteColor = (typeof NOTE_COLORS)[number]

export interface Entry {
  id: string
  kind: EntryKind
  title: string
  content: EntryContent
  color: NoteColor | null
  pinned: boolean
  archived: boolean
  trashed_at: string | null
  entry_date: string | null
  /** When to notify (ISO 8601); `null` = no reminder. */
  reminder_at: string | null
  version: number
  label_ids: string[]
  created_at: string
  updated_at: string
}

export interface NewEntry {
  kind: EntryKind
  title: string
  content: EntryContent
  color?: NoteColor | null
  pinned?: boolean
  entry_date?: string | null
  label_ids?: string[]
  reminder_at?: string | null
}

/** `version` is required whenever title/content/entry_date change. */
export interface EntryPatch {
  version?: number
  title?: string
  content?: EntryContent
  color?: NoteColor | ''
  pinned?: boolean
  archived?: boolean
  entry_date?: string
  /** `null` removes the reminder; a new time re-arms the notification. */
  reminder_at?: string | null
}

export interface Page<T> {
  items: T[]
  next_cursor: string | null
}

export interface Label {
  id: string
  name: string
}

/** Server → client WebSocket message (see backend `domain/events.rs`). */
export interface RealtimeEvent {
  type: string
  id?: string
  version?: number
  origin?: string
  patch?: Record<string, unknown>
}

export interface FeedFilter {
  view: EntryView
  kind?: EntryKind
  label?: string
}
