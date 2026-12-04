import { PROTOCOL } from '../../shared/api/events'
import type { CalendarNotice } from '../../shared/types/CalendarNotice'

const RETRY_MIN_MS = 1_000
const RETRY_MAX_MS = 15_000

type Listener = (notice: CalendarNotice) => void

/**
 * `/ws/calendar` 연결 하나를 화면 전체가 나눠 쓴다(캘린더 페이지, 비서 알림).
 * 듣는 쪽이 없으면 닫고, 끊기면 지수 백오프로 다시 연결한다.
 * 다시 연결하면 `events_changed`를 흉내 내 보고 있는 기간을 다시 읽게 한다.
 */
class CalendarSocket {
  private socket: WebSocket | null = null
  private listeners = new Set<Listener>()
  private retryMs = RETRY_MIN_MS
  private retryTimer: number | undefined
  private reconnecting = false
  private readonly token: string

  constructor(token: string) {
    this.token = token
  }

  subscribe(listener: Listener): () => void {
    this.listeners.add(listener)
    if (!this.socket) this.connect()
    return () => {
      this.listeners.delete(listener)
      if (this.listeners.size === 0) this.close()
    }
  }

  private emit(notice: CalendarNotice) {
    for (const listener of this.listeners) listener(notice)
  }

  private connect() {
    const scheme = window.location.protocol === 'https:' ? 'wss:' : 'ws:'
    const socket = new WebSocket(`${scheme}//${window.location.host}/ws/calendar`, [PROTOCOL, `bearer.${this.token}`])
    this.socket = socket
    socket.onopen = () => {
      this.retryMs = RETRY_MIN_MS
      if (this.reconnecting) this.emit({ type: 'events_changed' })
      this.reconnecting = false
    }
    socket.onmessage = (event: MessageEvent<string>) => this.emit(JSON.parse(event.data) as CalendarNotice)
    socket.onclose = () => {
      if (this.socket !== socket) return
      this.reconnecting = true
      this.retryTimer = window.setTimeout(() => this.connect(), this.retryMs)
      this.retryMs = Math.min(this.retryMs * 2, RETRY_MAX_MS)
    }
  }

  private close() {
    window.clearTimeout(this.retryTimer)
    const socket = this.socket
    this.socket = null
    socket?.close()
  }
}

const sockets = new Map<string, CalendarSocket>()

export function subscribeCalendar(token: string, listener: Listener): () => void {
  let socket = sockets.get(token)
  if (!socket) {
    socket = new CalendarSocket(token)
    sockets.set(token, socket)
  }
  return socket.subscribe(listener)
}
