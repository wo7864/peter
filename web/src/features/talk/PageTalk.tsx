import { useCallback, useEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent as ReactPointerEvent } from 'react'
import { postJson, putJson } from '../../shared/api/http'
import { usePolled } from '../../shared/api/usePolled'
import { useNarrowScreen } from '../../shared/platform/viewport'
import { BottomSheet } from '../../shared/ui/BottomSheet'
import { Icon } from '../../shared/ui/icons'
import { AssistantContent, UserContent } from '../a2ui/ChatA2ui'
import type { ChatItem } from '../chat/model'
import { ChatStoreProvider, useChatStore } from '../chat/store'
import { useChatSession } from '../chat/useChatSession'
import '../ledger/talk.css'

/** 한 화면에 딸린 대화(토큰 상담·구직 대화)마다 다른 것. 컴포넌트 밖에 상수로 둔다. */
export interface TalkKind {
  /** `/api/<api>/talk`, `/api/<api>/model`을 쓴다. */
  api: string
  /** 마지막 대화를 기억하는 localStorage 열쇠. 너비는 `<열쇠>.width`에 둔다. */
  storageKey: string
  title: string
  intro: string
  suggestions: string[]
  placeholder: string
  /** 도구가 도는 동안 보일 말. */
  busy: Record<string, string>
  auto: { label: string; note: string }
  privacy: string
  /** 메시지 앞에 붙은 화면 줄을 떼고 고른 것의 이름을 찾는다. */
  split: (text: string) => { text: string; picked: string | null }
}

interface Models {
  choice: string
  options: { id: string; label: string }[]
}

/** 어느 회사로 질문이 가는지. */
function companyOf(model: string): string {
  if (model === 'auto' || model.startsWith('gemini')) return 'Google'
  return model.startsWith('claude') ? 'Anthropic' : 'OpenAI'
}

const WIDTH_DEFAULT = 430
const WIDTH_MIN = 340
const WIDTH_MAX = 760
/** 숫자 쪽에 남겨 둘 최소 너비. */
const PAGE_MIN = 360

function storedWidth(key: string): number {
  const value = Number(localStorage.getItem(key))
  return Number.isFinite(value) && value >= WIDTH_MIN ? Math.min(value, WIDTH_MAX) : WIDTH_DEFAULT
}

/** 대화 칸 너비. 왼쪽 가장자리를 끌어 바꾸고 localStorage에 남긴다. */
function useTalkWidth(key: string) {
  const [width, setWidth] = useState(() => storedWidth(key))
  const clamp = useCallback((value: number, parent: number) => {
    const max = Math.max(WIDTH_MIN, Math.min(WIDTH_MAX, parent - PAGE_MIN))
    return Math.round(Math.min(max, Math.max(WIDTH_MIN, value)))
  }, [])
  const save = (value: number) => localStorage.setItem(key, String(value))
  const startDrag = (event: ReactPointerEvent<HTMLDivElement>) => {
    const panel = event.currentTarget.parentElement
    const parent = panel?.parentElement?.clientWidth ?? 0
    if (!panel) return
    event.preventDefault()
    const startX = event.clientX
    const startW = panel.getBoundingClientRect().width
    const handle = event.currentTarget
    handle.setPointerCapture(event.pointerId)
    document.body.classList.add('lt-resizing')
    let last = startW
    const move = (e: PointerEvent) => {
      last = clamp(startW + startX - e.clientX, parent)
      setWidth(last)
    }
    const end = () => {
      handle.removeEventListener('pointermove', move)
      handle.removeEventListener('pointerup', end)
      handle.removeEventListener('pointercancel', end)
      document.body.classList.remove('lt-resizing')
      save(last)
    }
    handle.addEventListener('pointermove', move)
    handle.addEventListener('pointerup', end)
    handle.addEventListener('pointercancel', end)
  }
  const onKey = (event: KeyboardEvent<HTMLDivElement>) => {
    const step = event.shiftKey ? 48 : 16
    const delta = event.key === 'ArrowLeft' ? step : event.key === 'ArrowRight' ? -step : 0
    if (!delta) return
    event.preventDefault()
    const parent = event.currentTarget.parentElement?.parentElement?.clientWidth ?? 0
    const next = clamp(width + delta, parent)
    setWidth(next)
    save(next)
  }
  const reset = () => {
    setWidth(WIDTH_DEFAULT)
    localStorage.removeItem(key)
  }
  return { width, startDrag, onKey, reset }
}

