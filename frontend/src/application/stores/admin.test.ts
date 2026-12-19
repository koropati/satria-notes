import { createPinia, setActivePinia } from 'pinia'
import { createApp } from 'vue'
import { describe, expect, it, vi } from 'vitest'

import type { ManagedUser } from '@/domain/types'
import { SERVICES } from '../container'
import type { AdminGateway, Services } from '../ports'
import { useAdminStore } from './admin'

const u = (id: string, p: Partial<ManagedUser> = {}): ManagedUser => ({
  id,
  email: `${id}@x.com`,
  name: id,
  role: 'user',
  status: 'active',
  created_at: '2026-12-01T00:00:00Z',
  last_login_at: null,
  storage_bytes: 0,
  activated: true,
  ...p,
})

function setup(admin: Partial<AdminGateway>) {
  const app = createApp({})
  const pinia = createPinia()
  const full = { metrics: vi.fn(async () => ({})), ...admin } as unknown as AdminGateway
  app.provide(SERVICES, { admin: full } as unknown as Services).use(pinia)
  setActivePinia(pinia)
  return app.runWithContext(() => useAdminStore())
}

describe('admin store', () => {
  it('pages, replaces updated rows and ignores stale searches', async () => {
    let slow!: () => void
    const users = vi.fn<AdminGateway['users']>(async (q, cursor) => {
      if (q.q === 'old') await new Promise<void>((r) => (slow = r))
      if (q.q === 'old') return { items: [u('stale')], next_cursor: null }
      return cursor ? { items: [u('b')], next_cursor: null } : { items: [u('a')], next_cursor: 'c1' }
    })
    const store = setup({ users, update: async (id) => u(id, { status: 'suspended' }) })

    store.query.q = 'old'
    const stale = store.load()
    store.query.q = 'new'
    await store.load()
    slow()
    await stale
    expect(store.users.map((x) => x.id)).toEqual(['a'])

    await store.more()
    expect(store.users.map((x) => x.id)).toEqual(['a', 'b'])
    expect(store.cursor).toBeNull()

    await store.update('b', { status: 'suspended' })
    expect(store.users[1]!.status).toBe('suspended')
  })

  it('puts invited users first and drops deleted ones', async () => {
    const store = setup({
      users: async () => ({ items: [u('a')], next_cursor: null }),
      invite: async (name) => ({ user: u(name, { activated: false }), link: 'https://x/reset-password?token=t' }),
      remove: async () => undefined,
    })
    await store.load()
    expect(await store.invite('w', 'w@x.com', 'user')).toContain('token=t')
    expect(store.users.map((x) => x.id)).toEqual(['w', 'a'])
    await store.remove('a')
    expect(store.users.map((x) => x.id)).toEqual(['w'])
  })
})
