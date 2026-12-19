// Entries cache + use cases. One normalized map of entries; every feed (notes, archive, trash,
// label) is derived from it by filter + sort, so an optimistic edit or a realtime event updates
// every view at once. Mutations apply locally first and roll back if the server refuses.
import { defineStore } from 'pinia'
import { reactive, ref } from 'vue'

import { compareFeed, feedKey, matchesFeed, toggled } from '@/domain/entries'
import { ApiError } from '@/domain/errors'
import type { Entry, EntryPatch, FeedFilter, NewEntry, RealtimeEvent } from '@/domain/types'
import { useServices } from '../container'

interface FeedState {
  cursor: string | null
  loading: boolean
  done: boolean
  loaded: boolean
}

export const useEntriesStore = defineStore('entries', () => {
  const { entries: repo } = useServices()
  const byId = reactive(new Map<string, Entry>())
  const feeds = reactive(new Map<string, FeedState>())
  const filters = new Map<string, FeedFilter>()
  const error = ref<string | null>(null)

  function feedState(f: FeedFilter): FeedState {
    const key = feedKey(f)
    let s = feeds.get(key)
    if (!s) {
      s = { cursor: null, loading: false, done: false, loaded: false }
      feeds.set(key, s)
      filters.set(key, f)
    }
    return s
  }

  function feed(f: FeedFilter): Entry[] {
    return [...byId.values()].filter((e) => matchesFeed(e, f)).sort(compareFeed)
  }

  function put(e: Entry) {
    const current = byId.get(e.id)
    // Never let an older response overwrite a newer copy (out-of-order replies/events).
    if (!current || current.version <= e.version) byId.set(e.id, e)
  }

  async function loadMore(f: FeedFilter, reset = false) {
    const s = feedState(f)
    if (s.loading || (s.done && !reset)) return
    s.loading = true
    try {
      const page = await repo.list(f, reset ? null : s.cursor)
      page.items.forEach(put)
      s.cursor = page.next_cursor
      s.done = page.next_cursor === null
      s.loaded = true
      error.value = null
    } catch (e) {
      error.value = e instanceof Error ? e.message : String(e)
      throw e
    } finally {
      s.loading = false
    }
  }

  /** Optimistic write: show `next` immediately, keep the server's answer, undo on failure. */
  async function optimistic(id: string, next: Partial<Entry>, call: () => Promise<Entry | void>) {
    const before = byId.get(id)
    if (before) byId.set(id, { ...before, ...next })
    try {
      const saved = await call()
      if (saved) byId.set(saved.id, saved)
      return saved
    } catch (e) {
      if (before) byId.set(id, before)
      throw e
    }
  }

  const now = () => new Date().toISOString()

  async function create(entry: NewEntry): Promise<Entry> {
    const saved = await repo.create(entry)
    put(saved)
    return saved
  }

  async function fetch(id: string): Promise<Entry | null> {
    try {
      const e = await repo.get(id)
      put(e)
      return e
    } catch (e) {
      if (e instanceof ApiError && e.status === 404) {
        byId.delete(id)
        return null
      }
      throw e
    }
  }

  /** Content edit with optimistic locking: on a 409 the latest version is fetched and the
   *  edit is re-applied on top (last writer wins for the person actively typing). */
  async function save(id: string, patch: EntryPatch): Promise<{ entry: Entry; overwrote: boolean }> {
    try {
      const entry = await repo.update(id, patch)
      byId.set(id, entry)
      return { entry, overwrote: false }
    } catch (e) {
      if (!(e instanceof ApiError && e.isConflict)) throw e
      const latest = await repo.get(id)
      const entry = await repo.update(id, { ...patch, version: latest.version })
      byId.set(id, entry)
      return { entry, overwrote: true }
    }
  }

  const setMeta = (id: string, patch: Omit<EntryPatch, 'version' | 'title' | 'content'>) =>
    optimistic(
      id,
      {
        ...patch,
        color: patch.color === '' ? null : (patch.color ?? byId.get(id)?.color ?? null),
        updated_at: now(),
      } as Partial<Entry>,
      () => repo.update(id, patch),
    )

  const togglePin = (e: Entry) => setMeta(e.id, { pinned: !e.pinned })
  const setColor = (e: Entry, color: Entry['color']) => setMeta(e.id, { color: color ?? '' })
  const setArchived = (e: Entry, archived: boolean) => setMeta(e.id, { archived, pinned: false })
  const setReminder = (e: Entry, at: string | null) => setMeta(e.id, { reminder_at: at })

  const trash = (e: Entry) =>
    optimistic(e.id, { trashed_at: now(), pinned: false }, () => repo.trash(e.id))
  const restore = (e: Entry) => optimistic(e.id, { trashed_at: null }, () => repo.restore(e.id))

  async function purge(e: Entry) {
    byId.delete(e.id)
    try {
      await repo.purge(e.id)
    } catch (err) {
      byId.set(e.id, e)
      throw err
    }
  }

  async function emptyTrash() {
    const trashed = [...byId.values()].filter((e) => e.trashed_at)
    trashed.forEach((e) => byId.delete(e.id))
    try {
      await repo.emptyTrash()
    } catch (err) {
      trashed.forEach((e) => byId.set(e.id, e))
      throw err
    }
  }

  const toggleItem = (e: Entry, itemId: string) =>
    optimistic(e.id, { content: toggled(e.content, itemId) }, () => repo.toggleItem(e.id, itemId))

  const setLabels = (e: Entry, labelIds: string[]) =>
    optimistic(e.id, { label_ids: labelIds }, () => repo.setLabels(e.id, labelIds))

  /** Realtime delta from another tab/device. Anything we already have at that version is an
   *  echo; otherwise refetch the entry (events never carry content). */
  async function applyEvent(ev: RealtimeEvent) {
    switch (ev.type) {
      case 'entry.purged':
        if (ev.id) byId.delete(ev.id)
        return
      case 'trash.emptied':
        for (const id of (ev.patch?.ids as string[] | undefined) ?? []) byId.delete(id)
        return
      case 'entry.created':
      case 'entry.updated':
      case 'entry.trashed':
      case 'entry.restored':
      case 'checklist.toggled': {
        if (!ev.id) return
        const known = byId.get(ev.id)
        if (known && ev.version !== undefined && known.version >= ev.version) return
        await fetch(ev.id)
      }
    }
  }

  /** After reconnecting: reload every feed that was on screen. */
  async function resync() {
    const loaded = [...feeds.entries()].filter(([, s]) => s.loaded)
    await Promise.all(
      loaded.map(([key]) => {
        const f = filters.get(key)
        return f ? loadMore(f, true) : undefined
      }),
    )
  }

  function clear() {
    byId.clear()
    feeds.clear()
    filters.clear()
  }

  return {
    byId,
    error,
    feed,
    feedState,
    loadMore,
    fetch,
    create,
    save,
    togglePin,
    setColor,
    setArchived,
    setReminder,
    trash,
    restore,
    purge,
    emptyTrash,
    toggleItem,
    setLabels,
    applyEvent,
    resync,
    clear,
  }
})
