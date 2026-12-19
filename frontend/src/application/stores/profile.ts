import { defineStore } from 'pinia'
import { ref, watch } from 'vue'

import { useServices } from '../container'
import { useSessionStore } from './session'

/** The signed-in user's profile, password and (decrypted) photo. */
export const useProfileStore = defineStore('profile', () => {
  const { profile } = useServices()
  const session = useSessionStore()
  /** Object URL of the decrypted photo; `null` = show initials. */
  const avatarUrl = ref<string | null>(null)
  let shown: string | null = null

  function show(blob: Blob | null) {
    if (avatarUrl.value) URL.revokeObjectURL(avatarUrl.value)
    avatarUrl.value = blob ? URL.createObjectURL(blob) : null
  }

  // Follows the session: (re)loads on sign-in and whenever the photo version changes.
  watch(
    () => {
      const u = session.user
      return session.status === 'authenticated' && u?.avatar_version ? `${u.id}:${u.avatar_version}` : null
    },
    async (key) => {
      if (key === shown) return
      shown = key
      if (!key || !session.user) return show(null)
      const blob = await profile.avatar(session.user.id).catch(() => null)
      if (shown === key) show(blob)
    },
    { immediate: true },
  )

  async function update(name: string, email: string, currentPassword?: string) {
    session.user = await profile.update(name, email, currentPassword)
  }

  async function setAvatar(image: Blob) {
    const u = session.user
    if (!u) return
    const version = await profile.setAvatar(u.id, image)
    session.user = { ...u, avatar_version: version }
  }

  async function removeAvatar() {
    await profile.removeAvatar()
    if (session.user) session.user = { ...session.user, avatar_version: null }
  }

  return {
    avatarUrl,
    update,
    setAvatar,
    removeAvatar,
    changePassword: (current: string, next: string) => profile.changePassword(current, next),
  }
})
