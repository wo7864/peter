import { ReconnectingSocket } from '../../shared/api/socket'
import type { CalendarNotice } from '../../shared/types/CalendarNotice'

/** 캘린더는 휴대폰 백그라운드 복귀 등으로 더 오래 끊겨 있을 수 있어 재시도 상한을 길게 둔다. */
const RETRY_MAX_MS = 15_000

type Listener = (notice: CalendarNotice) => void

/**
 * `/ws/calendar` 연결 하나를 화면 전체가 나눠 쓴다(캘린더 페이지, 비서 알림).
 * 듣는 쪽이 없으면 닫는다. 다시 연결하면 `events_changed`를 흉내 내 보고 있는 기간을 다시 읽게 한다.
 */
class CalendarSocket {
  private socket: ReconnectingSocket | null = null
  private listeners = new Set<Listener>()
  private readonly token: string

  constructor(token: string) {
    this.token = token
  }

  subscribe(listener: Listener): () => void {
    this.listeners.add(listener)
    this.socket ??= new ReconnectingSocket({
      token: this.token,
      path: () => '/ws/calendar',
      maxRetryMs: RETRY_MAX_MS,
      onOpen: (reconnected) => {
        if (reconnected) this.emit({ type: 'events_changed' })
      },
      onMessage: (data) => this.emit(JSON.parse(data as string) as CalendarNotice),
    })
    return () => {
      this.listeners.delete(listener)
      if (this.listeners.size === 0) {
        this.socket?.dispose()
        this.socket = null
      }
    }
  }

  private emit(notice: CalendarNotice) {
    for (const listener of this.listeners) listener(notice)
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
