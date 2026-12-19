// Reminder notifications, imported into the generated service worker. The push carries the
// note title *encrypted*; it is opened here with the key this device stored at sign-in
// (IndexedDB, non-extractable), so push services never see note content.
const KEYS_DB = 'satria-notes-keys'
const KEYS_STORE = 'keys'

function keysFor(userId) {
  return new Promise((resolve) => {
    const req = indexedDB.open(KEYS_DB, 1)
    req.onupgradeneeded = () => req.result.createObjectStore(KEYS_STORE)
    req.onerror = () => resolve(null)
    req.onsuccess = () => {
      const db = req.result
      try {
        const get = db.transaction(KEYS_STORE).objectStore(KEYS_STORE).get(userId)
        get.onsuccess = () => resolve(get.result ?? null)
        get.onerror = () => resolve(null)
      } catch {
        resolve(null)
      } finally {
        db.close()
      }
    }
  })
}

async function decryptTitle(data) {
  if (!data.title_enc) return ''
  try {
    const keys = await keysFor(data.user_id)
    if (!keys) return ''
    const sealed = Uint8Array.from(atob(data.title_enc), (c) => c.charCodeAt(0))
    if (sealed.length < 29 || sealed[0] !== 1) return ''
    const plain = await crypto.subtle.decrypt(
      {
        name: 'AES-GCM',
        iv: sealed.subarray(1, 13),
        additionalData: new TextEncoder().encode(`entries:title:${data.entry_id}`),
      },
      keys.enc,
      sealed.subarray(13),
    )
    return new TextDecoder().decode(plain).trim()
  } catch {
    return ''
  }
}

self.addEventListener('push', (event) => {
  let data = {}
  try {
    data = event.data ? event.data.json() : {}
  } catch {
    /* not ours */
  }
  if (data.type !== 'reminder') return
  event.waitUntil(
    decryptTitle(data).then((title) =>
      self.registration.showNotification(title || 'Pengingat', {
        body: title ? 'Pengingat catatan' : 'Kamu punya pengingat. Buka untuk melihatnya.',
        icon: '/icon-192.png',
        badge: '/icon-192.png',
        tag: `reminder:${data.entry_id}`,
        data: { url: `/?note=${encodeURIComponent(data.entry_id)}` },
      }),
    ),
  )
})

self.addEventListener('notificationclick', (event) => {
  event.notification.close()
  const url = new URL(event.notification.data?.url ?? '/', self.location.origin).href
  event.waitUntil(
    self.clients.matchAll({ type: 'window', includeUncontrolled: true }).then((list) => {
      const win = list.find((c) => new URL(c.url).origin === self.location.origin)
      if (win) return win.navigate(url).then((c) => (c ?? win).focus())
      return self.clients.openWindow(url)
    }),
  )
})
