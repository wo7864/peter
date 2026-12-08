import { useEffect, useState } from 'react'
import { useChatStoreApi } from '../../features/chat/store'
import { showToast } from '../../shared/ui/toastStore'

/** 잠깐 끊겼다 바로 붙는 경우(앱 복귀 직후 등)는 띠를 띄우지 않는다. */
const SHOW_AFTER_MS = 1_500

type Link = 'ok' | 'offline' | 'lost'

/**
 * 연결이 끊겼을 때 상단 바 아래에 띄우는 띠. 오프라인이거나, 대화를 보는 중 연결됐던 대화 소켓이 끊기면 보인다.
 * 띠를 보인 뒤 다시 연결되면 "다시 연결됨" 토스트를 띄운다.
 */
export function ConnectionBanner({ watchChat }: { watchChat: boolean }) {
  const [link, setLink] = useState<Link>('ok')
  const chat = useChatStoreApi()

  useEffect(() => {
    // 처음 연결하는 중(대화를 막 연 때)은 끊김이 아니다. 한 번 연결된 뒤 끊긴 것만 본다.
    let seenOpen = false
    let shown = false
    let timer: number | undefined
    const evaluate = () => {
      const socket = chat.getState().socket
      if (socket === 'open') seenOpen = true
      const next: Link = !navigator.onLine ? 'offline' : watchChat && seenOpen && socket !== 'open' ? 'lost' : 'ok'
      window.clearTimeout(timer)
      if (next === 'ok') {
        if (shown) showToast('다시 연결됨')
        shown = false
        setLink('ok')
        return
      }
      timer = window.setTimeout(() => {
        shown = true
        setLink(next)
      }, SHOW_AFTER_MS)
    }
    const unsubscribe = chat.subscribe((state, previous) => {
      if (state.socket !== previous.socket) evaluate()
    })
    window.addEventListener('online', evaluate)
    window.addEventListener('offline', evaluate)
    const first = window.setTimeout(evaluate, 0)
    return () => {
      unsubscribe()
      window.removeEventListener('online', evaluate)
      window.removeEventListener('offline', evaluate)
      window.clearTimeout(first)
      window.clearTimeout(timer)
    }
  }, [chat, watchChat])

  if (link === 'ok') return null
  return (
    <div className="m-banner" role="status">
      {link === 'lost' ? '연결이 끊겼습니다 · 다시 연결하는 중…' : '오프라인 · 인터넷에 다시 연결되면 이어집니다'}
    </div>
  )
}
