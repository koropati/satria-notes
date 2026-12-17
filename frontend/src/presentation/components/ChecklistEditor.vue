<script setup lang="ts">
// Keyboard-first checklist: Enter adds the next item, Backspace on an empty item removes it.
import { ChevronDown, Plus, X } from '@lucide/vue'
import { computed, nextTick, ref } from 'vue'

import { newItem } from '@/domain/entries'
import type { ChecklistItem } from '@/domain/types'

const items = defineModel<ChecklistItem[]>({ required: true })
defineProps<{ readonly?: boolean }>()
const showDone = ref(true)
const list = ref<HTMLElement | null>(null)

const open = computed(() => items.value.filter((i) => !i.checked))
const done = computed(() => items.value.filter((i) => i.checked))

function update(id: string, patch: Partial<ChecklistItem>) {
  items.value = items.value.map((i) => (i.id === id ? { ...i, ...patch } : i))
}

async function focusItem(id: string) {
  await nextTick()
  list.value?.querySelector<HTMLInputElement>(`[data-item="${id}"]`)?.focus()
}

function addAfter(id?: string) {
  const item = newItem()
  const at = id ? items.value.findIndex((i) => i.id === id) + 1 : items.value.length
  items.value = [...items.value.slice(0, at), item, ...items.value.slice(at)]
  void focusItem(item.id)
}

function remove(id: string, focusPrev = false) {
  const idx = open.value.findIndex((i) => i.id === id)
  const prev = open.value[idx - 1]
  items.value = items.value.filter((i) => i.id !== id)
  if (focusPrev && prev) void focusItem(prev.id)
}

function onBackspace(e: KeyboardEvent, item: ChecklistItem) {
  if (item.text === '') {
    e.preventDefault()
    remove(item.id, true)
  }
}
</script>

<template>
  <div ref="list" class="space-y-0.5">
    <div v-for="item in open" :key="item.id" class="group flex items-center gap-2 rounded-md px-1">
      <input
        type="checkbox"
        class="size-4 shrink-0 accent-accent-600"
        :checked="false"
        :disabled="readonly"
        :aria-label="`Tandai selesai: ${item.text}`"
        @change="update(item.id, { checked: true })"
      />
      <input
        :value="item.text"
        :data-item="item.id"
        :readonly="readonly"
        class="min-w-0 flex-1 bg-transparent py-1 text-sm outline-none"
        placeholder="Item"
        maxlength="2000"
        @input="update(item.id, { text: ($event.target as HTMLInputElement).value })"
        @keydown.enter.prevent="addAfter(item.id)"
        @keydown.backspace="onBackspace($event, item)"
      />
      <button v-if="!readonly" type="button" class="icon-btn size-7 opacity-0 group-hover:opacity-100 focus:opacity-100" aria-label="Hapus item" @click="remove(item.id)">
        <X class="size-4" />
      </button>
    </div>
    <button v-if="!readonly" type="button" class="flex w-full items-center gap-2 rounded-md px-1 py-1 text-sm text-stone-500 hover:text-stone-800 dark:hover:text-stone-200" @click="addAfter()">
      <Plus class="size-4" /> Tambah item
    </button>
    <template v-if="done.length">
      <button type="button" class="mt-2 flex items-center gap-1 px-1 text-xs font-medium text-stone-500" @click="showDone = !showDone">
        <ChevronDown class="size-4 transition-transform" :class="{ '-rotate-90': !showDone }" />
        {{ done.length }} item selesai
      </button>
      <div v-if="showDone" class="border-t border-stone-900/10 pt-1 dark:border-white/10">
        <div v-for="item in done" :key="item.id" class="group flex items-center gap-2 rounded-md px-1">
          <input
            type="checkbox"
            class="size-4 shrink-0 accent-accent-600"
            checked
            :disabled="readonly"
            :aria-label="`Batalkan: ${item.text}`"
            @change="update(item.id, { checked: false })"
          />
          <span class="min-w-0 flex-1 py-1 text-sm text-stone-500 line-through">{{ item.text }}</span>
          <button v-if="!readonly" type="button" class="icon-btn size-7 opacity-0 group-hover:opacity-100 focus:opacity-100" aria-label="Hapus item" @click="remove(item.id)">
            <X class="size-4" />
          </button>
        </div>
      </div>
    </template>
  </div>
</template>
