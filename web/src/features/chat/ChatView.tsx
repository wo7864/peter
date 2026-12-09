import { useEffect, useLayoutEffect, useRef, useState, type FormEvent, type KeyboardEvent, type ReactNode } from 'react'
import { useNarrowScreen } from '../../shared/platform/viewport'
import { Icon } from '../../shared/ui/icons'
import { TodoPanel } from '../todos/TodoPanel'
import { ChatHeader, type ChatHeaderProps } from './ChatHeader'
import { ChatItemView } from './ChatItemView'
import { answerOf, decisionOf } from './decision'
import type { ChatItem } from './model'
import { useChatStore } from './store'
import { createArtifactTab, createBrowserTab } from '../panels/tabs'
import { useLayout } from '../workspace/layout'
import { useChatSession } from './useChatSession'
import './chat.css'

const SOCKET_LABEL = { connecting: '연결 중', open: '연결됨', closed: '연결 끊김' } as const

/** 맨 아래에서 이 거리 안이면 새 내용을 따라 내려간다(px, 휴대폰). */
const STICK_PX = 80
/** 휴대폰 입력창이 자라는 최대 줄 수. */
const MAX_COMPOSER_LINES = 6

/** 새 대화 첫 화면의 빠른 실행. 누르면 문장을 그대로 보낸다. */
const QUICK_ACTIONS = [
  { label: '오늘 메일 브리핑', prompt: '오늘 받은 메일을 확인하고 중요한 것부터 짧게 브리핑해 줘.' },
  { label: '받은편지함 정리', prompt: '받은편지함을 훑어보고 정리 방안을 제안해 줘. 바꾸기 전에 먼저 알려 줘.' },
  { label: '할 일 계획 세우기', prompt: '오늘 할 일을 정리하고 우선순위를 정하는 걸 도와줘.' },
] as const

interface Props {
  sessionId: string
  /** 대화가 속한 프로젝트. 에이전트가 연 패널 탭이 이 프로젝트 칸 묶음에 붙는다. */
  project: string | null
  onSessionLost: () => void
  /** 입력창 안내 문구. */
  placeholder?: string
  /** 휴대폰 상단 바. 넘기면 상태줄 대신 이 바를 그린다. */
  header?: ChatHeaderProps
  /** 상단 바 바로 아래에 놓을 줄(휴대폰 상태 줄). */
  strip?: ReactNode
  /** 있으면 `/clear` 입력으로 대화를 비운다(코디네이터 대화). */
  onClear?: () => void
}

