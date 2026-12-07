import type { ClientMessage } from '../types/ClientMessage'
import type { ServerMessage } from '../types/ServerMessage'
import { ReconnectingSocket, type SocketStatus } from './socket'

export interface EventSocketOptions {
  token: string
  /** 구독할 세션. 없으면 연결 확인용 `hello`만 받는다. */
  session?: string
  /** 다시 연결할 때 이 번호 이후의 이벤트부터 받는다. */
  lastSeq?: () => number
  onStatus: (status: SocketStatus) => void
  onMessage: (message: ServerMessage) => void
}

/** 이벤트 WebSocket 연결. 다시 연결하면 마지막으로 받은 seq 이후부터 이어 받는다. */
export class EventSocket {
  private readonly socket: ReconnectingSocket

  constructor(options: EventSocketOptions) {
    this.socket = new ReconnectingSocket({
      token: options.token,
      path: () => {
        const params = new URLSearchParams()
        if (options.session) {
          params.set('session', options.session)
          params.set('last_seq', String(options.lastSeq?.() ?? 0))
        }
        const query = params.size > 0 ? `?${params}` : ''
        return `/ws/events${query}`
      },
      onStatus: options.onStatus,
      onMessage: (data) => options.onMessage(JSON.parse(data as string) as ServerMessage),
    })
  }

  send(message: ClientMessage): void {
    this.socket.send(JSON.stringify(message))
  }

  dispose(): void {
    this.socket.dispose()
  }
}
