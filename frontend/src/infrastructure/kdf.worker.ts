// Argon2id off the main thread so typing/animations stay smooth during login (64 MiB, ~1 s).
import { argon2id } from 'hash-wasm'

interface Job {
  password: string
  salt: Uint8Array
  m: number
  t: number
  p: number
}

self.onmessage = async (e: MessageEvent<Job>) => {
  const { password, salt, m, t, p } = e.data
  try {
    const out = (await argon2id({
      password,
      salt,
      parallelism: p,
      iterations: t,
      memorySize: m,
      hashLength: 32,
      outputType: 'binary',
    })) as Uint8Array<ArrayBuffer>
    self.postMessage({ out }, { transfer: [out.buffer] })
  } catch (err) {
    self.postMessage({ error: err instanceof Error ? err.message : String(err) })
  }
}
