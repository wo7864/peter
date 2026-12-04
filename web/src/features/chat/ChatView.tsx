import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent } from 'react'
import { TodoPanel } from '../todos/TodoPanel'
import { ChatItemView } from './ChatItemView'
import type { ChatItem } from './model'
import { useChatStore } from './store'
import { useChatSession } from './useChatSession'
import './chat.css'

const SOCKET_LABEL = { connecting: '연결 중', open: '연결됨', closed: '연결 끊김' } as const

/** 새 대화 첫 화면의 빠른 실행. 누르면 문장을 그대로 보낸다. */
const QUICK_ACTIONS = [
  { label: '오늘 메일 브리핑', prompt: '오늘 받은 메일을 확인하고 중요한 것부터 짧게 브리핑해 줘.' },
  { label: '받은편지함 정리', prompt: '받은편지함을 훑어보고 정리 방안을 제안해 줘. 바꾸기 전에 먼저 알려 줘.' },
  { label: '할 일 계획 세우기', prompt: '오늘 할 일을 정리하고 우선순위를 정하는 걸 도와줘.' },
] as const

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

  const sendText = async (text: string) => {
    setDraft('')
    setError(null)
    try {
      await send(text)
    } catch (cause) {
      setDraft(text)
      setError(`보내지 못했습니다: ${String(cause)}`)
    }
  }

  const submit = async (event?: FormEvent) => {
    event?.preventDefault()
    const text = draft.trim()
    if (text) await sendText(text)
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
        <span className="socket" data-state={socket}>
          {SOCKET_LABEL[socket]}
        </span>
        <span>
          토큰 입력 {usage.input.toLocaleString()} · 출력 {usage.output.toLocaleString()}
        </span>
        <span className="spacer" />
        {running && <span className="working">작업 중</span>}
      </div>

      <div className="messages">
        <TodoPanel todos={todos} />
        {items.length === 0 && (
          <div className="welcome">
            <p>Peter입니다. 무엇을 도와드릴까요?</p>
            <div className="quick-actions">
              {QUICK_ACTIONS.map((action) => (
                <button key={action.label} type="button" onClick={() => void sendText(action.prompt)}>
                  {action.label}
                </button>
              ))}
            </div>
          </div>
        )}
        {items.filter(isVisible).map((item) => (
          <ChatItemView key={item.key} item={item} token={token} />
        ))}
        <div ref={endRef} />
      </div>

      {error && <p className="hint error composer-error">{error}</p>}
      <form className="composer" onSubmit={(event) => void submit(event)}>
        <textarea
          value={draft}
          onChange={(event) => setDraft(event.target.value)}
          onKeyDown={onKeyDown}
          placeholder={running ? '진행 중에도 이어서 지시할 수 있어요' : '무엇을 할까요?'}
          aria-label="메시지"
          rows={2}
        />
        <div className="actions">
          <span className="hint">Enter 보내기 · Shift+Enter 줄바꿈</span>
          {running && (
            <button type="button" className="stop" onClick={() => void cancel()}>
              중단
            </button>
          )}
          <button type="submit" className="send" aria-label="보내기" disabled={!draft.trim()}>
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" aria-hidden="true">
              <path d="M12 19V5M5 12l7-7 7 7" />
            </svg>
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
