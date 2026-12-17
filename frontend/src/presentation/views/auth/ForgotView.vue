<script setup lang="ts">
import { ref } from 'vue'
import { RouterLink } from 'vue-router'

import { useSessionStore } from '@/application/stores/session'
import AltchaField from '../../components/AltchaField.vue'
import AuthCard from './AuthCard.vue'

const session = useSessionStore()
const email = ref('')
const captcha = ref('')
const error = ref('')
const sent = ref(false)
const busy = ref(false)
const altcha = ref<InstanceType<typeof AltchaField> | null>(null)

async function submit() {
  busy.value = true
  error.value = ''
  try {
    await session.forgotPassword(email.value, captcha.value)
    sent.value = true
  } catch (e) {
    error.value = e instanceof Error ? e.message : 'Permintaan gagal'
    altcha.value?.reset()
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <AuthCard title="Lupa kata sandi" subtitle="Kami kirim tautan untuk membuat kata sandi baru.">
    <div v-if="sent" class="rounded-lg bg-green-50 px-4 py-3 text-sm text-green-800 dark:bg-green-950/50 dark:text-green-300" role="status">
      Jika email itu terdaftar, tautan reset sudah dikirim. Tautan berlaku 30 menit.
    </div>
    <form v-else class="space-y-4" @submit.prevent="submit">
      <label class="block">
        <span class="mb-1 block text-sm font-medium">Email</span>
        <input v-model="email" type="email" autocomplete="email" required class="field" />
      </label>
      <AltchaField ref="altcha" v-model="captcha" :challenge-url="session.captchaUrl" />
      <p v-if="error" class="rounded-lg bg-red-50 px-3 py-2 text-sm text-red-700 dark:bg-red-950/50 dark:text-red-300" role="alert">{{ error }}</p>
      <button class="btn-primary w-full" :disabled="busy || !captcha">Kirim tautan</button>
    </form>
    <p class="mt-6 text-center text-sm">
      <RouterLink :to="{ name: 'login' }" class="text-stone-500 hover:underline">Kembali ke halaman masuk</RouterLink>
    </p>
  </AuthCard>
</template>
