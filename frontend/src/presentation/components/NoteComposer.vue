<script setup lang="ts">
// Keep-style "Take a note…" box. Saves when it closes (outside click, Esc, Close) unless empty.
import { ListChecks, Pin, PinOff } from '@lucide/vue'
import { nextTick, ref, watch } from 'vue'

import { useEntriesStore } from '@/application/stores/entries'
import { useUiStore } from '@/application/stores/ui'
import { convertFormat, emptyContent, isBlank } from '@/domain/entries'
import { reminderPresets } from '@/domain/reminders'
import type { EntryContent, NoteColor } from '@/domain/types'
import { useClickOutside } from '../composables/dom'
import { NOTE_COLOR_CLASS } from '../noteColors'
import ChecklistEditor from './ChecklistEditor.vue'
import ColorPicker from './ColorPicker.vue'
import LabelPicker from './LabelPicker.vue'
import ReminderChip from './ReminderChip.vue'
import ReminderPicker from './ReminderPicker.vue'

/** `withReminder`: the Reminders view, where new notes start with tomorrow 08:00 (like Keep). */
const props = defineProps<{ label?: string; withReminder?: boolean }>()
const store = useEntriesStore()
const ui = useUiStore()
const expanded = ref(false)
const title = ref('')
const content = ref<EntryContent>(emptyContent())
const color = ref<NoteColor | null>(null)
const pinned = ref(false)
const labelIds = ref<string[]>([])
const reminderAt = ref<string | null>(null)
const root = ref<HTMLElement | null>(null)
const body = ref<HTMLTextAreaElement | null>(null)

function reset() {
  title.value = ''
  content.value = emptyContent()
  color.value = null
  pinned.value = false
  labelIds.value = props.label ? [props.label] : []
  reminderAt.value = props.withReminder ? (reminderPresets().find((p) => p.label === 'Besok')?.at.toISOString() ?? null) : null
}
reset()

async function expand(format: EntryContent['format'] = 'text') {
  expanded.value = true
  content.value = convertFormat(content.value, format)
  await nextTick()
  if (format === 'text') body.value?.focus()
}

async function close() {
  if (!expanded.value) return
  expanded.value = false
  if (isBlank(title.value, content.value)) return reset()
  const draft = {
    kind: 'note' as const,
    title: title.value,
    content: content.value,
    color: color.value,
    pinned: pinned.value,
    label_ids: labelIds.value,
    reminder_at: reminderAt.value,
  }
  reset()
  try {
    await store.create(draft)
  } catch (e) {
    // Put the draft back so nothing typed is lost.
    title.value = draft.title
    content.value = draft.content
    color.value = draft.color
    pinned.value = draft.pinned
    labelIds.value = draft.label_ids
    reminderAt.value = draft.reminder_at
    expanded.value = true
    ui.toast(e instanceof Error ? e.message : 'Gagal menyimpan catatan', 'error')
  }
}

function grow(e: Event) {
  const t = e.target as HTMLTextAreaElement
  t.style.height = 'auto'
  t.style.height = `${t.scrollHeight}px`
}

useClickOutside(root, () => void close())
watch(() => ui.composeRequest, () => void expand())
watch(() => props.label, reset)
</script>

<template>
  <div ref="root" class="mx-auto mb-8 max-w-xl">
    <div
      v-if="!expanded"
      class="flex items-center rounded-xl border border-stone-200 bg-white shadow-sm dark:border-stone-800 dark:bg-stone-900"
    >
      <button class="flex-1 px-4 py-3 text-left text-sm text-stone-500" @click="expand()">Tulis catatan…</button>
      <button class="icon-btn mr-1" title="Checklist baru" aria-label="Checklist baru" @click="expand('checklist')">
        <ListChecks class="size-5" />
      </button>
    </div>
    <div
      v-else
      class="animate-in rounded-xl border shadow-lg"
      :class="NOTE_COLOR_CLASS[color ?? 'none']"
      @keydown.esc.stop="close()"
    >
      <div class="flex items-start gap-1 px-4 pt-3">
        <input v-model="title" class="min-w-0 flex-1 bg-transparent py-1 font-medium outline-none placeholder:text-stone-400" placeholder="Judul" maxlength="500" />
        <button class="icon-btn -mr-2" :aria-label="pinned ? 'Lepas sematan' : 'Sematkan'" @click="pinned = !pinned">
          <PinOff v-if="pinned" class="size-[18px]" />
          <Pin v-else class="size-[18px]" />
        </button>
      </div>
      <div class="px-4 py-2">
        <ChecklistEditor v-if="content.format === 'checklist'" v-model="content.items" />
        <textarea
          v-else
          ref="body"
          v-model="content.text"
          rows="3"
          class="block w-full resize-none bg-transparent text-sm outline-none placeholder:text-stone-400"
          placeholder="Tulis catatan…"
          @input="grow"
        />
      </div>
      <div v-if="reminderAt" class="px-4 pb-2">
        <ReminderChip :at="reminderAt" removable @remove="reminderAt = null" />
      </div>
      <div class="flex items-center gap-0.5 px-2 pb-2">
        <ReminderPicker v-model="reminderAt" />
        <ColorPicker v-model="color" />
        <LabelPicker v-model="labelIds" />
        <button
          class="icon-btn"
          :title="content.format === 'checklist' ? 'Ubah ke teks' : 'Ubah ke checklist'"
          :aria-label="content.format === 'checklist' ? 'Ubah ke teks' : 'Ubah ke checklist'"
          @click="content = convertFormat(content, content.format === 'checklist' ? 'text' : 'checklist')"
        >
          <ListChecks class="size-[18px]" />
        </button>
        <button class="btn-ghost ml-auto" @click="close()">Tutup</button>
      </div>
    </div>
  </div>
</template>
