import { useCallback, useEffect } from 'react'
import { EventSocket } from '../../shared/api/events'
import { postJson } from '../../shared/api/http'
import { sendDesktopNotification } from '../../shared/platform/notify'
import { isAppFocused } from '../../shared/platform/window'
import type { SendMessageRequest } from '../../shared/types/SendMessageRequest'
import { usePanelStore } from '../panels/store'
import { useChatStore } from './store'

/** 이보다 오래된 턴 끝 이벤트는 다시 받은 기록으로 보고 알리지 않는다. */
const FRESH_EVENT_MS = 60_000
/** 알림 본문에 넣을 마지막 답의 최대 글자 수. */
const NOTIFY_BODY_CHARS = 120

/** 세션 이벤트 스트림을 스토어에 연결하고, 메시지 전송·중단 명령을 제공한다. */
export function useChatSession(token: string, sessionId: string, onSessionLost: () => void) {
  useEffect(() => {
    const store = useChatStore.getState()
    store.reset()
    // 이 대화를 앞에 띄워 보고 있는지 서버에 알린다. 보고 있으면 서버가 푸시 알림을 보내지 않는다.
    const reportVisible = () => {
      void isAppFocused().then((visible) => socket.send({ type: 'visible', visible }))
    }
    const socket = new EventSocket({
      token,
      session: sessionId,
      lastSeq: () => useChatStore.getState().lastSeq,
      onStatus: (status) => {
        store.setSocket(status)
        if (status === 'open') reportVisible()
      },
      onMessage: (message) => {
        if (message.type !== 'event') return
        const prevSeq = useChatStore.getState().lastSeq
        store.apply({ seq: message.seq, event: message.event })
        if (message.seq <= prevSeq) return
        if (message.event.type === 'turn_finished' && message.event.reason !== 'cancelled') {
          const fresh = message.at_ms !== undefined && Date.now() - message.at_ms < FRESH_EVENT_MS
          if (fresh) notifyTurnFinished(message.event.reason)
        }
        const panel = usePanelStore.getState()
        if (message.event.type === 'tab_opened') panel.openTab(message.event.tab)
        else if (message.event.type === 'tab_closed') {
          if (message.event.id) panel.closeTab(message.event.id)
          else panel.closeAllTabs()
        }
      },
    })
    // 휴대폰은 백그라운드에서 소켓이 끊긴다. 앱이 다시 보이거나 온라인이 되면 바로 다시 붙는다.
    const resume = () => {
      if (document.visibilityState === 'visible') socket.reconnectNow()
    }
    document.addEventListener('visibilitychange', resume)
    window.addEventListener('online', resume)
    document.addEventListener('visibilitychange', reportVisible)
    window.addEventListener('focus', reportVisible)
    window.addEventListener('blur', reportVisible)
    return () => {
      document.removeEventListener('visibilitychange', resume)
      window.removeEventListener('online', resume)
      document.removeEventListener('visibilitychange', reportVisible)
      window.removeEventListener('focus', reportVisible)
      window.removeEventListener('blur', reportVisible)
      socket.dispose()
    }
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

/** 데스크톱 앱 창이 뒤에 있을 때 보고 있던 대화의 턴이 끝나면 OS 알림을 띄운다. */
function notifyTurnFinished(reason: string) {
  void isAppFocused().then((focused) => {
    if (focused) return
    const head = reason === 'completed' ? '작업 끝' : reason === 'error' ? '작업 실패' : '작업 멈춤'
    const last = useChatStore.getState().items.findLast((item) => item.kind === 'assistant' || item.kind === 'notice')
    const text = last && 'text' in last ? last.text.replace(/\s+/g, ' ').trim() : ''
    const body = text.length > NOTIFY_BODY_CHARS ? `…${text.slice(-NOTIFY_BODY_CHARS)}` : text
    void sendDesktopNotification(`Peter · ${head}`, body || 'Peter에서 결과를 확인하세요.')
  })
}
