import type { PreferenceStore } from '@/application/ports'

/** localStorage can be unavailable (private mode, blocked storage): fall back silently. */
export class LocalPreferenceStore implements PreferenceStore {
  constructor(private readonly prefix = 'satria-notes:') {}

  get(key: string): string | null {
    try {
      return globalThis.localStorage.getItem(this.prefix + key)
    } catch {
      return null
    }
  }

  set(key: string, value: string): void {
    try {
      globalThis.localStorage.setItem(this.prefix + key, value)
    } catch {
      /* preference just won't persist */
    }
  }
}
