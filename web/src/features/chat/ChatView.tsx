import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ClipboardEvent,
  type DragEvent,
  type FormEvent,
  type KeyboardEvent,
  type ReactNode,
} from 'react'
import { useNarrowScreen } from '../../shared/platform/viewport'
import { Icon } from '../../shared/ui/icons'
import { TodoPanel } from '../todos/TodoPanel'
import {
  encodeDraftAttachments,
  extractImageFiles,
  prepareDraftAttachments,
  type DraftAttachment,
} from './attachments'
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
/** 처음 그리는 최근 항목 수와, 위로 스크롤할 때마다 더 불러오는 수. */
const INITIAL_ITEMS = 40
const PAGE_ITEMS = 40
/** 맨 위에서 이 거리 안으로 올라오면 이전 항목을 더 그린다(px). */
const LOAD_MORE_PX = 300
/** 이벤트가 이만큼 멈추면 기록을 다 받은 것으로 보고 대화를 보여 준다(ms). */
const SETTLE_MS = 120
/** 기록이 끝나지 않아도 이 시간이 지나면 보여 준다(ms). */
const SETTLE_MAX_MS = 1500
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
  const [attachments, setAttachments] = useState<DraftAttachment[]>([])
  const [sending, setSending] = useState(false)
  const [dragging, setDragging] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const endRef = useRef<HTMLDivElement>(null)
  const scroller = useRef<HTMLDivElement>(null)
  const textarea = useRef<HTMLTextAreaElement>(null)
  const dragDepth = useRef(0)
  const attachmentsRef = useRef<DraftAttachment[]>([])
  // 휴대폰: 사용자가 위쪽을 읽는 중이면 끌어내리지 않고 "새 메시지" 알약을 띄운다.
  const atBottom = useRef(true)
  const [unseen, setUnseen] = useState(false)
  // 처음 열 때 쌓여 오는 기록이 스크롤되는 모습을 보이지 않도록, 받기가 멈출 때까지 가린다.
  const [ready, setReady] = useState(false)
  const [limit, setLimit] = useState(INITIAL_ITEMS)
  const prepend = useRef<{ height: number; top: number } | null>(null)

  useEffect(() => {
    setReady(false)
    setLimit(INITIAL_ITEMS)
    atBottom.current = true
    const timer = window.setTimeout(() => setReady(true), SETTLE_MAX_MS)
    return () => window.clearTimeout(timer)
  }, [sessionId])

  useEffect(() => {
    if (ready || socket !== 'open') return
    const timer = window.setTimeout(() => setReady(true), SETTLE_MS)
    return () => window.clearTimeout(timer)
  }, [ready, socket, items])

  useEffect(() => {
    attachmentsRef.current = attachments
  }, [attachments])

  useEffect(() => {
    return () => {
      for (const att of attachmentsRef.current) URL.revokeObjectURL(att.previewUrl)
    }
  }, [])

  // 이전 항목을 위에 붙인 뒤에는 보던 자리를 그대로 둔다.
  useLayoutEffect(() => {
    const element = scroller.current
    const before = prepend.current
    if (!element || !before) return
    prepend.current = null
    element.scrollTop = before.top + (element.scrollHeight - before.height)
  }, [limit])

  // 맨 아래를 보는 중이면 새 내용을 따라 내려간다. 애니메이션 없이 바로 이동한다.
  useLayoutEffect(() => {
    const element = scroller.current
    if (!element) return
    if (atBottom.current || !ready) {
      element.scrollTop = element.scrollHeight
      setUnseen(false)
    } else if (narrow) setUnseen(true)
  }, [items, ready, narrow])

  const onScroll = () => {
    const element = scroller.current
    if (!element) return
    atBottom.current = element.scrollHeight - element.scrollTop - element.clientHeight < STICK_PX
    if (atBottom.current) setUnseen(false)
    if (ready && element.scrollTop < LOAD_MORE_PX && !prepend.current && hiddenCount > 0) {
      prepend.current = { height: element.scrollHeight, top: element.scrollTop }
      setLimit((value) => value + PAGE_ITEMS)
    }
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

  const addImageFiles = (files: File[]) => {
    if (files.length === 0) return
    const { drafts, error: validationError } = prepareDraftAttachments(files, attachments.length)
    if (drafts.length > 0) setAttachments((prev) => [...prev, ...drafts])
    setError(validationError)
  }

  const removeAttachment = (id: string) => {
    setAttachments((prev) => {
      const target = prev.find((item) => item.id === id)
      if (target) URL.revokeObjectURL(target.previewUrl)
      return prev.filter((item) => item.id !== id)
    })
  }

  const onPaste = (event: ClipboardEvent<HTMLTextAreaElement>) => {
    const files = extractImageFiles(event.clipboardData)
    if (files.length === 0) return
    // 텍스트가 함께 없으면 기본 붙여넣기를 막아 빈 공백이 들어가는 것을 피한다.
    if (!event.clipboardData.getData('text/plain')) {
      event.preventDefault()
    }
    addImageFiles(files)
  }

  const onDragEnter = (event: DragEvent<HTMLElement>) => {
    if (!event.dataTransfer.types.includes('Files')) return
    event.preventDefault()
    dragDepth.current += 1
    setDragging(true)
  }

  const onDragOver = (event: DragEvent<HTMLElement>) => {
    if (!event.dataTransfer.types.includes('Files')) return
    event.preventDefault()
    event.dataTransfer.dropEffect = 'copy'
  }

  const onDragLeave = (event: DragEvent<HTMLElement>) => {
    if (!event.dataTransfer.types.includes('Files')) return
    dragDepth.current = Math.max(0, dragDepth.current - 1)
    if (dragDepth.current === 0) setDragging(false)
  }

  const onDrop = (event: DragEvent<HTMLElement>) => {
    if (!event.dataTransfer.types.includes('Files')) return
    event.preventDefault()
    dragDepth.current = 0
    setDragging(false)
    const files = extractImageFiles(event.dataTransfer)
    if (files.length > 0) {
      addImageFiles(files)
    } else if (event.dataTransfer.files.length > 0) {
      setError('이미지 파일(PNG·JPEG·WebP·GIF)만 첨부할 수 있습니다.')
    }
  }

  const sendMessage = async (text: string, pending: DraftAttachment[] = []) => {
    if (sending) return
    atBottom.current = true
    setSending(true)
    setError(null)
    try {
      const uploads = pending.length > 0 ? await encodeDraftAttachments(pending) : undefined
      setDraft('')
      setAttachments([])
      await send(text, uploads)
      for (const att of pending) URL.revokeObjectURL(att.previewUrl)
    } catch (cause) {
      setDraft(text)
      setAttachments(pending)
      setError(`보내지 못했습니다: ${String(cause)}`)
    } finally {
      setSending(false)
    }
  }

  const canSend = !sending && (Boolean(draft.trim()) || attachments.length > 0)

  const submit = async (event?: FormEvent) => {
    event?.preventDefault()
    const text = draft.trim()
    if (!text && attachments.length === 0) return
    if (text === '/clear' && attachments.length === 0 && onClear) {
      setDraft('')
      onClear()
      return
    }
    await sendMessage(text, attachments)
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

  const allVisible = items.filter(isVisible)
  const hiddenCount = Math.max(0, allVisible.length - limit)
  const visible = hiddenCount > 0 ? allVisible.slice(hiddenCount) : allVisible

  return (
    <section
      className="chat"
      data-dragging={dragging || undefined}
      onDragEnter={onDragEnter}
      onDragOver={onDragOver}
      onDragLeave={onDragLeave}
      onDrop={onDrop}
    >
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
        onScroll={onScroll}
        style={ready ? undefined : { visibility: 'hidden' }}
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
                <button key={action.label} type="button" onClick={() => void sendMessage(action.prompt)}>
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
      {attachments.length > 0 && (
        <div className="composer-attachments" aria-label="첨부 이미지 미리보기">
          {attachments.map((att) => (
            <div key={att.id} className="composer-thumb">
              <img src={att.previewUrl} alt={att.name ?? '첨부 이미지'} />
              <button
                type="button"
                className="composer-thumb-remove"
                aria-label="첨부 이미지 삭제"
                title="첨부 이미지 삭제"
                onClick={() => removeAttachment(att.id)}
              >
                ×
              </button>
            </div>
          ))}
        </div>
      )}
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
          onPaste={onPaste}
          placeholder={running ? '진행 중에도 이어서 지시할 수 있어요' : (placeholder ?? '무엇을 할까요? (Ctrl+V로 이미지 첨부 가능)')}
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
            disabled={!canSend}
            hidden={running && !canSend}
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
