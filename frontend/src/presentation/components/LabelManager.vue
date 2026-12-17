<script setup lang="ts">
import { Check, Plus, Trash2, X } from '@lucide/vue'
import { ref, watch } from 'vue'

import { useLabelsStore } from '@/application/stores/labels'
import { useUiStore } from '@/application/stores/ui'

const labels = useLabelsStore()
const ui = useUiStore()
const dialog = ref<HTMLDialogElement | null>(null)
const name = ref('')
const edits = ref<Record<string, string>>({})

watch(
  () => ui.labelManagerOpen,
  (open) => {
    if (open) {
      edits.value = Object.fromEntries(labels.items.map((l) => [l.id, l.name]))
      dialog.value?.showModal()
    } else dialog.value?.close()
  },
)

async function attempt(fn: () => Promise<unknown>) {
  try {
    await fn()
  } catch (e) {
    ui.toast(e instanceof Error ? e.message : 'Gagal', 'error')
  }
}

const create = () =>
  attempt(async () => {
    const l = await labels.create(name.value.trim())
    edits.value[l.id] = l.name
    name.value = ''
  })
</script>

<template>
  <dialog
    ref="dialog"
    class="m-auto w-[min(24rem,calc(100vw-1rem))] rounded-2xl border border-stone-200 bg-white p-0 text-stone-900 shadow-2xl dark:border-stone-800 dark:bg-stone-900 dark:text-stone-100"
    aria-label="Kelola label"
    @close="ui.labelManagerOpen = false"
  >
    <div class="flex items-center justify-between px-5 pt-4">
      <h2 class="font-semibold">Kelola label</h2>
      <button class="icon-btn -mr-2" aria-label="Tutup" @click="ui.labelManagerOpen = false"><X class="size-5" /></button>
    </div>
    <form class="flex gap-2 px-5 pt-3" @submit.prevent="name.trim() && create()">
      <input v-model="name" class="field" placeholder="Label baru" maxlength="50" />
      <button class="btn-primary px-3" :disabled="!name.trim()" aria-label="Buat label"><Plus class="size-4" /></button>
    </form>
    <ul class="max-h-80 overflow-y-auto px-3 py-3">
      <li v-for="l in labels.sorted" :key="l.id" class="flex items-center gap-1 rounded-lg px-2 py-1 hover:bg-stone-100 dark:hover:bg-stone-800">
        <input
          v-model="edits[l.id]"
          class="min-w-0 flex-1 bg-transparent py-1 text-sm outline-none"
          maxlength="50"
          :aria-label="`Nama label ${l.name}`"
          @keydown.enter="edits[l.id]?.trim() && attempt(() => labels.rename(l.id, edits[l.id]!.trim()))"
        />
        <button
          v-if="edits[l.id]?.trim() && edits[l.id]!.trim() !== l.name"
          class="icon-btn size-8"
          aria-label="Simpan nama"
          @click="attempt(() => labels.rename(l.id, edits[l.id]!.trim()))"
        >
          <Check class="size-4" />
        </button>
        <button class="icon-btn size-8" :aria-label="`Hapus label ${l.name}`" @click="attempt(() => labels.remove(l.id))">
          <Trash2 class="size-4" />
        </button>
      </li>
      <li v-if="!labels.items.length" class="px-2 py-4 text-center text-sm text-stone-500">Belum ada label.</li>
    </ul>
  </dialog>
</template>
