import { useCallback, useEffect, useRef, useState, type KeyboardEvent, type CSSProperties } from 'react'
import { getJson, postJson, putJson } from '../../shared/api/http'
import type { Polled } from '../../shared/api/usePolled'
import type { GameInfo } from '../../shared/types/GameInfo'
import type { GameStatus } from '../../shared/types/GameStatus'
import type { GameStrategy } from '../../shared/types/GameStrategy'
import type { GameTalk } from '../../shared/types/GameTalk'
import type { ScheduleInfo } from '../../shared/types/ScheduleInfo'
import { useLeave } from '../../shared/ui/motion'
import { SideGrip } from '../../shared/ui/SideGrip'
import { useSideWidth } from '../../shared/ui/sideWidth'
import { DRAWER_WIDTH } from './drawer'
import { Markdown } from '../chat/MarkdownView'
import type { ChatItem } from '../chat/model'
import { ChatStoreProvider, useChatStore } from '../chat/store'
import { useChatSession } from '../chat/useChatSession'
import { diffDirection, splitAnswer, TALK_PROMPT_HEAD } from './direction'
import { Icon } from './icons'

const storageKey = (game: string) => `peter.gameTalk.${game}`
const num = (value: number) => Math.round(value).toLocaleString('ko-KR')

/** 감독관과 대화하는 서랍. 방향 변경안을 확정하고, 원하면 지금 판을 버리고 새로 시작한다. */
export function SupervisorTalk({
  game,
  schedule,
  strategy,
  onRestarted,
  onClose,
}: {
  game: GameInfo
  /** 플레이 예약. 없으면 새 판 시작을 보이지 않는다. */
  schedule: ScheduleInfo | null
  strategy: Polled<GameStrategy>
  onRestarted: () => void
  onClose: () => void
}) {
  const [sessionId, setSessionId] = useState<string | null>(() => localStorage.getItem(storageKey(game.id)))
  const [error, setError] = useState<string | null>(null)
  const starting = useRef(false)

  /** 새 대화 세션을 연다. 열린 대화가 없으면 서랍을 열 때 한 번 부른다. */
  const start = useCallback(() => {
    if (starting.current) return
    starting.current = true
    postJson<GameTalk>(`/api/games/${encodeURIComponent(game.id)}/talk`)
      .then(
        (talk) => {
          setError(null)
          if (talk) {
            localStorage.setItem(storageKey(game.id), talk.session_id)
            setSessionId(talk.session_id)
          }
        },
        (cause: unknown) =>
          setError(`대화를 시작할 수 없습니다: ${cause instanceof Error ? cause.message : String(cause)}`),
      )
      .finally(() => {
        starting.current = false
      })
  }, [game.id])

  useEffect(() => {
    if (!sessionId) start()
  }, [sessionId, start])

  const lost = useCallback(() => {
    localStorage.removeItem(storageKey(game.id))
    setSessionId(null)
  }, [game.id])

  const drawer = useRef<HTMLElement>(null)
  useLeave(drawer, 'drawer')
  const resize = useSideWidth(DRAWER_WIDTH, { initial: 420 })

  return (
    <aside ref={drawer} className="game-drawer gt" aria-label="감독관과 대화" style={{ '--drawer-w': `${resize.width}px` } as CSSProperties}>
      <SideGrip side={resize} label="감독관과 대화" />
      <div className="game-drawer-head">
        <div className="gt-title">
          <b>감독관과 대화</b>
          <span>플레이 중에도 방향을 의논할 수 있어요</span>
        </div>
        <button type="button" className="gz-btn ghost icon" aria-label="새 대화" title="새 대화" onClick={start}>
          <Icon name="plus" />
        </button>
        <button type="button" className="gz-btn ghost icon" aria-label="닫기" onClick={onClose}>
          <Icon name="x" />
        </button>
      </div>
      {error && <p className="gz-error gt-pad">{error}</p>}
      {sessionId ? (
        <ChatStoreProvider sessionId={sessionId}>
          <TalkBody
            key={sessionId}
            gameId={game.id}
            sessionId={sessionId}
            schedule={schedule}
            strategy={strategy}
            onLost={lost}
            onRestarted={onRestarted}
          />
        </ChatStoreProvider>
      ) : (
        !error && <p className="gz-empty gt-pad">대화를 여는 중…</p>
      )}
    </aside>
  )
}

