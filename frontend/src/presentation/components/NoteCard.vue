<script setup lang="ts">
import { Archive, ArchiveRestore, Pin, PinOff, RotateCcw, Trash2 } from '@lucide/vue'
import { computed, ref } from 'vue'

import { useEntriesStore } from '@/application/stores/entries'
import { useLabelsStore } from '@/application/stores/labels'
import { useUiStore } from '@/application/stores/ui'
import { orderedItems, plainPreview } from '@/domain/entries'
import type { Entry } from '@/domain/types'
import { NOTE_COLOR_CLASS } from '../noteColors'
import ColorPicker from './ColorPicker.vue'
import MarkdownView from './MarkdownView.vue'
import ReminderChip from './ReminderChip.vue'
import ReminderPicker from './ReminderPicker.vue'

const props = defineProps<{ entry: Entry; layout: 'grid' | 'list' }>()
const emit = defineEmits<{ open: [string] }>()
const store = useEntriesStore()
const labels = useLabelsStore()
const ui = useUiStore()
const confirmPurge = ref(false)

const e = computed(() => props.entry)
const trashed = computed(() => e.value.trashed_at !== null)
const items = computed(() => orderedItems(e.value.content.items).slice(0, 8))
const hiddenItems = computed(() => e.value.content.items.length - items.value.length)
const chips = computed(() => e.value.label_ids.map((id) => labels.byId.get(id)).filter((l) => !!l))

async function run(action: () => Promise<unknown>, done?: string, undo?: () => Promise<unknown>) {
  try {
    await action()
    if (done) ui.toast(done, 'info', undo ? { label: 'Urungkan', run: () => void undo() } : undefined)
  } catch (err) {
    ui.toast(err instanceof Error ? err.message : 'Gagal', 'error')
  }
}

function purge() {
  if (!confirmPurge.value) {
    confirmPurge.value = true
    setTimeout(() => (confirmPurge.value = false), 3000)
    return
  }
  void run(() => store.purge(e.value), 'Dihapus permanen')
}
</script>

<template>
  <article
    class="group relative mb-4 cursor-pointer break-inside-avoid rounded-xl border transition-shadow hover:shadow-md focus-visible:shadow-md"
    :class="[NOTE_COLOR_CLASS[e.color ?? 'none'], layout === 'list' ? 'w-full' : '']"
    tabindex="0"
    :aria-label="e.title || 'Catatan tanpa judul'"
    @click="emit('open', e.id)"
    @keydown.enter.self="emit('open', e.id)"
  >
    <!-- Leave room for the pin button when there is no title row to carry it. -->
    <div class="px-4 pt-3 pb-2" :class="{ 'pr-10': !e.title && !trashed }">
      <h3 v-if="e.title" class="pr-8 font-medium break-words">{{ e.title }}</h3>
      <ul v-if="e.content.format === 'checklist'" class="mt-1 space-y-1">
        <li v-for="item in items" :key="item.id" class="flex items-start gap-2 text-sm">
          <input
            type="checkbox"
            class="mt-0.5 size-4 shrink-0 accent-accent-600"
            :checked="item.checked"
            :disabled="trashed"
            :aria-label="item.text"
            @click.stop
            @change="run(() => store.toggleItem(e, item.id))"
          />
          <span :class="item.checked ? 'text-stone-500 line-through' : ''" class="break-words">{{ item.text }}</span>
        </li>
        <li v-if="hiddenItems > 0" class="pl-6 text-xs text-stone-500">+{{ hiddenItems }} item lagi</li>
      </ul>
      <div v-else-if="e.content.format === 'markdown'" class="relative mt-1 max-h-72 overflow-hidden">
        <MarkdownView :source="e.content.text" />
      </div>
      <p v-else-if="e.content.text" class="mt-1 text-sm break-words whitespace-pre-line" :class="layout === 'grid' ? 'line-clamp-[12]' : 'line-clamp-4'">
        {{ plainPreview(e, 1200) }}
      </p>
      <p v-if="!e.title && !e.content.text && !e.content.items.length" class="text-sm text-stone-400">Catatan kosong</p>
      <div v-if="chips.length || e.reminder_at" class="mt-2 flex flex-wrap gap-1">
        <ReminderChip v-if="e.reminder_at" :at="e.reminder_at" :removable="!trashed" @remove="run(() => store.setReminder(e, null), 'Pengingat dihapus')" />
        <span v-for="l in chips" :key="l.id" class="rounded-full bg-stone-900/8 px-2 py-0.5 text-xs dark:bg-white/10">{{ l.name }}</span>
      </div>
    </div>

    <button
      v-if="!trashed"
      class="icon-btn absolute top-1.5 right-1.5 opacity-0 group-hover:opacity-100 focus:opacity-100"
      :class="{ 'opacity-100': e.pinned }"
      :title="e.pinned ? 'Lepas sematan' : 'Sematkan'"
      :aria-label="e.pinned ? 'Lepas sematan' : 'Sematkan'"
      @click.stop="run(() => store.togglePin(e))"
    >
      <PinOff v-if="e.pinned" class="size-[18px]" />
      <Pin v-else class="size-[18px]" />
    </button>

    <div class="flex items-center gap-0.5 px-2 pb-1.5 opacity-100 transition-opacity md:opacity-0 md:group-focus-within:opacity-100 md:group-hover:opacity-100" @click.stop>
      <template v-if="trashed">
        <button class="icon-btn" title="Pulihkan" aria-label="Pulihkan" @click="run(() => store.restore(e), 'Dipulihkan')">
          <RotateCcw class="size-[18px]" />
        </button>
        <button
          class="btn ml-auto px-2 py-1 text-xs"
          :class="confirmPurge ? 'bg-red-600 text-white' : 'text-stone-500 hover:bg-stone-900/8'"
          @click="purge"
        >
          {{ confirmPurge ? 'Yakin hapus permanen?' : 'Hapus permanen' }}
        </button>
      </template>
      <template v-else>
        <ReminderPicker :model-value="e.reminder_at" @update:model-value="(at) => run(() => store.setReminder(e, at))" />
        <ColorPicker :model-value="e.color" @update:model-value="(c) => run(() => store.setColor(e, c))" />
        <button
          class="icon-btn"
          :title="e.archived ? 'Keluarkan dari arsip' : 'Arsipkan'"
          :aria-label="e.archived ? 'Keluarkan dari arsip' : 'Arsipkan'"
          @click="run(() => store.setArchived(e, !e.archived), e.archived ? 'Dikeluarkan dari arsip' : 'Diarsipkan', () => store.setArchived(e, e.archived))"
        >
          <ArchiveRestore v-if="e.archived" class="size-[18px]" />
          <Archive v-else class="size-[18px]" />
        </button>
        <button class="icon-btn" title="Hapus" aria-label="Pindahkan ke sampah" @click="run(() => store.trash(e), 'Dipindahkan ke sampah', () => store.restore(e))">
          <Trash2 class="size-[18px]" />
        </button>
      </template>
    </div>
  </article>
</template>
