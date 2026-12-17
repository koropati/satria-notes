<script setup lang="ts">
// Shows a freshly generated recovery key once. Nothing here is stored: once the page is left,
// only the user's own copy can restore their notes after a forgotten password.
import { Check, Copy, Download, KeyRound } from '@lucide/vue'
import { ref } from 'vue'

const props = defineProps<{ recoveryKey: string; email?: string }>()
const emit = defineEmits<{ done: [] }>()
const saved = ref(false)
const copied = ref(false)

async function copy() {
  try {
    await navigator.clipboard.writeText(props.recoveryKey)
    copied.value = true
    setTimeout(() => (copied.value = false), 2000)
  } catch {
    /* clipboard blocked: the user can still select the text */
  }
}

function download() {
  const text = `Satria Notes — recovery key\n${props.email ? `Akun: ${props.email}\n` : ''}\n${props.recoveryKey}\n\nSimpan di tempat aman. Tanpa kunci ini dan tanpa kata sandi, catatan tidak bisa dibuka siapa pun.\n`
  const url = URL.createObjectURL(new Blob([text], { type: 'text/plain' }))
  const a = Object.assign(document.createElement('a'), { href: url, download: 'satria-notes-recovery-key.txt' })
  a.click()
  URL.revokeObjectURL(url)
}
</script>

<template>
  <div class="space-y-5">
    <div class="flex items-start gap-3 rounded-xl bg-amber-50 p-4 text-sm text-amber-900 dark:bg-amber-950/50 dark:text-amber-200">
      <KeyRound class="mt-0.5 size-5 shrink-0" />
      <p>
        Catatanmu dienkripsi di perangkat ini; server tidak bisa membukanya. Kalau lupa kata sandi,
        <strong>hanya recovery key ini</strong> yang bisa menyelamatkan catatanmu. Tidak ada yang bisa
        memulihkannya untukmu, termasuk admin.
      </p>
    </div>
    <p
      class="rounded-xl border border-stone-300 bg-white p-4 text-center font-mono text-[15px] leading-relaxed tracking-wide break-all select-all dark:border-stone-700 dark:bg-stone-900"
      aria-label="Recovery key"
    >
      {{ recoveryKey }}
    </p>
    <div class="flex gap-2">
      <button type="button" class="btn-ghost flex-1 border border-stone-300 dark:border-stone-700" @click="copy">
        <component :is="copied ? Check : Copy" class="size-4" /> {{ copied ? 'Tersalin' : 'Salin' }}
      </button>
      <button type="button" class="btn-ghost flex-1 border border-stone-300 dark:border-stone-700" @click="download">
        <Download class="size-4" /> Unduh .txt
      </button>
    </div>
    <label class="flex items-start gap-3 text-sm">
      <input v-model="saved" type="checkbox" class="mt-0.5 size-4 accent-accent-600" />
      Saya sudah menyimpan recovery key ini di tempat aman (misalnya password manager).
    </label>
    <button class="btn-primary w-full" :disabled="!saved" @click="emit('done')">Lanjut</button>
  </div>
</template>