export function ChatView({ sessionId, project, onSessionLost, placeholder, header, strip, onClear }: Props) {
  const narrow = useNarrowScreen()
  const { send, cancel } = useChatSession(sessionId, project, onSessionLost)
  const items = useChatStore((state) => state.items)
  const running = useChatStore((state) => state.running)
  const socket = useChatStore((state) => state.socket)
  const todos = useChatStore((state) => state.todos)
  const [draft, setDraft] = useState('')
  const [error, setError] = useState<string | null>(null)
  const endRef = useRef<HTMLDivElement>(null)
  const scroller = useRef<HTMLDivElement>(null)
  const textarea = useRef<HTMLTextAreaElement>(null)
  // 휴대폰: 사용자가 위쪽을 읽는 중이면 끌어내리지 않고 "새 메시지" 알약을 띄운다.
  const atBottom = useRef(true)
  const [unseen, setUnseen] = useState(false)

  useEffect(() => {
    if (!narrow || atBottom.current) endRef.current?.scrollIntoView({ block: 'end' })
    else setUnseen(true)
  }, [items, narrow])

  const onScroll = () => {
    const element = scroller.current
    if (!element) return
    atBottom.current = element.scrollHeight - element.scrollTop - element.clientHeight < STICK_PX
    if (atBottom.current) setUnseen(false)
  }

  const scrollToEnd = () => {
    atBottom.current = true
    setUnseen(false)
    endRef.current?.scrollIntoView({ block: 'end', behavior: 'smooth' })
  }

  // 입력창은 내용에 맞춰 1~6줄로 자란다.
  useLayoutEffect(() => {
    const element = textarea.current
    if (!element) return
    element.style.height = 'auto'
    const line = parseFloat(getComputedStyle(element).lineHeight) || 22
    element.style.height = `${Math.min(element.scrollHeight, line * MAX_COMPOSER_LINES + 4)}px`
  }, [draft])

  const sendText = async (text: string) => {
    atBottom.current = true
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
    if (!text) return
    if (text === '/clear' && onClear) {
      setDraft('')
      onClear()
      return
    }
    await sendText(text)
  }

  const onKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    // 휴대폰 키보드에는 Shift+Enter가 없어 Enter는 줄바꿈이고, 전송은 버튼으로 한다.
    if (narrow) return
    // 한글 조합 중의 Enter는 조합 확정이므로 전송하지 않는다.
    if (event.key === 'Enter' && !event.shiftKey && !event.nativeEvent.isComposing) {
      event.preventDefault()
      void submit()
    }
  }

  const visible = items.filter(isVisible)

  return (
    <section className="chat">
      {header && <ChatHeader {...header} onCancel={() => void cancel()} />}
      {strip}
      {!header && socket !== 'open' && (
        <div className="status-bar">
          <span className="socket" data-state={socket}>
            {SOCKET_LABEL[socket]}
          </span>
        </div>
      )}

      <div
        className="messages"
        ref={scroller}
        onScroll={narrow ? onScroll : undefined}
        onClick={(event) => {
          const link = (event.target as Element).closest<HTMLAnchorElement>('a[data-local]')
          if (!link) return
          event.preventDefault()
          if (project) openLocalLink(project, link.getAttribute('href') ?? '', link.textContent ?? '')
        }}
      >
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
        {visible.map((item) => (
          <ChatItemView key={item.key} item={item} sessionId={sessionId} />
        ))}
        {running && visible.at(-1)?.kind !== 'assistant' && <p className="item working">작업 중</p>}
        <div ref={endRef} />
      </div>

      {error && <p className="hint error composer-error">{error}</p>}
      <form className="composer" onSubmit={(event) => void submit(event)}>
        {narrow && unseen && (
          <button type="button" className="new-messages" onClick={scrollToEnd}>
            <Icon name="down" size={16} /> 새 메시지
          </button>
        )}
        <textarea
          ref={textarea}
          value={draft}
          onChange={(event) => setDraft(event.target.value)}
          onKeyDown={onKeyDown}
          placeholder={running ? '진행 중에도 이어서 지시할 수 있어요' : (placeholder ?? '무엇을 할까요?')}
          aria-label="메시지"
          rows={1}
        />
        <div className="actions">
          {running && (
            <button type="button" className="stop" aria-label="작업 중단" title="작업 중단" onClick={() => void cancel()}>
              <Icon name="stop" size={14} strokeWidth={2.6} />
            </button>
          )}
          <button
            type="submit"
            className="send"
            aria-label="보내기"
            disabled={!draft.trim()}
            hidden={running && !draft.trim()}
          >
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
/** `artifact:<id>`는 아티팩트 탭으로, `file:///…`은 PC의 브라우저 패널로 연다. */
function openLocalLink(project: string, href: string, title: string) {
  const artifact = href.startsWith('artifact:') ? href.slice('artifact:'.length) : null
  useLayout.getState().openTab(project, artifact ? createArtifactTab(artifact, title) : createBrowserTab(href))
}

/** 대화에는 말과 카드만 보인다. 생각과 도구 호출(일정·결정 카드 제외)은 그리지 않는다. */
function isVisible(item: ChatItem): boolean {
  if (item.kind === 'thinking') return false
  // 결정 카드의 답은 말풍선 대신 카드에 표시한다.
  if (item.kind === 'user') return answerOf(item.text) === null
  if (item.kind !== 'tool') return true
  return (item.name.startsWith('calendar_') && item.status === 'done') || (item.name === 'ask_user' && decisionOf(item.input) !== null)
}
