import { createPinia, setActivePinia } from 'pinia'
import { createApp } from 'vue'
import { beforeEach, describe, expect, it, vi, type Mock } from 'vitest'

import { emptyContent } from '@/domain/entries'
import { ApiError } from '@/domain/errors'
import type { Entry } from '@/domain/types'
import { SERVICES } from '../container'
import type { EntryRepository, Services } from '../ports'
import { useEntriesStore } from './entries'

const entry = (p: Partial<Entry> = {}): Entry => ({
  id: 'n1',
  kind: 'note',
  title: 'Belanja',
  content: emptyContent(),
  color: null,
  pinned: false,
  archived: false,
  trashed_at: null,
  entry_date: null,
  reminder_at: null,
  version: 1,
  label_ids: [],
  created_at: '2026-12-01T00:00:00Z',
  updated_at: '2026-12-01T00:00:00Z',
  ...p,
})

function setup(repo: Partial<EntryRepository>) {
  const app = createApp({})
  const pinia = createPinia()
  app.provide(SERVICES, { entries: repo } as unknown as Services).use(pinia)
  setActivePinia(pinia)
  return app.runWithContext(() => useEntriesStore())
}

describe('entries store', () => {
  let list: Mock<EntryRepository['list']>
  beforeEach(() => {
    list = vi.fn<EntryRepository['list']>(async () => ({ items: [entry()], next_cursor: null }))
  })

  it('applies optimistic changes and rolls back on failure', async () => {
    let fail!: (e: Error) => void
    const store = setup({ list, update: () => new Promise((_, rej) => (fail = rej)) })
    await store.loadMore({ view: 'active' })
    const pending = store.togglePin(store.byId.get('n1')!)
    expect(store.byId.get('n1')!.pinned).toBe(true)
    fail(new ApiError(0, 'offline'))
    await expect(pending).rejects.toThrow('offline')
    expect(store.byId.get('n1')!.pinned).toBe(false)
  })

  it('moves an entry between feeds instantly when archived', async () => {
    const store = setup({ list, update: async () => entry({ archived: true, version: 2 }) })
    await store.loadMore({ view: 'active' })
    const done = store.setArchived(store.byId.get('n1')!, true)
    expect(store.feed({ view: 'active' })).toHaveLength(0)
    expect(store.feed({ view: 'archived' })).toHaveLength(1)
    await done
  })

  it('re-applies a content edit on the latest version after a 409', async () => {
    const update = vi
      .fn()
      .mockRejectedValueOnce(new ApiError(409, 'changed elsewhere'))
      .mockResolvedValueOnce(entry({ title: 'mine', version: 4 }))
    const store = setup({ list, update, get: async () => entry({ title: 'theirs', version: 3 }) })
    const { entry: saved, overwrote } = await store.save('n1', { version: 1, title: 'mine' })
    expect(overwrote).toBe(true)
    expect(update).toHaveBeenLastCalledWith('n1', { version: 3, title: 'mine' })
    expect(saved.version).toBe(4)
  })

  it('skips realtime echoes it already has and refetches newer ones', async () => {
    const get = vi.fn(async () => entry({ title: 'from phone', version: 2 }))
    const store = setup({ list, get })
    await store.loadMore({ view: 'active' })
    await store.applyEvent({ type: 'entry.updated', id: 'n1', version: 1 })
    expect(get).not.toHaveBeenCalled()
    await store.applyEvent({ type: 'entry.updated', id: 'n1', version: 2 })
    expect(store.byId.get('n1')!.title).toBe('from phone')
    await store.applyEvent({ type: 'entry.purged', id: 'n1' })
    expect(store.byId.has('n1')).toBe(false)
  })

  it('never lets an older response overwrite a newer copy', async () => {
    const store = setup({ list, get: async () => entry({ version: 5, title: 'new' }) })
    await store.fetch('n1')
    list.mockResolvedValueOnce({ items: [entry({ version: 3, title: 'old' })], next_cursor: null })
    await store.loadMore({ view: 'active' }, true)
    expect(store.byId.get('n1')!.title).toBe('new')
  })
})