function TalkBody({
  gameId,
  sessionId,
  schedule,
  strategy,
  onLost,
  onRestarted,
}: {
  gameId: string
  sessionId: string
  schedule: ScheduleInfo | null
  strategy: Polled<GameStrategy>
  onLost: () => void
  onRestarted: () => void
}) {
  const { send } = useChatSession(sessionId, null, onLost)
  const items = useChatStore((state) => state.items)
  const running = useChatStore((state) => state.running)
  const [draft, setDraft] = useState('')
  const [confirming, setConfirming] = useState(false)
  const [notice, setNotice] = useState<string | null>(null)
  const input = useRef<HTMLTextAreaElement>(null)
  const scroller = useRef<HTMLDivElement>(null)

  const visible = items.filter(
    (item) => !(item.kind === 'user' && item.text.startsWith(TALK_PROMPT_HEAD)) && item.kind !== 'thinking' && item.kind !== 'checkpoint',
  )

  const last = items.at(-1)
  useEffect(() => {
    const el = scroller.current
    if (el) el.scrollTop = el.scrollHeight
  }, [visible.length, last])

  const submit = () => {
    const text = draft.trim()
    if (!text) return
    setDraft('')
    void send(text).catch((cause: unknown) => setNotice(`보내지 못했습니다: ${String(cause)}`))
  }
  const onKey = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.key === 'Enter' && !event.shiftKey && !event.nativeEvent.isComposing) {
      event.preventDefault()
      submit()
    }
  }

  const confirm = async (text: string) => {
    const saved = await putJson<GameStrategy>(`/api/games/${encodeURIComponent(gameId)}/strategy`, { text })
    strategy.setData(() => saved)
  }

  const restart = async () => {
    if (!schedule) return
    await postJson(`/api/games/${encodeURIComponent(gameId)}/restart`, { schedule_id: schedule.id })
    setConfirming(false)
    setNotice('지금 판을 버리고 새 판을 시작했어요.')
    onRestarted()
  }

  const current = strategy.data?.text ?? ''

  return (
    <>
      <div className="gt-body" ref={scroller}>
        {visible.map((item) => (
          <TalkItem
            key={item.key}
            item={item}
            current={current}
            onConfirm={confirm}
            onMore={() => input.current?.focus()}
          />
        ))}
        {running && <p className="gt-typing">생각하는 중…</p>}
      </div>
      <div className="gt-foot">
        {notice && <p className="gt-notice">{notice}</p>}
        {schedule && (
          <div className="gt-next">
            <span>{schedule.running ? '플레이 진행 중 · 새 방향은 다음 판부터' : '새 방향은 다음 실행부터'}</span>
            <button type="button" className="gz-btn" onClick={() => setConfirming(true)}>
              <Icon name="refresh" />
              새 판 시작
            </button>
          </div>
        )}
        <div className="gt-compose">
          <textarea
            ref={input}
            rows={1}
            value={draft}
            placeholder="감독관에게 말하기…"
            onChange={(event) => setDraft(event.target.value)}
            onKeyDown={onKey}
          />
          <button type="button" className="gt-send" aria-label="보내기" disabled={!draft.trim()} onClick={submit}>
            <Icon name="send" />
          </button>
        </div>
      </div>
      {confirming && schedule && (
        <RestartSheet gameId={gameId} running={schedule.running} onRestart={restart} onCancel={() => setConfirming(false)} />
      )}
    </>
  )
}

function TalkItem({
  item,
  current,
  onConfirm,
  onMore,
}: {
  item: ChatItem
  current: string
  onConfirm: (text: string) => Promise<void>
  onMore: () => void
}) {
  switch (item.kind) {
    case 'user':
      return <div className="gt-me">{item.text}</div>
    case 'assistant':
      return (
        <div className="gt-ai">
          {splitAnswer(item.text).map((part, index) =>
            part.kind === 'text' ? (
              <Markdown key={index} text={part.text} />
            ) : (
              <Proposal key={index} text={part.text} current={current} onConfirm={onConfirm} onMore={onMore} />
            ),
          )}
        </div>
      )
    case 'tool':
      return <div className="gt-tool">{item.name}</div>
    case 'notice':
      return <p className={item.level === 'error' ? 'gz-error' : 'gt-tool'}>{item.text}</p>
    default:
      return null
  }
}

