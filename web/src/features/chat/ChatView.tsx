import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent } from 'react'
import { TodoPanel } from '../todos/TodoPanel'
import { ChatItemView } from './ChatItemView'
import type { ChatItem } from './model'
import { useChatStore } from './store'
import { useChatSession } from './useChatSession'
import './chat.css'

const SOCKET_LABEL = { connecting: '연결 중', open: '연결됨', closed: '연결 끊김' } as const

interface Props {
  token: string
  sessionId: string
  onSessionLost: () => void
}

export function ChatView({ token, sessionId, onSessionLost }: Props) {
  const { send, cancel } = useChatSession(token, sessionId, onSessionLost)
  const items = useChatStore((state) => state.items)
  const running = useChatStore((state) => state.running)
  const socket = useChatStore((state) => state.socket)
  const usage = useChatStore((state) => state.usage)
  const todos = useChatStore((state) => state.todos)
  const [draft, setDraft] = useState('')
  const [error, setError] = useState<string | null>(null)
  const endRef = useRef<HTMLDivElement>(null)

  useEffect(() => {
    endRef.current?.scrollIntoView({ block: 'end' })
  }, [items])

  const submit = async (event?: FormEvent) => {
    event?.preventDefault()
    const text = draft.trim()
    if (!text) return
    setDraft('')
    setError(null)
    try {
      await send(text)
    } catch (cause) {
      setDraft(text)
      setError(`보내지 못했습니다: ${String(cause)}`)
    }
  }

  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    // 한글 조합 중의 Enter는 조합 확정이므로 전송하지 않는다.
    if (event.key === 'Enter' && !event.shiftKey && !event.nativeEvent.isComposing) {
      event.preventDefault()
      void submit()
    }
  }

  return (
    <section className="chat">
      <div className="status-bar">
        <span data-state={socket}>{SOCKET_LABEL[socket]}</span>
        <span>
          토큰 입력 {usage.input.toLocaleString()} · 출력 {usage.output.toLocaleString()}
        </span>
      </div>

      <TodoPanel todos={todos} />

      <div className="messages">
        {items.length === 0 && <p className="hint">무엇을 할까요?</p>}
        {items.filter(isVisible).map((item) => (
          <ChatItemView key={item.key} item={item} />
        ))}
        {running && <p className="hint working">작업 중…</p>}
        <div ref={endRef} />
      </div>

      {error && <p className="hint error">{error}</p>}
      <form className="composer" onSubmit={(event) => void submit(event)}>
        <textarea
          value={draft}
          onChange={(event) => setDraft(event.target.value)}
          onKeyDown={onKeyDown}
          placeholder={running ? '진행 중에도 보낼 수 있습니다' : '메시지 입력 (Shift+Enter 줄바꿈)'}
          rows={3}
        />
        <div className="actions">
          {running && (
            <button type="button" className="stop" onClick={() => void cancel()}>
              중단
            </button>
          )}
          <button type="submit" disabled={!draft.trim()}>
            보내기
          </button>
        </div>
      </form>
    </section>
  )
}

/** 계획은 할 일 패널에 보이므로 `todo_write` 호출 카드는 오류일 때만 보인다. */
function isVisible(item: ChatItem): boolean {
  return !(item.kind === 'tool' && item.name === 'todo_write' && item.status !== 'error')
}