const LIMIT = /limit|quota|한도|exhausted/i

interface Props {
  kind: TalkKind
  /** 화면에서 고른 것의 이름. 입력칸에 붙는다. */
  picked: string | null
  /** 보고 있는 화면과 고른 것을 메시지 앞에 붙인다. */
  wrap: (text: string) => string
  onUnpick: () => void
  /** 화면의 "물어보기"가 시킨 말. 열리자마자 보낸다. */
  request: string | null
  onRequestSent: () => void
  onClose: () => void
}

/** 화면 하나에 딸린 대화. PC에서는 화면 오른쪽 칸, 휴대폰에서는 전체 화면이다. */
export function PageTalk({ kind, picked, wrap, onUnpick, request, onRequestSent, onClose }: Props) {
  const [sessionId, setSessionId] = useState<string | null>(() => localStorage.getItem(kind.storageKey))
  const [error, setError] = useState<string | null>(null)
  const [sending, setSending] = useState(false)
  const resize = useTalkWidth(`${kind.storageKey}.width`)
  const narrowPanel = useNarrowScreen()

  const forget = useCallback(() => {
    localStorage.removeItem(kind.storageKey)
    setSessionId(null)
  }, [kind])

  /** 열린 대화가 없으면 새로 만들어 보낸다. 빈 대화를 남기지 않으려고 첫 메시지까지 미룬다. */
  const send = useCallback(
    async (text: string) => {
      setSending(true)
      setError(null)
      const body = { text: wrap(text) }
      const open = async () => {
        const talk = await postJson<{ session_id: string }>(`/api/${kind.api}/talk`)
        if (!talk) throw new Error('대화를 열지 못했습니다')
        localStorage.setItem(kind.storageKey, talk.session_id)
        setSessionId(talk.session_id)
        return talk.session_id
      }
      try {
        const id = sessionId ?? (await open())
        try {
          await postJson(`/api/sessions/${id}/messages`, body)
        } catch (cause) {
          // 저장된 대화가 지워졌으면 새로 연다.
          if (!(cause instanceof Error && 'status' in cause && cause.status === 404)) throw cause
          await postJson(`/api/sessions/${await open()}/messages`, body)
        }
        onUnpick()
        return true
      } catch (cause) {
        setError(`보내지 못했습니다: ${cause instanceof Error ? cause.message : String(cause)}`)
        return false
      } finally {
        setSending(false)
      }
    },
    [kind, sessionId, wrap, onUnpick],
  )

  const asked = useRef<string | null>(null)
  useEffect(() => {
    if (!request || asked.current === request) return
    asked.current = request
    onRequestSent()
    void send(request).finally(() => {
      asked.current = null
    })
  }, [request, onRequestSent, send])

  return (
    <aside className="lt" aria-label={kind.title} style={{ '--lt-w': `${resize.width}px` } as CSSProperties}>
      {!narrowPanel && (
        <div
          className="lt-grip"
          role="separator"
          aria-orientation="vertical"
          aria-label="대화 칸 너비 조절"
          aria-valuenow={resize.width}
          aria-valuemin={WIDTH_MIN}
          aria-valuemax={WIDTH_MAX}
          tabIndex={0}
          title="끌어서 너비 조절 (두 번 누르면 원래대로)"
          onPointerDown={resize.startDrag}
          onKeyDown={resize.onKey}
          onDoubleClick={resize.reset}
        />
      )}
      <div className="lt-head">
        <b>{kind.title}</b>
        <button type="button" aria-label="새 대화" title="새 대화" disabled={!sessionId} onClick={forget}>
          <Icon name="compose" size={17} />
        </button>
        <button type="button" aria-label="닫기" title="닫기" onClick={onClose}>
          <Icon name="close" size={18} />
        </button>
      </div>
      {sessionId ? (
        <ChatStoreProvider sessionId={sessionId}>
          <Talk key={sessionId} kind={kind} sessionId={sessionId} send={send} sending={sending} error={error} picked={picked} onUnpick={onUnpick} onLost={forget} />
        </ChatStoreProvider>
      ) : (
        <>
          <div className="lt-body">
            <div className="lt-empty">
              <p>{kind.intro}</p>
              {kind.suggestions.map((text) => (
                <button key={text} type="button" disabled={sending} onClick={() => void send(text)}>
                  {text}
                </button>
              ))}
            </div>
          </div>
          <Composer kind={kind} send={send} sending={sending} error={error} picked={picked} onUnpick={onUnpick} />
        </>
      )}
    </aside>
  )
}

