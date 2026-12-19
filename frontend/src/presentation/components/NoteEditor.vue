<script setup lang="ts">
// Full editor in a native <dialog>. Autosaves 800 ms after typing stops; a conflict with another
// device is resolved by re-applying this edit on the latest version (and saying so).
import { Archive, ArchiveRestore, Eye, Pencil, Pin, PinOff, RotateCcw, Trash2, X } from '@lucide/vue'
import { computed, nextTick, onBeforeUnmount, ref, watch } from 'vue'

import { useEntriesStore } from '@/application/stores/entries'
import { useUiStore } from '@/application/stores/ui'
import { cloneContent, convertFormat, emptyContent } from '@/domain/entries'
import type { BodyFormat, Entry, EntryContent } from '@/domain/types'
import { relativeTime } from '../composables/dom'
import { NOTE_COLOR_CLASS } from '../noteColors'
import ChecklistEditor from './ChecklistEditor.vue'
import ColorPicker from './ColorPicker.vue'
import LabelPicker from './LabelPicker.vue'
import ReminderChip from './ReminderChip.vue'
import ReminderPicker from './ReminderPicker.vue'
import MarkdownView from './MarkdownView.vue'

const props = defineProps<{ id: string | null }>()
const emit = defineEmits<{ close: [] }>()
const store = useEntriesStore()
const ui = useUiStore()

const dialog = ref<HTMLDialogElement | null>(null)
const title = ref('')
const content = ref<EntryContent>(emptyContent())
const version = ref(0)
const preview = ref(false)
const ready = ref(false)
let dirty = false
let saving: Promise<void> | null = null
let timer: ReturnType<typeof setTimeout> | undefined

const entry = computed<Entry | undefined>(() => (props.id ? store.byId.get(props.id) : undefined))
const trashed = computed(() => !!entry.value?.trashed_at)
const formats: Array<{ value: BodyFormat; label: string }> = [
  { value: 'text', label: 'Teks' },
  { value: 'markdown', label: 'Markdown' },
  { value: 'checklist', label: 'Checklist' },
]

async function load(id: string) {
  ready.value = false
  const e = store.byId.get(id) ?? (await store.fetch(id).catch(() => null))
  if (!e) {
    ui.toast('Catatan tidak ditemukan', 'error')
    return emit('close')
  }
  title.value = e.title
  content.value = cloneContent(e.content)
  version.value = e.version
  preview.value = e.content.format === 'markdown' && !!e.content.text
  dirty = false
  if (!dialog.value?.open) dialog.value?.showModal()
  await nextTick()
  ready.value = true
}

async function flush() {
  clearTimeout(timer)
  if (saving) await saving
  if (!dirty || !props.id) return
  dirty = false
  ui.save = 'saving'
  const id = props.id
  saving = store
    .save(id, { version: version.value, title: title.value, content: content.value })
    .then(({ entry: saved, overwrote }) => {
      version.value = saved.version
      ui.save = 'saved'
      if (overwrote) ui.toast('Catatan ini juga diubah di perangkat lain; versimu yang disimpan.')
    })
    .catch((e: unknown) => {
      dirty = true
      ui.save = 'error'
      ui.toast(e instanceof Error ? e.message : 'Gagal menyimpan', 'error')
    })
    .finally(() => {
      saving = null
    })
  await saving
}

watch(
  [title, content],
  () => {
    if (!ready.value || trashed.value) return
    dirty = true
    ui.save = 'idle'
    clearTimeout(timer)
    timer = setTimeout(() => void flush(), 800)
  },
  { deep: true },
)

watch(
  () => props.id,
  async (id, old) => {
    if (old) await flush()
    if (id) await load(id)
    else dialog.value?.close()
  },
  { immediate: true },
)

async function close() {
  await flush()
  dialog.value?.close()
  emit('close')
}

function setFormat(f: BodyFormat) {
  content.value = convertFormat(content.value, f)
  preview.value = false
}

async function act(action: (e: Entry) => Promise<unknown>, message?: string, closeAfter = false) {
  const e = entry.value
  if (!e) return
  try {
    await flush()
    await action(store.byId.get(e.id) ?? e)
    if (message) ui.toast(message)
    if (closeAfter) await close()
  } catch (err) {
    ui.toast(err instanceof Error ? err.message : 'Gagal', 'error')
  }
}

onBeforeUnmount(() => void flush())
</script>

