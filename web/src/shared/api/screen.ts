import type { ScreenMessage } from '../types/ScreenMessage'
import { ReconnectingSocket, type SocketStatus } from './socket'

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

/** 디바이스 화면 WebSocket. */
export class ScreenSocket {
  private readonly socket: ReconnectingSocket

  constructor(options: ScreenSocketOptions) {
    this.socket = new ReconnectingSocket({
      token: options.token,
      path: () => {
        const query = new URLSearchParams({ device: options.device })
        if (options.codec) query.set('codec', options.codec)
        return `/ws/screen?${query}`
      },
      binary: true,
      onStatus: options.onStatus,
      onMessage: (data) => {
        if (typeof data === 'string') options.onMessage(JSON.parse(data) as ScreenMessage)
        else options.onBinary(data)
      },
    })
  }

  dispose(): void {
    this.socket.dispose()
  }
}
