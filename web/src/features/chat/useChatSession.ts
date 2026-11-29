import { useCallback, useEffect } from 'react'
import { EventSocket } from '../../shared/api/events'
import { postJson } from '../../shared/api/http'
import type { SendMessageRequest } from '../../shared/types/SendMessageRequest'
import { usePanelStore } from '../panels/store'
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
        if (message.type !== 'event') return
        const prevSeq = useChatStore.getState().lastSeq
        store.apply({ seq: message.seq, event: message.event })
        if (message.seq <= prevSeq) return
        const panel = usePanelStore.getState()
        if (message.event.type === 'tab_opened') panel.openTab(message.event.tab)
        else if (message.event.type === 'tab_closed') {
          if (message.event.id) panel.closeTab(message.event.id)
          else panel.closeAllTabs()
        }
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
        // 다른 탭에서 세션을 삭제했으면 서버에 없다.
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
