<script setup lang="ts">
// Password reset under E2EE: the recovery key re-opens the same notes; without it the account
// starts over empty (explicitly confirmed) and a new recovery key is shown. Invited accounts
// have no keys yet, so the same link just sets the first password ("setup").
import { computed, onMounted, ref } from 'vue'
import { RouterLink, useRoute } from 'vue-router'

import { useSessionStore } from '@/application/stores/session'
import RecoveryKeyCard from '../../components/RecoveryKeyCard.vue'
import AuthCard from './AuthCard.vue'

const session = useSessionStore()
const route = useRoute()
const token = computed(() => (typeof route.query.token === 'string' ? route.query.token : ''))
const password = ref('')
const confirm = ref('')
const recovery = ref('')
const noRecovery = ref(false)
const wipeConfirmed = ref(false)
const error = ref('')
const done = ref(false)
const newKey = ref<string | null>(null)
const busy = ref(false)
const kind = ref<'recover' | 'setup' | null>(null)
const setup = computed(() => kind.value === 'setup')

onMounted(async () => {
  if (!token.value) return
  try {
    kind.value = await session.resetKind(token.value)
  } catch (e) {
    error.value = e instanceof Error ? e.message : 'Tautan tidak valid'
  }
})

const canSubmit = computed(
  () =>
    !busy.value &&
    kind.value !== null &&
    password.value.length >= 8 &&
    (setup.value || (noRecovery.value ? wipeConfirmed.value : recovery.value.trim().length > 0)),
)

async function submit() {
  if (password.value !== confirm.value) {
    error.value = 'Kedua kata sandi tidak sama.'
    return
  }
  busy.value = true
  error.value = ''
  try {
    newKey.value = await session.resetPassword(
      token.value,
      password.value,
      setup.value || noRecovery.value ? null : recovery.value,
    )
    done.value = true
  } catch (e) {
    error.value = e instanceof Error ? e.message : 'Reset gagal'
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <AuthCard
    :title="newKey ? (setup ? 'Recovery key kamu' : 'Recovery key baru') : setup ? 'Aktifkan akun' : 'Kata sandi baru'"
    :subtitle="
      newKey
        ? setup
          ? 'Simpan kunci ini. Hanya dengan kunci ini catatanmu bisa dipulihkan bila lupa kata sandi.'
          : 'Akun dimulai dari awal. Simpan kunci baru ini.'
        : setup
          ? 'Pilih kata sandi untuk akunmu.'
          : 'Semua perangkat lain akan dikeluarkan.'
    "
  >
    <template v-if="done">
      <RecoveryKeyCard v-if="newKey" :recovery-key="newKey" @done="newKey = null" />
      <div v-else class="space-y-4">
        <p class="rounded-lg bg-green-50 px-4 py-3 text-sm text-green-800 dark:bg-green-950/50 dark:text-green-300" role="status">
          {{ setup ? 'Akun aktif. Silakan masuk.' : 'Kata sandi diganti. Silakan masuk lagi.' }}
        </p>
        <RouterLink :to="{ name: 'login' }" class="btn-primary w-full">Masuk</RouterLink>
      </div>
    </template>
    <p v-else-if="!token" class="text-sm text-red-600">Tautan tidak lengkap. Buka lagi tautan dari email.</p>
    <div v-else-if="!kind" class="space-y-4">
      <p v-if="error" class="rounded-lg bg-red-50 px-3 py-2 text-sm text-red-700 dark:bg-red-950/50 dark:text-red-300" role="alert">{{ error }}</p>
      <p v-else class="text-sm text-stone-500">Memeriksa tautan…</p>
      <RouterLink v-if="error" :to="{ name: 'forgot' }" class="btn-ghost w-full">Minta tautan baru</RouterLink>
    </div>
    <form v-else class="space-y-4" @submit.prevent="submit">
      <label class="block">
        <span class="mb-1 block text-sm font-medium">Kata sandi baru</span>
        <input v-model="password" type="password" autocomplete="new-password" required minlength="8" maxlength="128" class="field" />
      </label>
      <label class="block">
        <span class="mb-1 block text-sm font-medium">Ulangi kata sandi</span>
        <input v-model="confirm" type="password" autocomplete="new-password" required class="field" />
      </label>
      <label v-if="!setup && !noRecovery" class="block">
        <span class="mb-1 block text-sm font-medium">Recovery key</span>
        <input v-model="recovery" autocomplete="off" spellcheck="false" class="field font-mono" placeholder="XXXX-XXXX-…" />
        <span class="mt-1 block text-xs text-stone-500">Dibutuhkan untuk membuka kembali catatanmu.</span>
      </label>
      <label v-if="!setup" class="flex items-start gap-3 text-sm">
        <input v-model="noRecovery" type="checkbox" class="mt-0.5 size-4 accent-accent-600" />
        Saya tidak punya recovery key.
      </label>
      <div v-if="!setup && noRecovery" class="space-y-3 rounded-xl border border-red-300 bg-red-50 p-4 text-sm text-red-800 dark:border-red-900 dark:bg-red-950/40 dark:text-red-200">
        <p>Tanpa recovery key, catatan lama tidak bisa dibuka siapa pun. Akun akan dimulai dari awal dan <strong>semua catatan, label, dan foto dihapus</strong>.</p>
        <label class="flex items-start gap-3">
          <input v-model="wipeConfirmed" type="checkbox" class="mt-0.5 size-4 accent-red-600" />
          Saya mengerti dan ingin menghapus semuanya.
        </label>
      </div>
      <p v-if="error" class="rounded-lg bg-red-50 px-3 py-2 text-sm text-red-700 dark:bg-red-950/50 dark:text-red-300" role="alert">{{ error }}</p>
      <button class="w-full" :class="!setup && noRecovery ? 'btn-danger' : 'btn-primary'" :disabled="!canSubmit">
        {{ busy ? 'Memproses…' : setup ? 'Aktifkan' : noRecovery ? 'Hapus semua & buat kata sandi baru' : 'Simpan' }}
      </button>
    </form>
  </AuthCard>
</template>
