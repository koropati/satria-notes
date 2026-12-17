<script setup lang="ts">
// Ctrl/⌘+K: actions + instant encrypted search. Arrow keys move, Enter runs, Esc closes.
import { Archive, FileText, Moon, Plus, Search, Sun, Tag, Trash2 } from '@lucide/vue'
import { computed, nextTick, ref, watch, type Component } from 'vue'
import { useRouter } from 'vue-router'

import { useServices } from '@/application/container'
import { useLabelsStore } from '@/application/stores/labels'
import { useUiStore } from '@/application/stores/ui'
import { plainPreview } from '@/domain/entries'
import type { Entry } from '@/domain/types'

interface Item {
  key: string
  label: string
  hint?: string
  icon: Component
  run: () => void
}

const ui = useUiStore()
const labels = useLabelsStore()
const router = useRouter()
const { entries } = useServices()
const dialog = ref<HTMLDialogElement | null>(null)
const input = ref<HTMLInputElement | null>(null)
const query = ref('')
const results = ref<Entry[]>([])
const active = ref(0)
const searching = ref(false)
let debounce: ReturnType<typeof setTimeout> | undefined
let seq = 0

function go(to: Parameters<typeof router.push>[0]) {
  ui.paletteOpen = false
  void router.push(to)
}

const actions = computed<Item[]>(() => [
  { key: 'new', label: 'Catatan baru', hint: 'N', icon: Plus, run: () => (go({ name: 'notes' }), ui.composeRequest++) },
  { key: 'notes', label: 'Buka catatan', icon: FileText, run: () => go({ name: 'notes' }) },
  { key: 'archive', label: 'Buka arsip', icon: Archive, run: () => go({ name: 'archive' }) },
  { key: 'trash', label: 'Buka sampah', icon: Trash2, run: () => go({ name: 'trash' }) },
  {
    key: 'theme',
    label: ui.theme === 'dark' ? 'Tema terang' : 'Tema gelap',
    icon: ui.theme === 'dark' ? Sun : Moon,
    run: () => {
      ui.theme = ui.theme === 'dark' ? 'light' : 'dark'
      ui.paletteOpen = false
    },
  },
  ...labels.sorted.map((l) => ({ key: `label-${l.id}`, label: `Label: ${l.name}`, icon: Tag, run: () => go({ name: 'label', params: { label: l.id } }) })),
])

const items = computed<Item[]>(() => {
  const q = query.value.trim().toLowerCase()
  const acts = actions.value.filter((a) => !q || a.label.toLowerCase().includes(q))
  const notes = results.value.map((e) => ({
    key: e.id,
    label: e.title || plainPreview(e, 60) || 'Tanpa judul',
    hint: e.kind === 'diary' ? 'Diary' : undefined,
    icon: FileText,
    run: () => {
      ui.paletteOpen = false
      void router.push({ query: { note: e.id } })
    },
  }))
  return [...notes, ...acts]
})

watch(query, (q) => {
  active.value = 0
  clearTimeout(debounce)
  if (q.trim().length < 2) {
    results.value = []
    return
  }
  debounce = setTimeout(async () => {
    const mine = ++seq
    searching.value = true
    try {
      const found = await entries.search(q.trim())
      if (mine === seq) results.value = found.slice(0, 20)
    } catch {
      if (mine === seq) results.value = []
    } finally {
      if (mine === seq) searching.value = false
    }
  }, 180)
})

watch(
  () => ui.paletteOpen,
  async (open) => {
    if (open) {
      query.value = ''
      results.value = []
      dialog.value?.showModal()
      await nextTick()
      input.value?.focus()
    } else dialog.value?.close()
  },
)

function move(d: number) {
  const n = items.value.length
  if (n) active.value = (active.value + d + n) % n
}
</script>

<template>
  <dialog
    ref="dialog"
    class="mx-auto mt-[12vh] w-[min(36rem,calc(100vw-1rem))] max-w-none rounded-2xl border border-stone-200 bg-white p-0 text-stone-900 shadow-2xl dark:border-stone-800 dark:bg-stone-900 dark:text-stone-100"
    aria-label="Perintah dan pencarian"
    @close="ui.paletteOpen = false"
    @click.self="ui.paletteOpen = false"
  >
    <div class="flex items-center gap-3 border-b border-stone-200 px-4 dark:border-stone-800">
      <Search class="size-5 text-stone-400" />
      <input
        ref="input"
        v-model="query"
        class="h-14 flex-1 bg-transparent text-base outline-none placeholder:text-stone-400"
        placeholder="Cari catatan atau perintah…"
        role="combobox"
        aria-expanded="true"
        aria-controls="palette-list"
        :aria-activedescendant="items[active] ? `pi-${items[active]!.key}` : undefined"
        @keydown.down.prevent="move(1)"
        @keydown.up.prevent="move(-1)"
        @keydown.enter.prevent="items[active]?.run()"
      />
      <span v-if="searching" class="size-4 animate-spin rounded-full border-2 border-stone-300 border-t-stone-600" />
    </div>
    <ul id="palette-list" role="listbox" class="max-h-[50vh] overflow-y-auto p-2">
      <li
        v-for="(item, i) in items"
        :id="`pi-${item.key}`"
        :key="item.key"
        role="option"
        :aria-selected="i === active"
        class="flex cursor-pointer items-center gap-3 rounded-lg px-3 py-2.5 text-sm"
        :class="i === active ? 'bg-stone-100 dark:bg-stone-800' : ''"
        @mousemove="active = i"
        @click="item.run()"
      >
        <component :is="item.icon" class="size-4 shrink-0 text-stone-500" />
        <span class="min-w-0 flex-1 truncate">{{ item.label }}</span>
        <kbd v-if="item.hint" class="rounded border border-stone-300 px-1.5 text-xs text-stone-500 dark:border-stone-700">{{ item.hint }}</kbd>
      </li>
      <li v-if="!items.length" class="px-3 py-6 text-center text-sm text-stone-500">Tidak ada hasil.</li>
    </ul>
  </dialog>
</template>
