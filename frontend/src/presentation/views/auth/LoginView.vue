<script setup lang="ts">
import { ref } from 'vue'
import { RouterLink, useRoute, useRouter } from 'vue-router'

import { useSessionStore } from '@/application/stores/session'
import AltchaField from '../../components/AltchaField.vue'
import AuthCard from './AuthCard.vue'

const session = useSessionStore()
const router = useRouter()
const route = useRoute()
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
    await session.login(email.value, password.value, captcha.value)
    const next = typeof route.query.next === 'string' && route.query.next.startsWith('/') ? route.query.next : '/'
    await router.replace(next)
  } catch (e) {
    error.value = e instanceof Error ? e.message : 'Gagal masuk'
    altcha.value?.reset()
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <AuthCard title="Masuk" subtitle="Catatan dan diary-mu, terenkripsi di server sendiri.">
    <form class="space-y-4" @submit.prevent="submit">
      <label class="block">
        <span class="mb-1 block text-sm font-medium">Email</span>
        <input v-model="email" type="email" autocomplete="email" required class="field" />
      </label>
      <label class="block">
        <span class="mb-1 flex items-center justify-between text-sm font-medium">
          Kata sandi
          <RouterLink :to="{ name: 'forgot' }" class="text-xs font-normal text-stone-500 hover:underline">Lupa?</RouterLink>
        </span>
        <input v-model="password" type="password" autocomplete="current-password" required class="field" />
      </label>
      <AltchaField ref="altcha" v-model="captcha" :challenge-url="session.captchaUrl" />
      <p v-if="error" class="rounded-lg bg-red-50 px-3 py-2 text-sm text-red-700 dark:bg-red-950/50 dark:text-red-300" role="alert">
        {{ error }}
      </p>
      <button class="btn-primary w-full" :disabled="busy || !captcha">{{ busy ? 'Membuka kunci…' : 'Masuk' }}</button>
    </form>
    <p class="mt-6 text-center text-sm text-stone-500">
      Belum punya akun?
      <RouterLink :to="{ name: 'register' }" class="font-medium text-stone-900 hover:underline dark:text-stone-100">Daftar</RouterLink>
    </p>
  </AuthCard>
</template>
