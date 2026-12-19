import { defineStore } from 'pinia'
import { computed, ref } from 'vue'

import type { User } from '@/domain/types'
import { useServices } from '../container'
import type { AuthResult } from '../ports'

/** `locked`: signed in, but this device has no content key yet (needs the password). */
type Status = 'unknown' | 'anonymous' | 'locked' | 'authenticated'

export const useSessionStore = defineStore('session', () => {
  const { auth, notifications } = useServices()
  const user = ref<User | null>(null)
  const status = ref<Status>('unknown')
  /** Shown once after sign-up / first key setup / reset-without-recovery; never persisted. */
  const recoveryKey = ref<string | null>(null)
  let restoring: Promise<void> | null = null

  const isAdmin = computed(() => user.value?.role === 'admin')

  function set(u: User | null, locked = false) {
    user.value = u
    status.value = !u ? 'anonymous' : locked ? 'locked' : 'authenticated'
  }

  function accept(r: AuthResult) {
    set(r.user)
    recoveryKey.value = r.recoveryKey ?? null
  }

  auth.onExpired(() => set(null))

  /** Resolves the session once per page load (router guards await it). */
  function restore(): Promise<void> {
    restoring ??= auth
      .restore()
      .then((s) => set(s?.user ?? null, s?.locked))
      .catch(() => set(null))
    return restoring
  }

  async function login(email: string, password: string, captcha: string) {
    accept(await auth.login(email, password, captcha))
  }

  async function register(name: string, email: string, password: string, captcha: string) {
    accept(await auth.register(name, email, password, captcha))
  }

  async function unlock(password: string) {
    await auth.unlock(password)
    if (user.value) status.value = 'authenticated'
  }

  async function logout() {
    // This device must stop receiving the account's reminders.
    await notifications.disable().catch(() => undefined)
    try {
      await auth.logout()
    } finally {
      recoveryKey.value = null
      set(null)
    }
  }

  async function resetPassword(token: string, password: string, recovery: string | null) {
    return auth.resetPassword(token, password, recovery)
  }

  return {
    user,
    status,
    isAdmin,
    recoveryKey,
    restore,
    login,
    register,
    unlock,
    logout,
    resetPassword,
    resetKind: auth.resetKind.bind(auth),
    acknowledgeRecoveryKey: () => (recoveryKey.value = null),
    forgotPassword: auth.forgotPassword.bind(auth),
    captchaUrl: auth.captchaUrl,
  }
})
