// End-to-end encryption primitives (WebCrypto + Argon2id via hash-wasm). Protocol: see
// backend/migrations/0002_e2ee.sql. The server never receives a password, a key that can
// read content, or plaintext. Keep `deriveAuthKey` byte-identical to
// backend/src/infrastructure/client_kdf.rs (shared test vector in crypto.test.ts).
import { argon2id } from 'hash-wasm'

export interface Kdf {
  salt: Uint8Array
  m: number
  t: number
  p: number
}

/** Unwrapped user key, held as non-extractable CryptoKeys after login. */
export interface ContentKeys {
  enc: CryptoKey
  idx: CryptoKey
}

const subtle = () => globalThis.crypto.subtle
const te = new TextEncoder()
const VERSION = 1
const INFO_AUTH = 'satria-notes/v1/auth'
const INFO_WRAP = 'satria-notes/v1/wrap'
const INFO_RECOVERY = 'satria-notes/v1/recovery'
const AAD_USER_KEY = 'satria-notes/v1/user-key'
const KEY_CHECK = 'satria-notes/v1/key-check'
const MIN_PREFIX = 3
const MAX_PREFIX = 12
const MAX_DOC_TOKENS = 2048

export const DEFAULT_KDF = { m: 65536, t: 3, p: 1 } as const

export function randomBytes(n: number): Uint8Array<ArrayBuffer> {
  return globalThis.crypto.getRandomValues(new Uint8Array(n))
}

export function toB64(bytes: Uint8Array): string {
  let s = ''
  for (const b of bytes) s += String.fromCharCode(b)
  return btoa(s)
}

export function fromB64(s: string): Uint8Array<ArrayBuffer> {
  const bin = atob(s)
  const out = new Uint8Array(bin.length)
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i)
  return out
}

export function toHex(bytes: Uint8Array): string {
  return [...bytes].map((b) => b.toString(16).padStart(2, '0')).join('')
}

/** Argon2id → 32-byte master key. Runs off the main thread when Workers exist (64 MiB, ~1 s). */
export async function argon2(password: string, kdf: Kdf): Promise<Uint8Array<ArrayBuffer>> {
  if (typeof Worker !== 'undefined' && typeof window !== 'undefined') {
    const worker = new Worker(new URL('./kdf.worker.ts', import.meta.url), { type: 'module' })
    try {
      return await new Promise((resolve, reject) => {
        worker.onmessage = (e: MessageEvent<{ out?: Uint8Array<ArrayBuffer>; error?: string }>) =>
          e.data.out ? resolve(e.data.out) : reject(new Error(e.data.error ?? 'kdf failed'))
        worker.onerror = (e) => reject(new Error(e.message))
        worker.postMessage({ password, salt: kdf.salt, m: kdf.m, t: kdf.t, p: kdf.p })
      })
    } finally {
      worker.terminate()
    }
  }
  return (await argon2id({
    password,
    salt: kdf.salt,
    parallelism: kdf.p,
    iterations: kdf.t,
    memorySize: kdf.m,
    hashLength: 32,
    outputType: 'binary',
  })) as Uint8Array<ArrayBuffer>
}

async function hkdf(ikm: Uint8Array<ArrayBuffer>, info: string): Promise<Uint8Array<ArrayBuffer>> {
  const key = await subtle().importKey('raw', ikm, 'HKDF', false, ['deriveBits'])
  const bits = await subtle().deriveBits(
    { name: 'HKDF', hash: 'SHA-256', salt: new Uint8Array(0), info: te.encode(info) },
    key,
    256,
  )
  return new Uint8Array(bits)
}

export interface PasswordKeys {
  /** Sent to the server in place of the password. */
  authKey: Uint8Array<ArrayBuffer>
  /** Never leaves the device: wraps/unwraps the content key. */
  kek: Uint8Array<ArrayBuffer>
}

export async function deriveFromPassword(password: string, kdf: Kdf): Promise<PasswordKeys> {
  const master = await argon2(password, kdf)
  const [authKey, kek] = await Promise.all([hkdf(master, INFO_AUTH), hkdf(master, INFO_WRAP)])
  master.fill(0)
  return { authKey, kek }
}

export async function deriveAuthKey(password: string, kdf: Kdf): Promise<Uint8Array> {
  return (await deriveFromPassword(password, kdf)).authKey
}

