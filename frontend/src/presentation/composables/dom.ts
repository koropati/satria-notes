import { onBeforeUnmount, onMounted, type Ref } from 'vue'

/** Calls `handler` on pointerdown outside `el` (popovers, composer). */
export function useClickOutside(el: Ref<HTMLElement | null>, handler: () => void) {
  const listener = (e: PointerEvent) => {
    if (el.value && !el.value.contains(e.target as Node)) handler()
  }
  onMounted(() => document.addEventListener('pointerdown', listener, true))
  onBeforeUnmount(() => document.removeEventListener('pointerdown', listener, true))
}

function typing(t: EventTarget | null): boolean {
  const el = t as HTMLElement | null
  return !!el && (el.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(el.tagName))
}

/** Global shortcuts. `mod+k` works everywhere; single keys are ignored while typing. */
export function useShortcuts(map: Record<string, (e: KeyboardEvent) => void>) {
  const listener = (e: KeyboardEvent) => {
    const mod = e.metaKey || e.ctrlKey
    const key = `${mod ? 'mod+' : ''}${e.key.toLowerCase()}`
    const run = map[key]
    if (!run || (!mod && (typing(e.target) || e.altKey))) return
    e.preventDefault()
    run(e)
  }
  onMounted(() => window.addEventListener('keydown', listener))
  onBeforeUnmount(() => window.removeEventListener('keydown', listener))
}

const rtf = new Intl.RelativeTimeFormat('id', { numeric: 'auto' })
const dtf = new Intl.DateTimeFormat('id', { day: 'numeric', month: 'short', year: 'numeric' })

export function relativeTime(iso: string, now = Date.now()): string {
  const diff = (new Date(iso).getTime() - now) / 1000
  const abs = Math.abs(diff)
  if (abs < 45) return 'baru saja'
  if (abs < 3600) return rtf.format(Math.round(diff / 60), 'minute')
  if (abs < 86400) return rtf.format(Math.round(diff / 3600), 'hour')
  if (abs < 7 * 86400) return rtf.format(Math.round(diff / 86400), 'day')
  return dtf.format(new Date(iso))
}
