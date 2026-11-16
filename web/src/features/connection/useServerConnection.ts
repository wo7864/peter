import { useEffect, useState } from 'react'
import { EventSocket, type SocketStatus } from '../../shared/api/events'
import { getJson, HttpError } from '../../shared/api/http'

interface Health {
  status: string
  version: string
}

export type AuthState = 'checking' | 'ok' | 'unauthorized' | 'unreachable'

export interface ServerConnection {
  auth: AuthState
  socket: SocketStatus
  serverVersion: string | null
}

/** 토큰으로 서버 인증을 확인한 뒤 이벤트 WebSocket을 연다. */
export function useServerConnection(token: string): ServerConnection {
  const [auth, setAuth] = useState<AuthState>('checking')
  const [socket, setSocket] = useState<SocketStatus>('closed')
  const [serverVersion, setServerVersion] = useState<string | null>(null)

  useEffect(() => {
    let cancelled = false
    getJson<Health>('/api/health', token)
      .then(() => !cancelled && setAuth('ok'))
      .catch((error: unknown) => {
        if (cancelled) return
        const unauthorized = error instanceof HttpError && error.status === 401
        setAuth(unauthorized ? 'unauthorized' : 'unreachable')
      })
    return () => {
      cancelled = true
    }
  }, [token])

  useEffect(() => {
    if (auth !== 'ok') return
    const events = new EventSocket(token, {
      onStatus: setSocket,
      onMessage: (message) => {
        if (message.type === 'hello') setServerVersion(message.server_version)
      },
    })
    return () => events.dispose()
  }, [auth, token])

  return { auth, socket, serverVersion }
}
