// Web Push for reminders. The subscription is tied to this browser; the service worker
// (public/push-sw.js) decrypts the note title with this device's key before showing it.
import type { NotifyStatus, ReminderNotifications } from '@/application/ports'
import { API } from './api'
import type { HttpClient } from './http'

function fromB64Url(s: string): Uint8Array<ArrayBuffer> {
  const b = atob(s.replace(/-/g, '+').replace(/_/g, '/'))
  return Uint8Array.from(b, (c) => c.charCodeAt(0))
}

export class WebPushNotifications implements ReminderNotifications {
  constructor(private readonly http: HttpClient) {}

  private async registration(): Promise<ServiceWorkerRegistration | null> {
    if (!('serviceWorker' in navigator) || !('PushManager' in window) || !('Notification' in window)) return null
    return (await navigator.serviceWorker.getRegistration()) ?? null
  }

  async status(): Promise<NotifyStatus> {
    const reg = await this.registration()
    if (!reg) return 'unsupported'
    if (Notification.permission === 'denied') return 'denied'
    if (Notification.permission !== 'granted') return 'off'
    const sub = await reg.pushManager.getSubscription()
    if (!sub) return 'off'
    // Re-register on every start: subscriptions rotate, and the device may have changed account.
    await this.http.request<void>('POST', `${API}/push/subscriptions`, sub.toJSON())
    return 'on'
  }

  async enable(): Promise<NotifyStatus> {
    const reg = await this.registration()
    if (!reg) return 'unsupported'
    if ((await Notification.requestPermission()) !== 'granted') return Notification.permission === 'denied' ? 'denied' : 'off'
    const { key } = await this.http.request<{ key: string }>('GET', `${API}/push/key`)
    const sub =
      (await reg.pushManager.getSubscription()) ??
      (await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: fromB64Url(key) }))
    await this.http.request<void>('POST', `${API}/push/subscriptions`, sub.toJSON())
    return 'on'
  }

  async disable(): Promise<void> {
    const sub = await (await this.registration())?.pushManager.getSubscription()
    if (!sub) return
    try {
      await this.http.request<void>('DELETE', `${API}/push/subscriptions`, { endpoint: sub.endpoint })
    } finally {
      await sub.unsubscribe()
    }
  }
}