function Proposal({
  text,
  current,
  onConfirm,
  onMore,
}: {
  text: string
  current: string
  onConfirm: (text: string) => Promise<void>
  onMore: () => void
}) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const applied = current.trim() === text.trim()
  const lines = applied ? diffDirection('', text) : diffDirection(current, text)
  const run = async () => {
    setBusy(true)
    setError(null)
    try {
      await onConfirm(text)
    } catch (cause) {
      setError(`저장하지 못했습니다: ${cause instanceof Error ? cause.message : String(cause)}`)
    } finally {
      setBusy(false)
    }
  }
  return (
    <div className="gt-prop">
      <h4>방향 변경안</h4>
      <div className="gt-diff">
        {lines.map((line, index) => (
          <div key={index} data-sign={applied ? ' ' : line.sign}>
            <span>{applied ? '' : line.sign === ' ' ? '' : line.sign === '+' ? '+' : '−'}</span>
            <span>{line.text}</span>
          </div>
        ))}
      </div>
      {error && <p className="gz-error">{error}</p>}
      {applied ? (
        <p className="gt-ok">
          <Icon name="check" />
          확정함 · 지금 방향에 반영됨
        </p>
      ) : (
        <div className="gt-prop-acts">
          <button type="button" className="gz-btn primary" disabled={busy} onClick={() => void run()}>
            {busy ? '저장하는 중…' : '이 방향으로 확정'}
          </button>
          <button type="button" className="gz-btn ghost" onClick={onMore}>
            더 얘기하기
          </button>
        </div>
      )}
    </div>
  )
}

function RestartSheet({
  gameId,
  running,
  onRestart,
  onCancel,
}: {
  gameId: string
  running: boolean
  onRestart: () => Promise<void>
  onCancel: () => void
}) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  // 무엇이 사라지는지 보여 주려고 열 때 한 번 화면을 읽는다.
  const [status, setStatus] = useState<GameStatus | null>(null)
  useEffect(() => {
    let cancelled = false
    getJson<GameStatus>(`/api/games/${encodeURIComponent(gameId)}/status`).then(
      (read) => {
        if (!cancelled) setStatus(read)
      },
      () => {},
    )
    return () => {
      cancelled = true
    }
  }, [gameId])
  const go = async () => {
    setBusy(true)
    setError(null)
    try {
      await onRestart()
    } catch (cause) {
      setError(`시작하지 못했습니다: ${cause instanceof Error ? cause.message : String(cause)}`)
      setBusy(false)
    }
  }
  const lose = [
    status?.level != null ? `Lv ${num(status.level)}` : null,
    status?.money != null ? `골드 ${num(status.money)}G` : null,
  ].filter(Boolean)
  return (
    <div className="gt-sheet-wrap">
      <div className="gt-scrim" onClick={busy ? undefined : onCancel} />
      <div className="gt-sheet" role="dialog" aria-label="지금 판 버리고 새로 시작">
        <h3>지금 판을 버리고 새로 시작할까요?</h3>
        <p>바뀐 방향으로 바로 다시 해요.</p>
        <ol className="gt-steps">
          {running && <li>진행 중인 플레이를 멈춘다</li>}
          <li>타이틀로 가서 지금 판을 끝낸다(다시 하기)</li>
          <li>지금 방향으로 새 판을 시작한다</li>
        </ol>
        <div className="gt-lose">
          <Icon name="alert" />
          <span>지금 판의 {lose.length > 0 ? `${lose.join('과 ')}, ` : '레벨·골드와 '}이 판에서 새로 얻은 장비가 사라져요.</span>
        </div>
        {error && <p className="gz-error">{error}</p>}
        <div className="gt-sheet-btns">
          <button type="button" className="gz-btn danger" disabled={busy} onClick={() => void go()}>
            {busy ? '시작하는 중…' : '버리고 새 판 시작'}
          </button>
          <button type="button" className="gz-btn ghost" disabled={busy} onClick={onCancel}>
            그대로 두기
          </button>
        </div>
      </div>
    </div>
  )
}