function Talk({ sessionId, onLost, ...composer }: { sessionId: string; onLost: () => void } & ComposerProps) {
  const { cancel } = useChatSession(sessionId, null, onLost)
  const items = useChatStore((state) => state.items)
  const running = useChatStore((state) => state.running)
  const loaded = useChatStore((state) => state.loaded)
  const scroller = useRef<HTMLDivElement>(null)
  const [picking, setPicking] = useState(false)

  // 맨 아래를 보고 있을 때만 따라 내려간다. 내가 보낸 말은 늘 보여 준다.
  const stick = useRef(true)
  const scrolled = useRef(0)
  const last = items.at(-1)
  useEffect(() => {
    if (last?.kind === 'user') stick.current = true
    const element = scroller.current
    if (element && stick.current) element.scrollTop = element.scrollHeight
  }, [last, items.length, running])
  // 카드는 늦게 채워지며 키가 커지므로 크기가 바뀔 때도 따라 내려간다.
  const content = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!content.current) return
    const observer = new ResizeObserver(() => {
      const element = scroller.current
      if (element && stick.current) element.scrollTop = element.scrollHeight
    })
    observer.observe(content.current)
    return () => observer.disconnect()
  }, [])

  return (
    <>
      <div
        className="lt-body"
        ref={scroller}
        onScroll={(event) => {
          const { scrollTop, scrollHeight, clientHeight } = event.currentTarget
          // 카드가 커져서 아래가 늘어난 것은 사용자가 올린 것이 아니다.
          if (scrollHeight - scrollTop - clientHeight < 48) stick.current = true
          else if (scrollTop < scrolled.current) stick.current = false
          scrolled.current = scrollTop
        }}
      >
        <div className="lt-items" ref={content} style={loaded ? undefined : { visibility: 'hidden' }}>
          {items.map((item) => (
            <Item key={item.key} kind={composer.kind} item={item} sessionId={sessionId} onPickModel={() => setPicking(true)} />
          ))}
          {running && <p className="lt-busy">{busyText(composer.kind, last)}</p>}
        </div>
      </div>
      <Composer {...composer} running={running} onStop={() => void cancel()} picking={picking} onPicking={setPicking} />
    </>
  )
}

function busyText(kind: TalkKind, last: ChatItem | undefined): string {
  if (last?.kind !== 'tool' || last.status === 'done' || last.status === 'error') return '생각하는 중…'
  return kind.busy[last.name] ?? '생각하는 중…'
}

function Item({ kind, item, sessionId, onPickModel }: { kind: TalkKind; item: ChatItem; sessionId: string; onPickModel: () => void }) {
  switch (item.kind) {
    case 'user': {
      const { text, picked } = kind.split(item.text)
      return (
        <div className="lt-me">
          {picked && <span className="lt-about">{picked}</span>}
          <UserContent text={text} />
        </div>
      )
    }
    case 'assistant':
      return (
        <div className="lt-ai">
          <AssistantContent text={item.text} itemKey={item.key} sessionId={sessionId} />
        </div>
      )
    case 'notice':
      return item.level === 'error' ? (
        <div className="lt-error" role="alert">
          <p>{LIMIT.test(item.text) ? '이 모델의 사용 한도에 걸렸어요. 다른 모델로 바꾸면 이어서 할 수 있어요.' : item.text}</p>
          <button type="button" onClick={onPickModel}>
            모델 바꾸기
          </button>
        </div>
      ) : (
        <p className="lt-busy">{item.text}</p>
      )
    default:
      return null
  }
}

interface ComposerProps {
  kind: TalkKind
  send: (text: string) => Promise<boolean>
  sending: boolean
  error: string | null
  picked: string | null
  onUnpick: () => void
}

