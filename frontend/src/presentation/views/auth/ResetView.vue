<script setup lang="ts">
import { computed, ref } from 'vue'
import { RouterLink, useRoute } from 'vue-router'

import { useSessionStore } from '@/application/stores/session'
import AuthCard from './AuthCard.vue'

const session = useSessionStore()
const route = useRoute()
const token = computed(() => (typeof route.query.token === 'string' ? route.query.token : ''))
const password = ref('')
const confirm = ref('')
const error = ref('')
const done = ref(false)
const busy = ref(false)

async function submit() {
  if (password.value !== confirm.value) {
    error.value = 'Kedua kata sandi tidak sama.'
    return
  }
  busy.value = true
  error.value = ''
  try {
    await session.resetPassword(token.value, password.value)
    done.value = true
  } catch (e) {
    error.value = e instanceof Error ? e.message : 'Reset gagal'
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <AuthCard title="Kata sandi baru" subtitle="Semua perangkat lain akan dikeluarkan.">
    <div v-if="done" class="space-y-4">
      <p class="rounded-lg bg-green-50 px-4 py-3 text-sm text-green-800 dark:bg-green-950/50 dark:text-green-300" role="status">
        Kata sandi diganti. Silakan masuk lagi.
      </p>
      <RouterLink :to="{ name: 'login' }" class="btn-primary w-full">Masuk</RouterLink>
    </div>
    <p v-else-if="!token" class="text-sm text-red-600">Tautan tidak lengkap. Buka lagi tautan dari email.</p>
    <form v-else class="space-y-4" @submit.prevent="submit">
      <label class="block">
        <span class="mb-1 block text-sm font-medium">Kata sandi baru</span>
        <input v-model="password" type="password" autocomplete="new-password" required minlength="8" maxlength="128" class="field" />
      </label>
      <label class="block">
        <span class="mb-1 block text-sm font-medium">Ulangi kata sandi</span>
        <input v-model="confirm" type="password" autocomplete="new-password" required class="field" />
      </label>
      <p v-if="error" class="rounded-lg bg-red-50 px-3 py-2 text-sm text-red-700 dark:bg-red-950/50 dark:text-red-300" role="alert">{{ error }}</p>
      <button class="btn-primary w-full" :disabled="busy">Simpan</button>
    </form>
  </AuthCard>
</template>
