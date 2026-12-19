<script setup lang="ts">
// Keep-style "Remind me" popover: quick presets, a custom date & time, or remove.
import { BellPlus, BellRing, ChevronLeft, Clock, X } from '@lucide/vue'
import { computed, ref } from 'vue'

import { useNotificationsStore } from '@/application/stores/notifications'
import { useUiStore } from '@/application/stores/ui'
import { reminderPresets, toLocalInput } from '@/domain/reminders'
import { useClickOutside } from '../composables/dom'

const props = defineProps<{ modelValue: string | null; placement?: 'up' | 'down' }>()
const emit = defineEmits<{ 'update:modelValue': [string | null] }>()
const notif = useNotificationsStore()
const ui = useUiStore()
const open = ref(false)
const custom = ref(false)
const value = ref('')
const root = ref<HTMLElement | null>(null)
useClickOutside(root, () => (open.value = false))
const presets = computed(() => (open.value ? reminderPresets() : []))

function toggle() {
  open.value = !open.value
  custom.value = false
  value.value = toLocalInput(props.modelValue ? new Date(props.modelValue) : reminderPresets()[0]!.at)
}

function pick(at: Date | null) {
  emit('update:modelValue', at ? at.toISOString() : null)
  open.value = false
  // Ask once, from this click, so the reminder can actually reach the user.
  if (at && notif.status === 'off') {
    notif.enable().then(
      (s) => s === 'denied' && ui.toast('Notifikasi diblokir browser. Pengingat hanya tampil di aplikasi.', 'error'),
      () => undefined,
    )
  }
}

function pickCustom() {
  const d = new Date(value.value)
  if (Number.isNaN(d.getTime())) return
  pick(d)
}
</script>

<template>
  <div ref="root" class="relative" @click.stop>
    <button type="button" class="icon-btn" title="Ingatkan saya" aria-label="Ingatkan saya" :aria-expanded="open" @click="toggle">
      <BellRing v-if="modelValue" class="size-[18px]" />
      <BellPlus v-else class="size-[18px]" />
    </button>
    <div
      v-if="open"
      class="popover left-0 w-72 py-2 text-sm"
      :class="placement === 'down' ? 'top-11' : 'bottom-11'"
      role="dialog"
      aria-label="Pengingat"
    >
      <template v-if="!custom">
        <p class="px-3 pt-1 pb-2 font-medium">Pengingat:</p>
        <button
          v-for="p in presets"
          :key="p.label"
          type="button"
          class="flex w-full items-center justify-between px-3 py-2 text-left hover:bg-stone-100 dark:hover:bg-stone-800"
          @click="pick(p.at)"
        >
          <span>{{ p.label }}</span><span class="text-stone-500">{{ p.hint }}</span>
        </button>
        <button type="button" class="flex w-full items-center gap-3 px-3 py-2 text-left hover:bg-stone-100 dark:hover:bg-stone-800" @click="custom = true">
          <Clock class="size-4" /> Pilih tanggal &amp; waktu
        </button>
        <button v-if="modelValue" type="button" class="flex w-full items-center gap-3 px-3 py-2 text-left text-red-600 hover:bg-stone-100 dark:hover:bg-stone-800" @click="pick(null)">
          <X class="size-4" /> Hapus pengingat
        </button>
        <p v-if="notif.status === 'unsupported'" class="px-3 pt-2 text-xs text-stone-500">
          Notifikasi tidak tersedia di sini. Pasang aplikasinya (di iPhone: Bagikan → Tambahkan ke Layar Utama).
        </p>
        <p v-else-if="notif.status === 'denied'" class="px-3 pt-2 text-xs text-stone-500">Notifikasi diblokir di pengaturan browser.</p>
      </template>
      <form v-else class="space-y-3 px-3" @submit.prevent="pickCustom">
        <button type="button" class="-ml-1 flex items-center gap-1 pt-1 font-medium" @click="custom = false">
          <ChevronLeft class="size-4" /> Pilih tanggal &amp; waktu
        </button>
        <input v-model="value" type="datetime-local" required class="field" aria-label="Tanggal dan waktu pengingat" />
        <div class="flex justify-end"><button class="btn-primary">Simpan</button></div>
      </form>
    </div>
  </div>
</template>
