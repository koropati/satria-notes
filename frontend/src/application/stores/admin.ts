import { defineStore } from 'pinia'
import { reactive, ref } from 'vue'

import type { ManagedUser, Role, SystemMetrics, UserQuery, UserStatus } from '@/domain/types'
import { useServices } from '../container'

/** Account administration: metadata only; admins never see anyone's notes. */
export const useAdminStore = defineStore('admin', () => {
  const { admin } = useServices()
  const users = ref<ManagedUser[]>([])
  const cursor = ref<string | null>(null)
  const metrics = ref<SystemMetrics | null>(null)
  const query = reactive<UserQuery>({})
  const loading = ref(false)
  let generation = 0

  /** First page for the current query; an older, slower response never overwrites a newer one. */
  async function load() {
    const gen = ++generation
    loading.value = true
    try {
      const page = await admin.users(query)
      if (gen !== generation) return
      users.value = page.items
      cursor.value = page.next_cursor
    } finally {
      if (gen === generation) loading.value = false
    }
  }

  async function more() {
    if (!cursor.value || loading.value) return
    const gen = generation
    loading.value = true
    try {
      const page = await admin.users(query, cursor.value)
      if (gen !== generation) return
      users.value.push(...page.items)
      cursor.value = page.next_cursor
    } finally {
      loading.value = false
    }
  }

  async function loadMetrics() {
    metrics.value = await admin.metrics()
  }

  function replace(u: ManagedUser) {
    const i = users.value.findIndex((x) => x.id === u.id)
    if (i >= 0) users.value[i] = u
  }

  async function update(id: string, change: { role?: Role; status?: UserStatus }) {
    replace(await admin.update(id, change))
    void loadMetrics().catch(() => undefined)
  }

  async function invite(name: string, email: string, role: Role) {
    const inv = await admin.invite(name, email, role)
    users.value.unshift(inv.user)
    void loadMetrics().catch(() => undefined)
    return inv.link
  }

  async function remove(id: string) {
    await admin.remove(id)
    users.value = users.value.filter((u) => u.id !== id)
    void loadMetrics().catch(() => undefined)
  }

  return {
    users,
    cursor,
    metrics,
    query,
    loading,
    load,
    more,
    loadMetrics,
    update,
    invite,
    remove,
    sendReset: (id: string) => admin.sendReset(id),
  }
})
