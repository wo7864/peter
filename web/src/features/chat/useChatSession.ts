import { useCallback, useEffect } from 'react'
import { EventSocket } from '../../shared/api/events'
import { postJson } from '../../shared/api/http'
import type { SendMessageRequest } from '../../shared/types/SendMessageRequest'
import { useChatStore } from './store'

/** 세션 이벤트 스트림을 스토어에 연결하고, 메시지 전송·중단 명령을 제공한다. */
export function useChatSession(token: string, sessionId: string, onSessionLost: () => void) {
  useEffect(() => {
    const store = useChatStore.getState()
    store.reset()
    const socket = new EventSocket({
      token,
      session: sessionId,
      lastSeq: () => useChatStore.getState().lastSeq,
      onStatus: store.setSocket,
      onMessage: (message) => {
        if (message.type === 'event') store.apply({ seq: message.seq, event: message.event })
      },
    })
    return () => socket.dispose()
  }, [token, sessionId])

  const send = useCallback(
    async (text: string) => {
      const body: SendMessageRequest = { text }
      try {
        await postJson(`/api/sessions/${sessionId}/messages`, token, body)
      } catch (error) {
        // 서버가 재시작되면 메모리의 세션이 사라진다.
        if (error instanceof Error && 'status' in error && error.status === 404) onSessionLost()
        else throw error
      }
    },
    [token, sessionId, onSessionLost],
  )

  const cancel = useCallback(async () => {
    await postJson(`/api/sessions/${sessionId}/cancel`, token)
  }, [token, sessionId])

  return { send, cancel }
}
