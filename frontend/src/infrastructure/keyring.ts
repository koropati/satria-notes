// Holds the unlocked content keys. They are non-extractable CryptoKeys: scripts can use them
// to encrypt/decrypt but cannot read the key bytes. Persisted in IndexedDB (structured clone
// keeps them non-extractable) so the app stays unlocked on this device until logout.
import type { ContentKeys } from './crypto'

const DB = 'satria-notes-keys'
const STORE = 'keys'

function db(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const req = indexedDB.open(DB, 1)
    req.onupgradeneeded = () => req.result.createObjectStore(STORE)
    req.onsuccess = () => resolve(req.result)
    req.onerror = () => reject(req.error)
  })
}

async function tx<T>(mode: IDBTransactionMode, run: (s: IDBObjectStore) => IDBRequest<T>): Promise<T> {
  const d = await db()
  try {
    return await new Promise<T>((resolve, reject) => {
      const req = run(d.transaction(STORE, mode).objectStore(STORE))
      req.onsuccess = () => resolve(req.result)
      req.onerror = () => reject(req.error)
    })
  } finally {
    d.close()
  }
}

export class KeyRing {
  private keys: ContentKeys | null = null

  current(): ContentKeys {
    if (!this.keys) throw new Error('Catatan terkunci: masukkan kata sandi untuk membuka.')
    return this.keys
  }

  get unlocked(): boolean {
    return this.keys !== null
  }

  /** Keeps keys for this user on this device (best effort: private mode may refuse). */
  async set(userId: string, keys: ContentKeys): Promise<void> {
    this.keys = keys
    try {
      await tx('readwrite', (s) => s.put(keys, userId))
    } catch {
      /* memory only for this session */
    }
  }

  async load(userId: string): Promise<boolean> {
    try {
      this.keys = (await tx<ContentKeys | undefined>('readonly', (s) => s.get(userId))) ?? null
    } catch {
      this.keys = null
    }
    return this.keys !== null
  }

  async clear(): Promise<void> {
    this.keys = null
    try {
      await tx('readwrite', (s) => s.clear())
    } catch {
      /* nothing persisted */
    }
  }
}