async function aesKey(raw: Uint8Array<ArrayBuffer>, usage: KeyUsage[]): Promise<CryptoKey> {
  return subtle().importKey('raw', raw, 'AES-GCM', false, usage)
}

/** version(1) ‖ iv(12) ‖ ciphertext+tag — same envelope for fields, files and wrapped keys. */
export async function seal(key: CryptoKey, aad: string, plaintext: Uint8Array<ArrayBuffer>): Promise<Uint8Array<ArrayBuffer>> {
  const iv = randomBytes(12)
  const ct = new Uint8Array(
    await subtle().encrypt({ name: 'AES-GCM', iv, additionalData: te.encode(aad) }, key, plaintext),
  )
  const out = new Uint8Array(1 + iv.length + ct.length)
  out[0] = VERSION
  out.set(iv, 1)
  out.set(ct, 13)
  return out
}

export class DecryptError extends Error {
  constructor() {
    super('Tidak bisa membuka data terenkripsi')
    this.name = 'DecryptError'
  }
}

export async function open(key: CryptoKey, aad: string, sealed: Uint8Array<ArrayBuffer>): Promise<Uint8Array<ArrayBuffer>> {
  if (sealed.length < 29 || sealed[0] !== VERSION) throw new DecryptError()
  try {
    return new Uint8Array(
      await subtle().decrypt(
        { name: 'AES-GCM', iv: sealed.subarray(1, 13), additionalData: te.encode(aad) },
        key,
        sealed.subarray(13),
      ),
    )
  } catch {
    throw new DecryptError()
  }
}

/** Imports the 64-byte user key as two non-extractable keys and wipes the raw bytes. */
export async function importUserKey(raw: Uint8Array<ArrayBuffer>): Promise<ContentKeys> {
  const enc = await aesKey(raw.slice(0, 32), ['encrypt', 'decrypt'])
  const idx = await subtle().importKey('raw', raw.slice(32, 64), { name: 'HMAC', hash: 'SHA-256' }, false, ['sign'])
  raw.fill(0)
  return { enc, idx }
}

async function hmac(key: CryptoKey, data: string): Promise<Uint8Array<ArrayBuffer>> {
  return new Uint8Array(await subtle().sign('HMAC', key, te.encode(data)))
}

export async function wrapUserKey(kek: Uint8Array<ArrayBuffer>, userKey: Uint8Array<ArrayBuffer>): Promise<Uint8Array<ArrayBuffer>> {
  return seal(await aesKey(kek, ['encrypt']), AAD_USER_KEY, userKey)
}

export async function unwrapUserKey(kek: Uint8Array<ArrayBuffer>, wrapped: Uint8Array<ArrayBuffer>): Promise<Uint8Array<ArrayBuffer>> {
  return open(await aesKey(kek, ['decrypt']), AAD_USER_KEY, wrapped)
}

// Recovery key: 32 random bytes shown as Crockford base32 in groups of 4 (no I, L, O, U).
const B32 = '0123456789ABCDEFGHJKMNPQRSTVWXYZ'

export function formatRecoveryKey(bytes: Uint8Array): string {
  let bits = 0
  let value = 0
  let out = ''
  for (const b of bytes) {
    value = (value << 8) | b
    bits += 8
    while (bits >= 5) {
      out += B32[(value >>> (bits - 5)) & 31]
      bits -= 5
    }
  }
  if (bits > 0) out += B32[(value << (5 - bits)) & 31]
  return out.match(/.{1,4}/g)!.join('-')
}

export function parseRecoveryKey(text: string): Uint8Array<ArrayBuffer> | null {
  const clean = text
    .toUpperCase()
    .replace(/[\s-]/g, '')
    .replace(/[IL]/g, '1')
    .replace(/O/g, '0')
  if (clean.length !== 52 || [...clean].some((c) => !B32.includes(c))) return null
  const out = new Uint8Array(32)
  let bits = 0
  let value = 0
  let i = 0
  for (const c of clean) {
    value = (value << 5) | B32.indexOf(c)
    bits += 5
    if (bits >= 8 && i < 32) {
      out[i++] = (value >>> (bits - 8)) & 255
      bits -= 8
    }
  }
  return out
}

async function recoveryKek(recoveryKey: Uint8Array<ArrayBuffer>): Promise<Uint8Array<ArrayBuffer>> {
  return hkdf(recoveryKey, INFO_RECOVERY)
}

