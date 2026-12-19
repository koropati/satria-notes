// Wires the realtime port to the stores for the lifetime of the signed-in shell.
import { onBeforeUnmount } from 'vue'

import { useServices } from './container'
import { useEntriesStore } from './stores/entries'
import { useLabelsStore } from './stores/labels'
import { useUiStore } from './stores/ui'

export function useRealtimeSync() {
  const { realtime, clientId } = useServices()
  const entries = useEntriesStore()
  const labels = useLabelsStore()
  const ui = useUiStore()

  realtime.connect({
    event(e) {
      if (e.type === 'reminder.fired') {
        const title = e.id ? entries.byId.get(e.id)?.title : undefined
        return ui.toast(`Pengingat: ${title || 'catatan'}`)
      }
      if (e.origin === clientId) return
      if (e.type === 'labels.changed') void labels.load()
      else void entries.applyEvent(e)
    },
    resync() {
      void entries.resync()
      void labels.load()
    },
    state(s) {
      ui.connection = s
    },
  })

  onBeforeUnmount(() => realtime.disconnect())
}