function Composer({
  kind,
  send,
  sending,
  error,
  picked,
  onUnpick,
  running = false,
  onStop,
  picking,
  onPicking,
}: ComposerProps & { running?: boolean; onStop?: () => void; picking?: boolean; onPicking?: (open: boolean) => void }) {
  const [draft, setDraft] = useState('')
  const input = useRef<HTMLTextAreaElement>(null)

  useEffect(() => {
    const element = input.current
    if (!element) return
    element.style.height = 'auto'
    element.style.height = `${element.scrollHeight}px`
  }, [draft])

  const submit = () => {
    const text = draft.trim()
    if (!text || sending) return
    setDraft('')
    void send(text).then((sent) => {
      if (!sent) setDraft((now) => now || text)
    })
  }
  const onKey = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.key === 'Enter' && !event.shiftKey && !event.nativeEvent.isComposing) {
      event.preventDefault()
      submit()
    }
  }

  return (
    <div className="lt-foot">
      {error && <p className="lt-failed">{error}</p>}
      <div className="lt-compose">
        {picked && (
          <div className="lt-picked">
            <span>{picked}</span>
            <button type="button" aria-label="고른 것 빼기" onClick={onUnpick}>
              <Icon name="close" size={14} />
            </button>
          </div>
        )}
        <textarea ref={input} rows={1} value={draft} placeholder={kind.placeholder} aria-label="메시지" onChange={(event) => setDraft(event.target.value)} onKeyDown={onKey} />
        <div className="lt-row">
          <ModelPicker kind={kind} open={picking} onOpen={onPicking} />
          {running && !draft.trim() ? (
            <button type="button" className="lt-send" aria-label="멈추기" onClick={onStop}>
              <Icon name="stop" size={13} />
            </button>
          ) : (
            <button type="button" className={draft.trim() ? 'lt-send ready' : 'lt-send'} aria-label="보내기" disabled={!draft.trim() || sending} onClick={submit}>
              <Icon name="send" size={17} />
            </button>
          )}
        </div>
      </div>
    </div>
  )
}

function ModelPicker({ kind, open, onOpen }: { kind: TalkKind; open?: boolean; onOpen?: (open: boolean) => void }) {
  const models = usePolled<Models>(`/api/${kind.api}/model`, { intervalMs: 60_000 })
  const narrow = useNarrowScreen()
  const [own, setOwn] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const root = useRef<HTMLDivElement>(null)
  const shown = open ?? own
  const setShown = onOpen ?? setOwn

  useEffect(() => {
    if (!shown || narrow) return
    const onDown = (event: PointerEvent) => {
      if (!root.current?.contains(event.target as Node)) setShown(false)
    }
    const onKey = (event: globalThis.KeyboardEvent) => {
      if (event.key === 'Escape') setShown(false)
    }
    window.addEventListener('pointerdown', onDown)
    window.addEventListener('keydown', onKey)
    return () => {
      window.removeEventListener('pointerdown', onDown)
      window.removeEventListener('keydown', onKey)
    }
  }, [shown, narrow, setShown])

  if (!models.data) return <span />
  const { choice, options } = models.data
  const auto = { id: 'auto', label: kind.auto.label }
  const list = [auto, ...options]
  const current = list.find((option) => option.id === choice) ?? auto
  const pick = async (id: string) => {
    setError(null)
    try {
      const next = await putJson<Models>(`/api/${kind.api}/model`, { choice: id })
      models.setData(() => next)
      setShown(false)
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause))
    }
  }
  const body = (
    <div className="lt-models">
      {list.map((option) => (
        <button key={option.id} type="button" aria-pressed={option.id === current.id} onClick={() => void pick(option.id)}>
          <span>
            <b>{option.label}</b>
            <i>{option.id === 'auto' ? kind.auto.note : `${companyOf(option.id)}${companyOf(option.id) === 'Anthropic' ? '으로' : '로'} 보냄`}</i>
          </span>
          {option.id === current.id && <Icon name="check" size={16} />}
        </button>
      ))}
      {error && <p className="lt-failed">{error}</p>}
      <p>{kind.privacy}</p>
    </div>
  )
  return (
    <div className="lt-picker" ref={root}>
      <button type="button" className="lt-model" aria-haspopup="dialog" aria-expanded={shown} onClick={() => setShown(!shown)}>
        {current.label}
        <Icon name="caret" size={14} />
      </button>
      {shown &&
        (narrow ? (
          <BottomSheet title="모델" onClose={() => setShown(false)}>
            {body}
          </BottomSheet>
        ) : (
          <div className="lt-pop" role="dialog" aria-label="모델">
            {body}
          </div>
        ))}
    </div>
  )
}