/** Everything a brand-new account (or a "start over" reset) uploads. */
export interface NewAccountKeys {
  kdf: Kdf
  authKey: Uint8Array
  keys: { wrapped_key: string; recovery_wrapped_key: string; key_check: string }
  recoveryKey: string
  content: ContentKeys
}

export async function createAccountKeys(password: string, existing?: Kdf): Promise<NewAccountKeys> {
  const kdf = existing ?? { salt: randomBytes(16), ...DEFAULT_KDF }
  const { authKey, kek } = await deriveFromPassword(password, kdf)
  const userKey = randomBytes(64)
  const recovery = randomBytes(32)
  const wrapped = await wrapUserKey(kek, userKey)
  const recoveryWrapped = await wrapUserKey(await recoveryKek(recovery), userKey)
  const content = await importUserKey(userKey.slice())
  const check = await hmac(content.idx, KEY_CHECK)
  userKey.fill(0)
  kek.fill(0)
  return {
    kdf,
    authKey,
    keys: {
      wrapped_key: toB64(wrapped),
      recovery_wrapped_key: toB64(recoveryWrapped),
      key_check: toB64(check),
    },
    recoveryKey: formatRecoveryKey(recovery),
    content,
  }
}

/** New password for the same content key (recovery flow or password change). */
export async function rewrapForPassword(
  password: string,
  userKey: Uint8Array<ArrayBuffer>,
): Promise<{ kdf: Kdf; authKey: Uint8Array; wrapped: Uint8Array; keyCheck: Uint8Array }> {
  const kdf = { salt: randomBytes(16), ...DEFAULT_KDF }
  const { authKey, kek } = await deriveFromPassword(password, kdf)
  const wrapped = await wrapUserKey(kek, userKey)
  const { idx } = await importUserKey(userKey.slice())
  const keyCheck = await hmac(idx, KEY_CHECK)
  kek.fill(0)
  return { kdf, authKey, wrapped, keyCheck }
}

export async function openWithRecoveryKey(
  recoveryKey: string,
  recoveryWrapped: Uint8Array<ArrayBuffer>,
): Promise<Uint8Array<ArrayBuffer>> {
  const raw = parseRecoveryKey(recoveryKey)
  if (!raw) throw new DecryptError()
  return unwrapUserKey(await recoveryKek(raw), recoveryWrapped)
}

// --- Blind index (search over encrypted text) ---------------------------------------------

/** NFKD → drop combining marks (diacritics) → lowercase → split on anything not a letter/digit. */
export function normalizeWords(text: string): string[] {
  return text
    .normalize('NFKD')
    .replace(/\p{M}/gu, '')
    .toLowerCase()
    .split(/[^\p{L}\p{N}]+/u)
    .filter(Boolean)
}

const prefix = (word: string, n: number) => [...word].slice(0, n).join('')

/** Terms stored for a document: every word plus its 3..12-char prefixes, deduplicated. */
export function documentTerms(text: string): string[] {
  const terms = new Set<string>()
  for (const word of normalizeWords(text)) {
    const len = [...word].length
    if (len < MIN_PREFIX) terms.add(word)
    else for (let n = MIN_PREFIX; n <= Math.min(len, MAX_PREFIX); n++) terms.add(prefix(word, n))
    if (terms.size >= MAX_DOC_TOKENS) break
  }
  return [...terms].slice(0, MAX_DOC_TOKENS)
}

export function queryTerms(query: string): string[] {
  return [...new Set(normalizeWords(query).map((w) => prefix(w, MAX_PREFIX)))]
}

async function token(idx: CryptoKey, domain: string, term: string): Promise<Uint8Array> {
  return (await hmac(idx, domain + term)).slice(0, 16)
}

export const documentTokens = (idx: CryptoKey, text: string) =>
  Promise.all(documentTerms(text).map((t) => token(idx, 'w:', t)))

export const queryTokens = (idx: CryptoKey, query: string) =>
  Promise.all(queryTerms(query).map((t) => token(idx, 'w:', t)))

/** Case/diacritic-insensitive exact token (label name uniqueness). */
export const exactToken = (idx: CryptoKey, value: string) =>
  token(idx, 'x:', normalizeWords(value).join(' '))
