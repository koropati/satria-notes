// Domain model mirrored from the API (docs/ARCHITECTURE.md). No framework imports here.

export type Role = 'admin' | 'user'

export interface User {
  id: string
  email: string
  name: string
  role: Role
}

export type EntryKind = 'note' | 'diary'
export type BodyFormat = 'text' | 'markdown' | 'checklist'
export type EntryView = 'active' | 'archived' | 'trash'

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
