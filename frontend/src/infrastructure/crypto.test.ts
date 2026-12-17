// @vitest-environment node
import { describe, expect, it } from 'vitest'

import {
  createAccountKeys,
  DecryptError,
  deriveAuthKey,
  documentTerms,
  formatRecoveryKey,
  fromB64,
  importUserKey,
  open,
  openWithRecoveryKey,
  parseRecoveryKey,
  queryTerms,
  randomBytes,
  rewrapForPassword,
  seal,
  toHex,
  unwrapUserKey,
} from './crypto'

const te = new TextEncoder()
const fast = { m: 1024, t: 1, p: 1 }

describe('crypto', () => {
  it('derives the same auth key as the Rust server (shared vector)', async () => {
    const auth = await deriveAuthKey('kata sandi rahasia ✓', { salt: te.encode('0123456789abcdef'), ...fast })
    expect(toHex(auth)).toBe('020db5013f9e05de9fa6d597e04b978e8bea24b3f463238fd2b400fc826d4364')
  })

  it('seals fields with AAD binding and detects tampering', async () => {
    const { enc } = await importUserKey(randomBytes(64))
    const ct = await seal(enc, 'entries:title:1', te.encode('Dear diary'))
    expect(ct[0]).toBe(1)
    expect(new TextDecoder().decode(await open(enc, 'entries:title:1', ct))).toBe('Dear diary')
    await expect(open(enc, 'entries:title:2', ct)).rejects.toBeInstanceOf(DecryptError)
    const bad = ct.slice()
    bad[bad.length - 1]! ^= 1
    await expect(open(enc, 'entries:title:1', bad)).rejects.toBeInstanceOf(DecryptError)
    const { enc: other } = await importUserKey(randomBytes(64))
    await expect(open(other, 'entries:title:1', ct)).rejects.toBeInstanceOf(DecryptError)
  })

  it('creates keys that unlock with the password and with the recovery key', async () => {
    const kdf = { salt: randomBytes(16), ...fast }
    const account = await createAccountKeys('hunter2-but-longer', kdf)
    const ct = await seal(account.content.enc, 'x', te.encode('rahasia'))

    // Password path: re-derive KEK, unwrap, decrypt.
    const { deriveFromPassword } = await import('./crypto')
    const { kek, authKey } = await deriveFromPassword('hunter2-but-longer', kdf)
    expect(toHex(authKey)).toBe(toHex(account.authKey))
    const viaPassword = await importUserKey(await unwrapUserKey(kek, fromB64(account.keys.wrapped_key)))
    expect(new TextDecoder().decode(await open(viaPassword.enc, 'x', ct))).toBe('rahasia')

    // Recovery path, then re-wrap for a new password with a matching key_check.
    const userKey = await openWithRecoveryKey(account.recoveryKey.toLowerCase(), fromB64(account.keys.recovery_wrapped_key))
    const re = await rewrapForPassword('new-password-123', userKey.slice())
    expect(re.keyCheck.length).toBe(32)
    const { toB64 } = await import('./crypto')
    expect(toB64(re.keyCheck)).toBe(account.keys.key_check)
    await expect(openWithRecoveryKey('0000-'.repeat(13), fromB64(account.keys.recovery_wrapped_key))).rejects.toBeInstanceOf(DecryptError)
  }, 20_000)

  it('formats recovery keys readably and parses forgiving input', () => {
    const raw = randomBytes(32)
    const text = formatRecoveryKey(raw)
    expect(text).toMatch(/^([0-9A-Z]{4}-){12}[0-9A-Z]{4}$/)
    expect(toHex(parseRecoveryKey(` ${text.toLowerCase().replaceAll('-', ' ')} `)!)).toBe(toHex(raw))
    expect(parseRecoveryKey('too-short')).toBeNull()
  })

  it('tokenizes like the old server index: diacritics, prefixes, AND queries', () => {
    expect(documentTerms('Café')).toEqual(['caf', 'cafe'])
    const doc = new Set(documentTerms('Meeting notes: Rencana liburan ke Bali'))
    expect(queryTerms('MEET liburan').every((t) => doc.has(t))).toBe(true)
    expect(queryTerms('rencána').every((t) => doc.has(t))).toBe(true)
    expect(queryTerms('meetings').every((t) => doc.has(t))).toBe(false)
    expect(queryTerms('internationalization')).toEqual(['internationa'])
    expect(documentTerms('AI go')).toEqual(['ai', 'go'])
  })
})
