import { useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react'
import { getPushState, onPushOpen, type PushState } from '../../shared/platform/push'
import { postJson } from '../../shared/api/http'
import { usePolled } from '../../shared/api/usePolled'
import { Icon } from '../../shared/ui/icons'
import { useNarrowScreen } from '../../shared/platform/viewport'
import { showToast } from '../../shared/ui/toastStore'
import { AlertSettings } from './AlertSettings'
import { AssistantContent, UserContent } from '../a2ui/ChatA2ui'
import { answerText } from '../chat/decision'
import { ChatStoreProvider, useChatStore } from '../chat/store'
import { useChatSession } from '../chat/useChatSession'
import type { PeterView } from '../games/route'
import { useProjects } from '../projects/useProjects'
import { useChatVoice } from '../voice/ChatVoice'
import { elapsed } from '../widget/model'
import { clock, dayName, LINE_ICON, PETER_TITLE, type Ask, type Line, type Overview, type Report } from './model'
import './brief.css'
import { SuggestionCard, WakeCard } from './AssistantCards'
import { GoalPreview, GoalsPage } from './GoalsPage'

const POLL_MS = 10_000
const SLOW_MS = 60_000

interface Props {
  view: PeterView
  onView: (view: PeterView) => void
  /** 다른 화면(`#ledger` 등)을 연다. */
  onOpen: (href: string) => void
  onOpenSession: (id: string) => void
  /** 휴대폰은 제목 줄을 화면 틀이 그린다. */
  mobile?: boolean
}

const reason = (cause: unknown): string => (cause instanceof Error ? cause.message : String(cause))

/** Peter 탭: 답할 것, 하고 있는 일, 끝난 일, 오늘과 살펴본 것을 한 장으로 보고한다. */
export function PeterPage({ view, onView, onOpen, onOpenSession, mobile = false }: Props) {
  if (view === 'home') return <Home mobile={mobile} onView={onView} onOpen={onOpen} onOpenSession={onOpenSession} />
  return (
    <div className="pt" data-mobile={mobile || undefined}>
      <div className="pt-scroll m-scroll">
        <div className="pt-narrow">
          {!mobile && (
            <header className="pt-sub">
              <button type="button" className="pt-quiet" aria-label="Peter로 돌아가기" onClick={() => onView('home')}>
                <Icon name="back" size={18} />
              </button>
              <h1>{PETER_TITLE[view]}</h1>
            </header>
          )}
          {view === 'goals' ? <GoalsPage /> : view === 'reports' ? <Reports onGoals={() => onView('goals')} /> : <AlertSettings />}
        </div>
      </div>
    </div>
  )
}

function Home({ mobile, onView, onOpen, onOpenSession }: Required<Omit<Props, 'view'>>) {
  const { data, error, refresh } = usePolled<Overview>('/api/brief', { intervalMs: POLL_MS, errorLabel: '보고를 읽지 못했습니다' })
  /** 방금 답한 질문. 서버가 반영할 때까지 다시 보이지 않게 한다. */
  const [answered, setAnswered] = useState<string[]>([])

  const [device, setDevice] = useState<PushState>()
  const [talking, setTalking] = useState(false)
  const session = useProjects((state) => state.list.find((item) => item.project.is_default)?.project.coordinator)
  const top = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const check = () => {
      if (mobile && !document.hidden) void getPushState().then(setDevice).catch(() => setDevice(undefined))
    }
    check()
    document.addEventListener('visibilitychange', check)
    const unsubscribe = onPushOpen((url) => {
      if (url.endsWith('#peter')) {
        top.current?.scrollTo(0, 0)
        void refresh()
      }
    })
    return () => {
      document.removeEventListener('visibilitychange', check)
      unsubscribe()
    }
  }, [mobile, refresh])
  const answer = async (ask: Ask, option: string) => {
    const key = keyOf(ask)
    setAnswered((list) => [...list, key])
    try {
      await postJson(`/api/sessions/${ask.session}/messages`, { text: answerText(ask.question, option) })
      await refresh()
    } catch (cause) {
      showToast(`답을 보내지 못했습니다: ${reason(cause)}`, 'error')
    }
    setAnswered((list) => list.filter((other) => other !== key))
  }

  const asks = data?.asks.filter((ask) => !answered.includes(keyOf(ask))) ?? []
  const lines = (list: Line[]) => list.map((line, index) => <LineRow key={`${line.kind}:${index}`} line={line} onOpen={onOpen} />)

  return (
    <div className="pt" data-mobile={mobile || undefined}>
      <div ref={top} className="pt-scroll m-scroll">
        <div className="pt-wide">
          <header className="pt-head">
            <span>
              {data && [dayName(data.now), data.reported_at && !mobile && `${clock(data.reported_at)} 보고`, `${clock(data.now)} 새로 고침`].filter(Boolean).join(' · ')}
            </span>
            <button type="button" className="pt-quiet pt-goal-link" onClick={() => onView('goals')}>
              <Icon name="pin" size={16} /> 목표 관리
            </button>
            {!mobile && (
              <>
                <button type="button" className="pt-quiet" onClick={() => onView('reports')}>
                  <Icon name="history" size={17} /> 지난 보고
                </button>
                <button type="button" className="pt-quiet" onClick={() => onView('settings')}>
                  <Icon name="bell" size={17} /> 알림 설정
                </button>
              </>
            )}
          </header>
          {error && (
            <p className="pt-error" role="alert">
              {error}
            </p>
          )}
          {data && (
            <>
              <h1 className="pt-headline">{data.headline}</h1>
              {(device === 'off' || device === 'denied') && (
                <button className="pt-quiet" type="button" onClick={() => onView('settings')}>
                  <Icon name="bell" size={16} /> 이 기기의 푸시 알림이 꺼져 있어요 · 설정 보기
                </button>
              )}
              {data.wake && (
                <WakeCard key={data.wake.date} wake={data.wake} now={data.now} reported={data.reported_at} refresh={refresh} settings={() => onView('settings')} />
              )}
              {data.suggestion && (
                <SuggestionCard key={data.suggestion.id} item={data.suggestion} now={data.now} refresh={refresh}
                  onOpen={onOpen} onAccept={() => setTalking(true)} connected={!!session} />
              )}
              {data.goal && <GoalPreview goal={data.goal} onOpen={() => onView('goals')} />}
              <div className="pt-grid">
                <div>
                  {asks.length > 0 && (
                    <Section title="답해 주실 것">
                      {asks.map((ask) => (
                        <li key={keyOf(ask)} className="pt-ask">
                          <button type="button" className="pt-open" title="대화 열기" onClick={() => onOpenSession(ask.session)}>
                            <small>
                              <i className="pt-dot" data-tone="wait" />
                              {[ask.project_name, ask.title].filter(Boolean).join(' · ')}
                            </small>
                            <strong>{ask.question}</strong>
                          </button>
                          <div className="pt-options">
                            {ask.options.map((option, index) => (
                              <button key={option} type="button" className={index === 0 ? 'pt-first' : undefined} onClick={() => void answer(ask, option)}>
                                {option}
                              </button>
                            ))}
                          </div>
                        </li>
                      ))}
                    </Section>
                  )}
                  {(data.confirms?.length ?? 0) > 0 && <Section title="확인할 메일">{lines(data.confirms ?? [])}</Section>}
                  {data.running.length > 0 && (
                    <Section title="지금 하는 일">
                      {data.running.map((work) => (
                        <Row
                          key={work.session}
                          mark={<i className="pt-dot" data-tone="run" />}
                          title={work.title}
                          detail={[work.project_name, work.activity].filter(Boolean).join(' · ')}
                          side={work.at === null ? '' : elapsed(work.at, data.now).replace(/(분|시간)$/, '$1째')}
                          onClick={() => onOpenSession(work.session)}
                        />
                      ))}
                    </Section>
                  )}
                  {data.done.length > 0 && (
                    <Section title="끝난 일">
                      {data.done.map((work) => (
                        <Row
                          key={work.session}
                          mark={<Icon name="check" size={17} />}
                          title={work.title}
                          detail={work.project_name}
                          side={work.at === null ? '' : clock(work.at)}
                          onClick={() => onOpenSession(work.session)}
                        />
                      ))}
                    </Section>
                  )}
                  {asks.length + (data.confirms?.length ?? 0) + data.running.length + data.done.length === 0 && <p className="pt-none">맡긴 일이 모두 정리됐어요.</p>}
                </div>
                <aside>
                  <Section title="오늘">{data.today.length > 0 ? lines(data.today) : <li className="pt-none">남은 일정이 없어요.</li>}</Section>
                  {data.notes.length > 0 && <Section title="살펴본 것">{lines(data.notes)}</Section>}
                  {data.problems.map((problem) => (
                    <p key={problem} className="pt-none">
                      {problem}
                    </p>
                  ))}
                </aside>
              </div>
            </>
          )}
        </div>
      </div>
      <Composer talking={talking} setTalking={setTalking} />
    </div>
  )
}