<template>
  <dialog
    ref="dialog"
    class="m-auto w-[min(42rem,calc(100vw-1rem))] max-w-none rounded-2xl border p-0 text-stone-900 shadow-2xl backdrop:bg-black/40 dark:text-stone-100"
    :class="NOTE_COLOR_CLASS[entry?.color ?? 'none']"
    aria-label="Editor catatan"
    @cancel.prevent="close"
    @click.self="close"
  >
    <div v-if="entry" class="flex max-h-[min(85dvh,52rem)] flex-col">
      <div class="flex items-start gap-1 px-5 pt-4">
        <input
          v-model="title"
          :readonly="trashed"
          class="min-w-0 flex-1 bg-transparent py-1 text-lg font-semibold outline-none placeholder:text-stone-400"
          placeholder="Judul"
          maxlength="500"
        />
        <button v-if="!trashed" class="icon-btn" :aria-label="entry.pinned ? 'Lepas sematan' : 'Sematkan'" @click="act((e) => store.togglePin(e))">
          <PinOff v-if="entry.pinned" class="size-[18px]" />
          <Pin v-else class="size-[18px]" />
        </button>
        <button class="icon-btn -mr-2" aria-label="Tutup" @click="close"><X class="size-5" /></button>
      </div>

      <div v-if="!trashed" class="flex items-center gap-1 px-4 pt-2">
        <div class="inline-flex rounded-lg bg-stone-900/6 p-0.5 text-xs dark:bg-white/8" role="tablist" aria-label="Format">
          <button
            v-for="f in formats"
            :key="f.value"
            role="tab"
            :aria-selected="content.format === f.value"
            class="rounded-md px-2.5 py-1 font-medium transition-colors"
            :class="content.format === f.value ? 'bg-white shadow-sm dark:bg-stone-700' : 'text-stone-500'"
            @click="setFormat(f.value)"
          >
            {{ f.label }}
          </button>
        </div>
        <button v-if="content.format === 'markdown'" class="btn-ghost ml-auto px-2 py-1 text-xs" @click="preview = !preview">
          <component :is="preview ? Pencil : Eye" class="size-4" /> {{ preview ? 'Tulis' : 'Pratinjau' }}
        </button>
      </div>

      <div class="min-h-40 flex-1 overflow-y-auto px-5 py-3">
        <ChecklistEditor v-if="content.format === 'checklist'" v-model="content.items" :readonly="trashed" />
        <MarkdownView v-else-if="content.format === 'markdown' && (preview || trashed)" :source="content.text || '*Kosong*'" />
        <textarea
          v-else
          v-model="content.text"
          :readonly="trashed"
          class="block h-full min-h-60 w-full resize-none bg-transparent text-[15px] leading-relaxed outline-none placeholder:text-stone-400"
          :class="{ 'font-mono text-sm': content.format === 'markdown' }"
          :placeholder="content.format === 'markdown' ? '# Judul\n\nTulis dengan **Markdown**…' : 'Tulis catatan…'"
        />
      </div>

      <div v-if="entry.reminder_at" class="px-5 pb-2">
        <ReminderChip :at="entry.reminder_at" :removable="!trashed" @remove="act((e) => store.setReminder(e, null), 'Pengingat dihapus')" />
      </div>
      <div class="flex items-center gap-0.5 border-t border-stone-900/8 px-3 py-2 dark:border-white/8">
        <template v-if="trashed">
          <button class="btn-ghost" @click="act((e) => store.restore(e), 'Dipulihkan')"><RotateCcw class="size-4" /> Pulihkan</button>
        </template>
        <template v-else>
          <ReminderPicker :model-value="entry.reminder_at" @update:model-value="(at) => act((e) => store.setReminder(e, at))" />
          <ColorPicker :model-value="entry.color" @update:model-value="(c) => act((e) => store.setColor(e, c))" />
          <LabelPicker :model-value="entry.label_ids" @update:model-value="(ids) => act((e) => store.setLabels(e, ids))" />
          <button class="icon-btn" :aria-label="entry.archived ? 'Keluarkan dari arsip' : 'Arsipkan'" @click="act((e) => store.setArchived(e, !e.archived), entry.archived ? 'Dikeluarkan dari arsip' : 'Diarsipkan', true)">
            <ArchiveRestore v-if="entry.archived" class="size-[18px]" />
            <Archive v-else class="size-[18px]" />
          </button>
          <button class="icon-btn" aria-label="Pindahkan ke sampah" @click="act((e) => store.trash(e), 'Dipindahkan ke sampah', true)">
            <Trash2 class="size-[18px]" />
          </button>
        </template>
        <span class="ml-auto text-xs text-stone-500">Diubah {{ relativeTime(entry.updated_at) }}</span>
      </div>
    </div>
  </dialog>
</template>
