import type { ScreenMessage } from '../types/ScreenMessage'
import { PROTOCOL, type SocketStatus } from './events'

const RETRY_MIN_MS = 1_000
const RETRY_MAX_MS = 10_000

export interface ScreenSocketOptions {
  token: string
  device: string
  /** 디코딩할 수 있으면 `h264`. 서버가 영상을 지원하지 않으면 JPEG로 보낸다. */
  codec?: 'h264'
  onStatus: (status: SocketStatus) => void
  /** 바이너리 프레임. 마지막 모드 메시지(`video`/`images`)에 따라 H.264 패킷이거나 JPEG다. */
  onBinary: (data: ArrayBuffer) => void
  onMessage: (message: ScreenMessage) => void
}

/** 디바이스 화면 WebSocket. 끊기면 지수 백오프로 다시 연결한다. */
export class ScreenSocket {
  private socket: WebSocket | null = null
  private retryMs = RETRY_MIN_MS
  private retryTimer: number | undefined
  private disposed = false
  private readonly options: ScreenSocketOptions

  constructor(options: ScreenSocketOptions) {
    this.options = options
    this.connect()
  }

  dispose(): void {
    this.disposed = true
    window.clearTimeout(this.retryTimer)
    this.socket?.close()
  }

  private connect(): void {
    const scheme = window.location.protocol === 'https:' ? 'wss:' : 'ws:'
    const query = new URLSearchParams({ device: this.options.device })
    if (this.options.codec) query.set('codec', this.options.codec)
    const socket = new WebSocket(`${scheme}//${window.location.host}/ws/screen?${query}`, [
      PROTOCOL,
      `bearer.${this.options.token}`,
    ])
    socket.binaryType = 'arraybuffer'
    this.socket = socket
    this.options.onStatus('connecting')

    socket.onopen = () => {
      this.retryMs = RETRY_MIN_MS
      this.options.onStatus('open')
    }
    socket.onmessage = (event: MessageEvent<ArrayBuffer | string>) => {
      if (typeof event.data === 'string') {
        this.options.onMessage(JSON.parse(event.data) as ScreenMessage)
      } else {
        this.options.onBinary(event.data)
      }
    }
    socket.onclose = () => {
      if (this.disposed) return
      this.options.onStatus('closed')
      this.retryTimer = window.setTimeout(() => this.connect(), this.retryMs)
      this.retryMs = Math.min(this.retryMs * 2, RETRY_MAX_MS)
    }
  }
}
