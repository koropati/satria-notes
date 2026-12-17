import { defineStore } from 'pinia'
import { computed, ref } from 'vue'

import type { Label } from '@/domain/types'
import { useServices } from '../container'

export const useLabelsStore = defineStore('labels', () => {
  const { labels: repo } = useServices()
  const items = ref<Label[]>([])
  const loaded = ref(false)

  const byId = computed(() => new Map(items.value.map((l) => [l.id, l])))
  const sorted = computed(() =>
    [...items.value].sort((a, b) => a.name.localeCompare(b.name, undefined, { sensitivity: 'base' })),
  )

  async function load() {
    items.value = await repo.list()
    loaded.value = true
  }

  async function create(name: string): Promise<Label> {
    const label = await repo.create(name)
    items.value.push(label)
    return label
  }

  async function rename(id: string, name: string) {
    const label = await repo.rename(id, name)
    items.value = items.value.map((l) => (l.id === id ? label : l))
  }

  async function remove(id: string) {
    await repo.remove(id)
    items.value = items.value.filter((l) => l.id !== id)
  }

  return { items, loaded, byId, sorted, load, create, rename, remove }
})
