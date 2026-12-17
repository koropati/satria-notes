import { defineStore } from 'pinia'
import { computed, ref } from 'vue'

import type { User } from '@/domain/types'
import { useServices } from '../container'

type Status = 'unknown' | 'anonymous' | 'authenticated'

export const useSessionStore = defineStore('session', () => {
  const { auth } = useServices()
  const user = ref<User | null>(null)
  const status = ref<Status>('unknown')
  let restoring: Promise<void> | null = null

  const isAdmin = computed(() => user.value?.role === 'admin')

  function set(u: User | null) {
    user.value = u
    status.value = u ? 'authenticated' : 'anonymous'
  }

  auth.onExpired(() => set(null))

  /** Resolves the session once per page load (router guards await it). */
  function restore(): Promise<void> {
    restoring ??= auth
      .restore()
      .then(set)
      .catch(() => set(null))
    return restoring
  }

  async function login(email: string, password: string, captcha: string) {
    set(await auth.login(email, password, captcha))
  }

  async function register(name: string, email: string, password: string, captcha: string) {
    set(await auth.register(name, email, password, captcha))
  }

  async function logout() {
    try {
      await auth.logout()
    } finally {
      set(null)
    }
  }

  return {
    user,
    status,
    isAdmin,
    restore,
    login,
    register,
    logout,
    forgotPassword: auth.forgotPassword.bind(auth),
    resetPassword: auth.resetPassword.bind(auth),
    captchaUrl: auth.captchaUrl,
  }
})
