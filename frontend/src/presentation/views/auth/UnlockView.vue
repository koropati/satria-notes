<script setup lang="ts">
import { LockKeyhole } from '@lucide/vue'
import { ref } from 'vue'
import { useRouter } from 'vue-router'

import { useSessionStore } from '@/application/stores/session'
import AuthCard from './AuthCard.vue'

const session = useSessionStore()
const router = useRouter()
const password = ref('')
const error = ref('')
const busy = ref(false)

async function submit() {
  busy.value = true
  error.value = ''
  try {
    await session.unlock(password.value)
    await router.replace('/')
  } catch (e) {
    error.value = e instanceof Error ? e.message : 'Gagal membuka kunci'
  } finally {
    busy.value = false
  }
}

async function logout() {
  await session.logout()
  await router.replace({ name: 'login' })
}
</script>

<template>
  <AuthCard title="Buka catatan" :subtitle="`Masuk sebagai ${session.user?.email ?? ''}. Kata sandi dibutuhkan untuk membuka kunci di perangkat ini.`">
    <form class="space-y-4" @submit.prevent="submit">
      <label class="block">
        <span class="mb-1 block text-sm font-medium">Kata sandi</span>
        <input v-model="password" type="password" autocomplete="current-password" required class="field" autofocus />
      </label>
      <p v-if="error" class="rounded-lg bg-red-50 px-3 py-2 text-sm text-red-700 dark:bg-red-950/50 dark:text-red-300" role="alert">{{ error }}</p>
      <button class="btn-primary w-full" :disabled="busy || !password">
        <LockKeyhole class="size-4" /> {{ busy ? 'Membuka kunci…' : 'Buka' }}
      </button>
    </form>
    <button class="mt-6 w-full text-center text-sm text-stone-500 hover:underline" @click="logout">Keluar dari akun ini</button>
  </AuthCard>
</template>
