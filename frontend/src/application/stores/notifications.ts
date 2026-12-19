import { defineStore } from 'pinia'
import { ref } from 'vue'

import { useServices } from '../container'
import type { NotifyStatus } from '../ports'

/** Whether this device gets reminder notifications. */
export const useNotificationsStore = defineStore('notifications', () => {
  const { notifications } = useServices()
  const status = ref<NotifyStatus | 'unknown'>('unknown')

  async function refresh() {
    status.value = await notifications.status().catch(() => 'off' as const)
  }

  /** Call from a click. Errors leave the status as it was. */
  async function enable() {
    status.value = await notifications.enable()
    return status.value
  }

  async function disable() {
    await notifications.disable()
    status.value = 'off'
  }

  return { status, refresh, enable, disable }
})
