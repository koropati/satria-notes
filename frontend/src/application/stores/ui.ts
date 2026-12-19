import { defineStore } from 'pinia'
import { ref, watch } from 'vue'

import type { ConnectionState } from '../ports'
import { useServices } from '../container'

export type Theme = 'system' | 'light' | 'dark'
export type Layout = 'grid' | 'list'
export type SaveState = 'idle' | 'saving' | 'saved' | 'error'

export interface Toast {
  id: number
  message: string
  tone: 'info' | 'error'
  action?: { label: string; run: () => void }
}

export const useUiStore = defineStore('ui', () => {
  const { prefs } = useServices()
  const theme = ref<Theme>((prefs.get('theme') as Theme | null) ?? 'system')
  const layout = ref<Layout>((prefs.get('layout') as Layout | null) ?? 'grid')
  /** Desktop sidebar shows icons only (expands while hovered), like Keep. */
  const navCollapsed = ref(prefs.get('nav') === 'collapsed')
  const connection = ref<ConnectionState>('connecting')
  const save = ref<SaveState>('idle')
  const paletteOpen = ref(false)
  const labelManagerOpen = ref(false)
  /** Bumped by the `N` shortcut / mobile + button; the composer expands when it changes. */
  const composeRequest = ref(0)
  const toasts = ref<Toast[]>([])
  let nextToast = 1

  watch(theme, (t) => prefs.set('theme', t))
  watch(layout, (l) => prefs.set('layout', l))
  watch(navCollapsed, (c) => prefs.set('nav', c ? 'collapsed' : 'expanded'))

  function toast(message: string, tone: Toast['tone'] = 'info', action?: Toast['action']) {
    const id = nextToast++
    toasts.value.push({ id, message, tone, action })
    setTimeout(() => dismiss(id), action ? 6000 : 3500)
  }

  function dismiss(id: number) {
    toasts.value = toasts.value.filter((t) => t.id !== id)
  }

  return {
    theme,
    navCollapsed,
    layout,
    connection,
    save,
    paletteOpen,
    labelManagerOpen,
    composeRequest,
    toasts,
    toast,
    dismiss,
  }
})