function keyOf(ask: Ask): string {
  return `${ask.session}:${ask.question}`
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="pt-section">
      <h2>{title}</h2>
      <ul>{children}</ul>
    </section>
  )
}

function Row({ mark, title, detail, side, onClick }: { mark: ReactNode; title: string; detail: string; side?: string; onClick: () => void }) {
  return (
    <li>
      <button type="button" className="pt-row" onClick={onClick}>
        <span className="pt-mark">{mark}</span>
        <span className="pt-main">
          <span>{title}</span>
          {detail && <small>{detail}</small>}
        </span>
        {side && <time>{side}</time>}
      </button>
    </li>
  )
}

function LineRow({ line, onOpen }: { line: Line; onOpen: (href: string) => void }) {
  return <Row mark={<Icon name={LINE_ICON[line.kind]} size={18} />} title={line.title} detail={line.detail} onClick={() => onOpen(line.href)} />
}

/** Peter 탭에서 보낸 말임을 코디네이터에게 알리는 머리말. 화면에는 보이지 않는다. */
const FROM_PETER = '[Peter 탭] '

/** Peter가 이 자리에서 한 대화. 화면을 옮기지 않고 답을 여기에 보여 준다. */
function Talk({ sessionId, onClose }: { sessionId: string; onClose: () => void }) {
  useChatSession(sessionId, null, onClose)
  const items = useChatStore((state) => state.items)
  const running = useChatStore((state) => state.running)
  const loaded = useChatStore((state) => state.loaded)
  const scroller = useRef<HTMLDivElement>(null)
  const last = items.at(-1)
  useEffect(() => {
    const element = scroller.current
    if (element) element.scrollTop = element.scrollHeight
  }, [last, items.length, running, loaded])
  // 이번에 보낸 말부터 보인다. 지난 대화를 통째로 펼치지 않는다.
  const from = items.findLastIndex((item) => item.kind === 'user' && item.text.startsWith(FROM_PETER))
  const shown = from < 0 ? [] : items.slice(from)
  return (
    <section className="pt-talk" aria-label="Peter 대화">
      <button type="button" className="pt-talk-close" aria-label="대화 접기" title="접기" onClick={onClose}>
        <Icon name="close" size={16} />
      </button>
      <div className="pt-talk-body" ref={scroller}>
        {shown.map((item) =>
          item.kind === 'user' ? (
            <div key={item.key} className="pt-me">
              <UserContent text={item.text.slice(FROM_PETER.length)} />
            </div>
          ) : item.kind === 'assistant' ? (
            <div key={item.key} className="pt-ai">
              <AssistantContent text={item.text} itemKey={item.key} sessionId={sessionId} />
            </div>
          ) : item.kind === 'notice' && item.level === 'error' ? (
            <p key={item.key} className="pt-error">
              {item.text}
            </p>
          ) : null,
        )}
        {running && <p className="pt-busy">Peter가 알아보는 중…</p>}
      </div>
    </section>
  )
}

