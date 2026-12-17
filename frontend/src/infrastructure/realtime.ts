// WebSocket adapter: single-use ticket → /ws, heartbeat, exponential-backoff reconnect, and a
// resync after every reconnect (events sent while we were away are not replayed).
import type { RealtimeChannel, RealtimeHandlers } from '@/application/ports'
import type { RealtimeEvent } from '@/domain/types'
import type { HttpClient } from './http'

const PING_MS = 25_000
const MAX_BACKOFF_MS = 30_000

export class WsRealtimeChannel implements RealtimeChannel {
  private ws: WebSocket | null = null
  private handlers: RealtimeHandlers | null = null
  private stopped = true
  private attempts = 0
  private everConnected = false
  private ping: ReturnType<typeof setInterval> | undefined
  private retry: ReturnType<typeof setTimeout> | undefined

  constructor(private readonly http: HttpClient) {}

  connect(handlers: RealtimeHandlers) {
    this.handlers = handlers
    this.stopped = false
    this.everConnected = false
    void this.open()
    globalThis.addEventListener?.('online', this.onOnline)
  }

  disconnect() {
    this.stopped = true
    globalThis.removeEventListener?.('online', this.onOnline)
    clearTimeout(this.retry)
    clearInterval(this.ping)
    this.ws?.close()
    this.ws = null
  }

  private onOnline = () => {
    if (!this.ws && !this.stopped) {
      clearTimeout(this.retry)
      void this.open()
    }
  }

  private socketUrl(ticket: string): string {
    const base = this.http.base || globalThis.location.origin
    return `${base.replace(/^http/, 'ws')}/ws?ticket=${encodeURIComponent(ticket)}`
  }

  private async open() {
    if (this.stopped) return
    this.handlers?.state('connecting')
    let ticket: string
    try {
      ticket = (await this.http.request<{ ticket: string }>('POST', '/api/v1/ws/ticket')).ticket
    } catch {
      return this.scheduleRetry()
    }
    if (this.stopped) return
    const ws = new WebSocket(this.socketUrl(ticket))
    this.ws = ws
    ws.onmessage = (m) => this.onMessage(m.data)
    ws.onclose = () => {
      clearInterval(this.ping)
      if (this.ws === ws) this.ws = null
      this.scheduleRetry()
    }
  }

  private onMessage(data: unknown) {
    let msg: RealtimeEvent
    try {
      msg = JSON.parse(String(data)) as RealtimeEvent
    } catch {
      return
    }
    switch (msg.type) {
      case 'hello':
        this.attempts = 0
        this.handlers?.state('online')
        if (this.everConnected) this.handlers?.resync()
        this.everConnected = true
        clearInterval(this.ping)
        this.ping = setInterval(() => this.ws?.send('{"type":"ping"}'), PING_MS)
        return
      case 'pong':
        return
      case 'resync':
        this.handlers?.resync()
        return
      default:
        this.handlers?.event(msg)
    }
  }

  private scheduleRetry() {
    if (this.stopped) return
    this.handlers?.state('offline')
    const delay = Math.min(MAX_BACKOFF_MS, 1000 * 2 ** this.attempts) * (0.75 + Math.random() / 2)
    this.attempts++
    clearTimeout(this.retry)
    this.retry = setTimeout(() => void this.open(), delay)
  }
}
