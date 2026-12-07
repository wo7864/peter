import { wsUrl } from '../platform/server'
import { authToken } from './auth'

/** 서버가 선택하는 서브프로토콜. 서버의 `api::WS_PROTOCOL`과 같아야 한다. */
export const PROTOCOL = 'agent.v1'

const RETRY_MIN_MS = 1_000
const DEFAULT_RETRY_MAX_MS = 10_000

export type SocketStatus = 'connecting' | 'open' | 'closed'

export interface ReconnectingSocketOptions {
  /** 연결할 때마다 부른다. 쿼리에 다시 연결 위치 같은 값을 담을 수 있다. 예: `/ws/events?session=...`. */
  path: () => string
  /** 바이너리 프레임을 `ArrayBuffer`로 받는다. */
  binary?: boolean
  /** 재시도 간격의 상한(밀리초). 기본 10초. */
  maxRetryMs?: number
  onStatus?: (status: SocketStatus) => void
  /** 연결이 열렸을 때. `reconnected`는 끊겼다가 다시 열린 경우. */
  onOpen?: (reconnected: boolean) => void
  onMessage: (data: string | ArrayBuffer) => void
}

/**
 * WebSocket 연결. 끊기면 지수 백오프로 다시 연결하고, 휴대폰이 백그라운드에서 돌아오거나 온라인이 되면 기다리지 않고 바로 붙는다.
 * 토큰은 URL이 아니라 `Sec-WebSocket-Protocol`(`bearer.<토큰>`)로 보낸다.
 */
export class ReconnectingSocket {
  private socket: WebSocket | null = null
  private retryMs = RETRY_MIN_MS
  private retryTimer: number | undefined
  private disposed = false
  private everOpened = false
  private readonly options: ReconnectingSocketOptions
  private readonly resume = () => {
    if (document.visibilityState === 'visible') this.reconnectNow()
  }

  constructor(options: ReconnectingSocketOptions) {
    this.options = options
    document.addEventListener('visibilitychange', this.resume)
    window.addEventListener('online', this.resume)
    this.connect()
  }

  send(text: string): void {
    if (this.socket?.readyState === WebSocket.OPEN) this.socket.send(text)
  }

  /** 끊겨 있으면 다음 재시도를 기다리지 않고 바로 다시 연결한다. */
  reconnectNow(): void {
    const state = this.socket?.readyState
    if (this.disposed || state === WebSocket.OPEN || state === WebSocket.CONNECTING) return
    window.clearTimeout(this.retryTimer)
    this.retryMs = RETRY_MIN_MS
    this.connect()
  }

  dispose(): void {
    this.disposed = true
    window.clearTimeout(this.retryTimer)
    document.removeEventListener('visibilitychange', this.resume)
    window.removeEventListener('online', this.resume)
    const socket = this.socket
    this.socket = null
    socket?.close()
  }

  private connect(): void {
    const { path, binary, maxRetryMs = DEFAULT_RETRY_MAX_MS, onStatus, onOpen, onMessage } = this.options
    const socket = new WebSocket(wsUrl(path()), [PROTOCOL, `bearer.${authToken()}`])
    if (binary) socket.binaryType = 'arraybuffer'
    this.socket = socket
    onStatus?.('connecting')

    socket.onopen = () => {
      this.retryMs = RETRY_MIN_MS
      onStatus?.('open')
      onOpen?.(this.everOpened)
      this.everOpened = true
    }
    socket.onmessage = (event: MessageEvent<string | ArrayBuffer>) => onMessage(event.data)
    socket.onclose = () => {
      // 이미 새 연결로 바뀌었거나 닫은 뒤의 close는 무시한다.
      if (this.disposed || this.socket !== socket) return
      onStatus?.('closed')
      this.retryTimer = window.setTimeout(() => this.connect(), this.retryMs)
      this.retryMs = Math.min(this.retryMs * 2, maxRetryMs)
    }
  }
}