/** 기본 프로젝트의 Peter에게 시키고, 답을 이 화면 안에서 보여 준다. */
function Composer({ talking, setTalking }: { talking: boolean; setTalking: (value: boolean) => void }) {
  const home = useProjects((state) => state.list.find((item) => item.project.is_default)?.project)
  const session = home?.coordinator
  const voice = useChatVoice(home?.id ?? null, session ?? '', useNarrowScreen())
  const [text, setText] = useState('')
  const [sending, setSending] = useState(false)

  const send = async (event: FormEvent) => {
    event.preventDefault()
    const body = text.trim()
    if (!body || sending || !session) return
    setSending(true)
    try {
      await postJson(`/api/sessions/${session}/messages`, { text: FROM_PETER + body })
      setText('')
      setTalking(true)
    } catch (cause) {
      showToast(`보내지 못했습니다: ${reason(cause)}`, 'error')
    }
    setSending(false)
  }

  return (
    <>
    {talking && session && (
      <ChatStoreProvider sessionId={session}>
        <Talk sessionId={session} onClose={() => setTalking(false)} />
      </ChatStoreProvider>
    )}
    {voice.panel}
    <form className="pt-composer" onSubmit={(event) => void send(event)}>
      {voice.inline}
      <input hidden={voice.inline !== null} aria-label="Peter에게 시키기" placeholder="Peter에게 시키기" value={text} onChange={(event) => setText(event.target.value)} />
      {session && voice.mic}
      <button type="submit" aria-label="보내기" disabled={!text.trim() || sending || !session}>
        <Icon name="send" size={19} />
      </button>
    </form>
    </>
  )
}

function Reports({ onGoals }: { onGoals: () => void }) {
  const { data, error } = usePolled<Report[]>('/api/brief/reports', { intervalMs: SLOW_MS, errorLabel: '지난 보고를 읽지 못했습니다' })
  if (error) return <p className="pt-error">{error}</p>
  if (!data) return null
  if (data.length === 0) return <p className="pt-none">아직 남은 보고가 없어요. 아침 보고가 오면 여기에 모여요.</p>
  return data.map((report) => (
    <section key={report.date} className="pt-report">
      <h2>
        {dayName(report.date)} <small>{clock(report.at)}</small>
      </h2>
      <p>{report.headline}</p>
      {report.has_goal && (
        <button type="button" className="pt-quiet pt-goal-link" onClick={onGoals}>
          <Icon name="pin" size={15} /> 현재 목표 보기
        </button>
      )}
      {report.lines.length > 0 && (
        <ul>
          {report.lines.map((line, index) => (
            <li key={index}>{line}</li>
          ))}
        </ul>
      )}
    </section>
  ))
}
