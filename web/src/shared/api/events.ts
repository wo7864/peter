import type { ClientMessage } from '../types/ClientMessage'
import type { ServerMessage } from '../types/ServerMessage'

/** 서버가 선택하는 서브프로토콜. 서버의 `api::WS_PROTOCOL`과 같아야 한다. */
const PROTOCOL = 'agent.v1'
const RETRY_MIN_MS = 1_000
const RETRY_MAX_MS = 10_000

export type SocketStatus = 'connecting' | 'open' | 'closed'

export interface EventSocketHandlers {
  onStatus: (status: SocketStatus) => void
  onMessage: (message: ServerMessage) => void
}

/**
 * 이벤트 WebSocket 연결. 끊기면 지수 백오프로 다시 연결한다.
 * 토큰은 URL이 아니라 `Sec-WebSocket-Protocol`(`bearer.<토큰>`)로 보낸다.
 */
export class EventSocket {
  private socket: WebSocket | null = null
  private retryMs = RETRY_MIN_MS
  private retryTimer: number | undefined
  private disposed = false
  private readonly token: string
  private readonly handlers: EventSocketHandlers

  constructor(token: string, handlers: EventSocketHandlers) {
    this.token = token
    this.handlers = handlers
    this.connect()
  }

  send(message: ClientMessage): void {
    if (this.socket?.readyState === WebSocket.OPEN) {
      this.socket.send(JSON.stringify(message))
    }
  }

  dispose(): void {
    this.disposed = true
    window.clearTimeout(this.retryTimer)
    this.socket?.close()
  }

  private connect(): void {
    const scheme = window.location.protocol === 'https:' ? 'wss:' : 'ws:'
    const socket = new WebSocket(`${scheme}//${window.location.host}/ws/events`, [
      PROTOCOL,
      `bearer.${this.token}`,
    ])
    this.socket = socket
    this.handlers.onStatus('connecting')

    socket.onopen = () => {
      this.retryMs = RETRY_MIN_MS
      this.handlers.onStatus('open')
    }
    socket.onmessage = (event: MessageEvent<string>) => {
      this.handlers.onMessage(JSON.parse(event.data) as ServerMessage)
    }
    socket.onclose = () => {
      if (this.disposed) return
      this.handlers.onStatus('closed')
      this.retryTimer = window.setTimeout(() => this.connect(), this.retryMs)
      this.retryMs = Math.min(this.retryMs * 2, RETRY_MAX_MS)
    }
  }
}
