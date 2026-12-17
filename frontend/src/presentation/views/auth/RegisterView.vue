<script setup lang="ts">
import { ref } from 'vue'
import { RouterLink, useRouter } from 'vue-router'

import { useSessionStore } from '@/application/stores/session'
import AltchaField from '../../components/AltchaField.vue'
import AuthCard from './AuthCard.vue'

const session = useSessionStore()
const router = useRouter()
const name = ref('')
const email = ref('')
const password = ref('')
const captcha = ref('')
const error = ref('')
const busy = ref(false)
const altcha = ref<InstanceType<typeof AltchaField> | null>(null)

async function submit() {
  busy.value = true
  error.value = ''
  try {
    await session.register(name.value, email.value, password.value, captcha.value)
    await router.replace('/')
  } catch (e) {
    error.value = e instanceof Error ? e.message : 'Pendaftaran gagal'
    altcha.value?.reset()
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <AuthCard title="Buat akun" subtitle="Catatanmu dienkripsi di perangkat ini sebelum dikirim. Server tidak bisa membacanya.">
    <form class="space-y-4" @submit.prevent="submit">
      <label class="block">
        <span class="mb-1 block text-sm font-medium">Nama</span>
        <input v-model="name" autocomplete="name" required maxlength="100" class="field" />
      </label>
      <label class="block">
        <span class="mb-1 block text-sm font-medium">Email</span>
        <input v-model="email" type="email" autocomplete="email" required class="field" />
      </label>
      <label class="block">
        <span class="mb-1 block text-sm font-medium">Kata sandi</span>
        <input v-model="password" type="password" autocomplete="new-password" required minlength="8" maxlength="128" class="field" />
        <span class="mt-1 block text-xs text-stone-500">Minimal 8 karakter.</span>
      </label>
      <AltchaField ref="altcha" v-model="captcha" :challenge-url="session.captchaUrl" />
      <p v-if="error" class="rounded-lg bg-red-50 px-3 py-2 text-sm text-red-700 dark:bg-red-950/50 dark:text-red-300" role="alert">
        {{ error }}
      </p>
      <button class="btn-primary w-full" :disabled="busy || !captcha">{{ busy ? 'Membuat kunci…' : 'Daftar' }}</button>
    </form>
    <p class="mt-6 text-center text-sm text-stone-500">
      Sudah punya akun?
      <RouterLink :to="{ name: 'login' }" class="font-medium text-stone-900 hover:underline dark:text-stone-100">Masuk</RouterLink>
    </p>
  </AuthCard>
</template>
