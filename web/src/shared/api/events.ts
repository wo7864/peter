import { wsUrl } from '../platform/server'
import type { ClientMessage } from '../types/ClientMessage'
import type { ServerMessage } from '../types/ServerMessage'

/** 서버가 선택하는 서브프로토콜. 서버의 `api::WS_PROTOCOL`과 같아야 한다. */
export const PROTOCOL = 'agent.v1'
const RETRY_MIN_MS = 1_000
const RETRY_MAX_MS = 10_000

export type SocketStatus = 'connecting' | 'open' | 'closed'

export interface EventSocketOptions {
  token: string
  /** 구독할 세션. 없으면 연결 확인용 `hello`만 받는다. */
  session?: string
  /** 다시 연결할 때 이 번호 이후의 이벤트부터 받는다. */
  lastSeq?: () => number
  onStatus: (status: SocketStatus) => void
  onMessage: (message: ServerMessage) => void
}

/**
 * 이벤트 WebSocket 연결. 끊기면 지수 백오프로 다시 연결하고, 마지막으로 받은 seq 이후부터 이어 받는다.
 * 토큰은 URL이 아니라 `Sec-WebSocket-Protocol`(`bearer.<토큰>`)로 보낸다.
 */
export class EventSocket {
  private socket: WebSocket | null = null
  private retryMs = RETRY_MIN_MS
  private retryTimer: number | undefined
  private disposed = false
  private readonly options: EventSocketOptions

  constructor(options: EventSocketOptions) {
    this.options = options
    this.connect()
  }

  send(message: ClientMessage): void {
    if (this.socket?.readyState === WebSocket.OPEN) {
      this.socket.send(JSON.stringify(message))
    }
  }

  /** 끊겨 있으면 다음 재시도를 기다리지 않고 바로 다시 연결한다(앱 복귀·온라인 전환 때). */
  reconnectNow(): void {
    if (this.disposed || this.socket?.readyState === WebSocket.OPEN || this.socket?.readyState === WebSocket.CONNECTING) return
    window.clearTimeout(this.retryTimer)
    this.retryMs = RETRY_MIN_MS
    this.connect()
  }

  dispose(): void {
    this.disposed = true
    window.clearTimeout(this.retryTimer)
    this.socket?.close()
  }

  private url(): string {
    const params = new URLSearchParams()
    if (this.options.session) {
      params.set('session', this.options.session)
      params.set('last_seq', String(this.options.lastSeq?.() ?? 0))
    }
    const query = params.size > 0 ? `?${params}` : ''
    return wsUrl(`/ws/events${query}`)
  }

  private connect(): void {
    const socket = new WebSocket(this.url(), [PROTOCOL, `bearer.${this.options.token}`])
    this.socket = socket
    this.options.onStatus('connecting')

    socket.onopen = () => {
      this.retryMs = RETRY_MIN_MS
      this.options.onStatus('open')
    }
    socket.onmessage = (event: MessageEvent<string>) => {
      this.options.onMessage(JSON.parse(event.data) as ServerMessage)
    }
    socket.onclose = () => {
      if (this.disposed) return
      this.options.onStatus('closed')
      this.retryTimer = window.setTimeout(() => this.connect(), this.retryMs)
      this.retryMs = Math.min(this.retryMs * 2, RETRY_MAX_MS)
    }
  }
}
