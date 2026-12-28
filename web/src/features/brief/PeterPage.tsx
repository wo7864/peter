import { Fragment, useEffect, useLayoutEffect, useRef, useState, type ReactNode, type RefObject } from 'react'
import { getJson, postJson } from '../../shared/api/http'
import { getPushState, onPushOpen, type PushState } from '../../shared/platform/push'
import { usePolled } from '../../shared/api/usePolled'
import { Icon } from '../../shared/ui/icons'
import { PeterComposer } from './PeterComposer'
import { showToast } from '../../shared/ui/toastStore'
import { AlertSettings } from './AlertSettings'
import { ChatItemView } from '../chat/ChatItemView'
import { answerText } from '../chat/decision'
import type { ChatItem } from '../chat/model'
import { ChatStoreProvider, useChatStore } from '../chat/store'
import { useChatSession } from '../chat/useChatSession'
import type { PeterView } from '../games/route'
import { ProjectIcon } from '../projects/ProjectIcon'
import { useProjects } from '../projects/useProjects'
import { usePeterScroll, visible } from './usePeterScroll'
import { groupTurns, isOld, readLastSeen, summaryOf, turnDate, writeSeen, type Turn } from './oldTalk'
import { findSession, type LocatedSession } from '../workspace/openSession'
import { TeamStatus } from './TeamStatus'
import { ReportStatus } from './ReportStatus'
import { clock, dayName, LINE_ICON, PETER_TITLE, type Ask, type Line, type Overview, type Report } from './model'
import '../chat/chat.css'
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
  onOpenSession: (session: LocatedSession) => void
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

type HomeProps = Required<Omit<Props, 'view'>>

function Home(props: HomeProps) {
  const connection = useChief()
  return (
    <ChatStoreProvider sessionId={connection.chief?.session ?? ''}>
      <HomeContent {...props} {...connection} />
    </ChatStoreProvider>
  )
}

function HomeContent({ mobile, onView, onOpen, onOpenSession: open, chief, failed, retry }: HomeProps & ReturnType<typeof useChief>) {
  const { data, error, refresh } = usePolled<Overview>('/api/brief', { intervalMs: POLL_MS, errorLabel: '보고를 읽지 못했습니다' })
  const { scroller, content, navigation, report, latest, atTop, atEnd, unseen, showJumps } = usePeterScroll(mobile)
  // 대화가 사라졌거나 다른 화면으로 옮겼으면 현재 화면을 유지한다.
  const pending = useRef(0)
  useEffect(() => () => { pending.current++ }, [])
  const onOpenSession = async (id: string) => {
    const request = ++pending.current
    const hash = window.location.hash
    const session = await findSession(id)
    if (session && request === pending.current && hash === window.location.hash) open(session)
  }
  const [device, setDevice] = useState<PushState>()
  useEffect(() => {
    const check = () => {
      if (mobile && !document.hidden) void getPushState().then(setDevice).catch(() => setDevice(undefined))
    }
    check()
    const resume = () => {
      if (document.hidden) return
      check()
      void refresh()
    }
    document.addEventListener('visibilitychange', resume)
    window.addEventListener('online', resume)
    const unsubscribe = onPushOpen((url) => {
      if (url.endsWith('#peter')) {
        report()
        void refresh()
      }
    })
    return () => {
      document.removeEventListener('visibilitychange', resume)
      window.removeEventListener('online', resume)
      unsubscribe()
    }
  }, [mobile, refresh, report])

  // Peter 대화 자신의 질문과 진행은 아래 대화에 보이므로 보고에서 뺀다.
  const mine = (session: string) => session === chief?.session
  const asks = data?.asks.filter((ask) => !mine(ask.session)) ?? []
  const teamSection = data && (
    <TeamStatus running={data.running.filter(work => !mine(work.session))} done={data.done} now={data.now} onOpenSession={onOpenSession} />
  )
  const lines = (list: Line[]) => list.map((line, index) => <LineRow key={`${line.kind}:${index}`} line={line} onOpen={onOpen} />)
  const aside = data && (
    <>
      <Section title="오늘">
        {data.today.length > 0 ? (
          lines(data.today)
        ) : (
          <>
            <li className="pt-none">남은 일정이 없어요.</li>
            {data.next && <LineRow line={data.next} onOpen={onOpen} />}
          </>
        )}
      </Section>
      {!mobile && teamSection}
      {data.notes.length > 0 && <Section title="살펴본 것">{lines(data.notes)}</Section>}
      {data.problems.map((problem) => (
        <p key={problem} className="pt-none">
          {problem}
        </p>
      ))}
    </>
  )

  // 스크롤바가 차지하는 폭만큼 입력창을 같이 줄여, 입력창이 대화 열과 같은 너비를 유지하게 한다.
  useEffect(() => {
    const el = scroller.current
    const root = el?.parentElement
    if (!el || !root) return
    const sync = () => root.style.setProperty('--pt-sb', `${el.offsetWidth - el.clientWidth}px`)
    sync()
    const observer = new ResizeObserver(sync)
    observer.observe(el)
    return () => observer.disconnect()
  }, [])

  return (
    <div className="pt" data-mobile={mobile || undefined}>
      <div className="pt-scroll m-scroll" ref={scroller}>
        <div className="pt-wide" ref={content}>
          <header className="pt-head">
            <span className="pt-dates">
              {data && (
                <>
                  <span>{dayName(data.now)}</span>
                  {data.reported_at && !mobile && <span>{clock(data.reported_at)} 보고</span>}
                  <span>{clock(data.now)} 기준</span>
                </>
              )}
            </span>
            <button type="button" className="pt-quiet pt-goal-link" onClick={() => onView('goals')}>
              <Icon name="pin" size={16} /> 목표 관리
            </button>
            {!mobile && (
              <>
                <button type="button" className="pt-icon" aria-label="지난 보고" title="지난 보고" onClick={() => onView('reports')}>
                  <Icon name="history" size={18} />
                </button>
                <button type="button" className="pt-icon" aria-label="알림 설정" title="알림 설정" onClick={() => onView('settings')}>
                  <Icon name="bell" size={18} />
                </button>
              </>
            )}
          </header>
          <ReportStatus label="오늘 보고" error={error} cached={!!data} refresh={refresh} quiet />
          <div className="pt-grid">
            <div className="pt-flow">
              {!data && !error && (
                <div className="pt-pin">
                  <h1 className="pt-headline pt-loading" role="status">오늘 보고 불러오는 중…</h1>
                </div>
              )}
              {data && (
                <>
                  <div className="pt-pin">
                  <h1 className="pt-headline">{data.headline}</h1>
                  {(device === 'off' || device === 'denied') && (
                    <button className="pt-quiet" type="button" onClick={() => onView('settings')}>
                      <Icon name="bell" size={16} /> 이 기기의 푸시 알림이 꺼져 있어요 · 설정 보기
                    </button>
                  )}
                  {data.wake && (
                    <WakeCard key={data.wake.date} wake={data.wake} now={data.now} reported={data.reported_at} refresh={refresh} settings={() => onView('settings')} />
                  )}
                  </div>
                  {asks.length > 0 && (
                    <Section title="답해 주실 것">
                      {asks.map((ask) => (
                        <Question key={JSON.stringify([ask.session, ask.question, ask.options])} ask={ask} onOpenSession={onOpenSession} refresh={refresh} />
                      ))}
                    </Section>
                  )}
                  {(data.confirms?.length ?? 0) > 0 && <Section title="확인할 메일">{lines(data.confirms ?? [])}</Section>}
                  {data.suggestion && (
                    <SuggestionCard key={data.suggestion.id} item={data.suggestion} now={data.now} refresh={refresh}
                      onOpen={onOpen} onAccept={latest} connected={!!chief} />
                  )}
                  {data.goal && <GoalPreview goal={data.goal} onOpen={() => onView('goals')} />}
                  {mobile && teamSection}
                  {mobile && aside}
                </>
              )}
              {chief && <Conversation sessionId={chief.session} project={chief.project} scroller={scroller} />}
            </div>
            {!mobile && data && <aside aria-label="일정과 팀 현황">{aside}</aside>}
          </div>
        </div>
      </div>
      {showJumps && (
        <nav ref={navigation} className="pt-jumps" aria-label="Peter 바로가기">
          <button type="button" disabled={atTop} onClick={report}><Icon name="up" size={15} />오늘 보고</button>
          <button type="button" disabled={atEnd} onClick={latest} data-unseen={unseen || undefined}>
            {unseen ? '새 메시지 · 최근 대화' : '최근 대화'}<Icon name="down" size={15} />
          </button>
        </nav>
      )}
      {failed && (
        <div className="pt-connection" role="alert">
          대화를 열지 못했어요.
          <button type="button" className="pt-quiet" onClick={retry}>다시 연결</button>
        </div>
      )}
      {!chief && !failed && <div className="pt-connection" role="status">Peter 대화 연결 중…</div>}
      {chief && <PeterComposer session={chief.session} project={chief.project} mobile={mobile} onSent={latest} />}
    </div>
  )
}

function Question({ ask, refresh, onOpenSession }: {
  ask: Ask
  refresh: () => Promise<void>
  onOpenSession: (id: string) => void
}) {
  const [choice, setChoice] = useState<string | null>(null)
  const [sent, setSent] = useState(false)
  const answer = async (option: string) => {
    if (choice !== null) return
    setChoice(option)
    try {
      await postJson(`/api/sessions/${ask.session}/messages`, { text: answerText(ask.question, option) })
      setSent(true)
      await refresh()
    } catch (cause) {
      setChoice(null)
      showToast(`답을 보내지 못했습니다: ${reason(cause)}`, 'error')
    }
  }
  return (
    <li className="pt-ask">
      <button type="button" className="pt-open" title="대화 열기" onClick={() => onOpenSession(ask.session)}>
        <small>{[ask.project_name, ask.title].filter(Boolean).join(' · ')}</small>
        <strong>{ask.question}</strong>
      </button>
      {choice !== null ? (
        <span className="pt-answer" role="status">{choice} · {sent ? '전송 완료' : '보내는 중…'}</span>
      ) : (
        <div className="pt-options">
          {ask.options.map((option, index) => (
            <button key={index} type="button" className={index === 0 ? 'pt-first' : undefined} onClick={() => void answer(option)}>
              {option}
            </button>
          ))}
        </div>
      )}
    </li>
  )
}

interface Chief {
  project: string
  session: string
}

/** Peter 섹션의 대화. 프로젝트 대화와 따로 서버가 하나 만들어 둔다. */
function useChief() {
  const [chief, setChief] = useState<Chief | null>(null)
  const [failed, setFailed] = useState(false)
  const [attempt, setAttempt] = useState(0)
  useEffect(() => {
    let live = true
    getJson<Chief>('/api/peter')
      .then((found) => live && setChief(found))
      .catch(() => live && setFailed(true))
    return () => { live = false }
  }, [attempt])
  const retry = () => {
    setFailed(false)
    setAttempt(value => value + 1)
  }
  useEffect(() => {
    if (!failed) return
    window.addEventListener('online', retry)
    return () => window.removeEventListener('online', retry)
  }, [failed])
  return { chief, failed, retry }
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

/** 대화가 길어도 처음 열 때는 최근 것만 그린다. */
const SHOWN_ITEMS = 40

/** Peter와 나눈 대화. 보고 아래로 이어지고, 일을 넘긴 곳은 작은 표시로만 보인다. */
function Conversation({ sessionId, project, scroller }: { sessionId: string; project: string; scroller: RefObject<HTMLDivElement | null> }) {
  useChatSession(sessionId, project, () => undefined)
  const items = useChatStore((state) => state.items)
  const running = useChatStore((state) => state.running)
  const loaded = useChatStore((state) => state.loaded)
  if (!loaded) return null
  const shown = items.filter(visible)
  if (!shown.length && !running) return null
  return <History shown={shown} turns={groupTurns(items, visible)} sessionId={sessionId} running={running} scroller={scroller} />
}

function History({ shown, turns, sessionId, running, scroller }: {
  shown: ChatItem[]
  turns: Turn[]
  sessionId: string
  running: boolean
  scroller: RefObject<HTMLDivElement | null>
}) {
  const [cut, setCut] = useState(() => Math.max(0, shown.length - SHOWN_ITEMS))
  const before = useRef<{ top: number; height: number } | null>(null)
  const [readUntil] = useState(readLastSeen)
  const [opened, setOpened] = useState<ReadonlySet<string>>(new Set())
  useEffect(() => {
    writeSeen()
    const save = () => writeSeen()
    const timer = window.setInterval(save, 60_000)
    window.addEventListener('pagehide', save)
    document.addEventListener('visibilitychange', save)
    return () => {
      window.clearInterval(timer)
      window.removeEventListener('pagehide', save)
      document.removeEventListener('visibilitychange', save)
      save()
    }
  }, [])
  // 오래 전에 읽은 묶음은 한 줄 요약으로 접는다. 요약은 글에서 바로 뽑아 모델을 부르지 않는다.
  const folded = new Map<string, Turn>()
  const now = Date.now()
  for (const turn of turns) {
    if (isOld(turn, now, readUntil)) for (const item of turn.items) folded.set(item.key, turn)
  }
  const toggle = (key: string) => setOpened((value) => {
    const next = new Set(value)
    if (!next.delete(key)) next.add(key)
    return next
  })
  const more = () => {
    const el = scroller.current
    if (el) before.current = { top: el.scrollTop, height: el.scrollHeight }
    setCut(value => Math.max(0, value - SHOWN_ITEMS))
  }
  useLayoutEffect(() => {
    const el = scroller.current
    if (el && before.current) el.scrollTo(0, before.current.top + el.scrollHeight - before.current.height)
    before.current = null
  }, [cut, scroller])
  return (
    <section className="pt-talk" aria-label="Peter와 나눈 대화">
      <div className="pt-divider">대화</div>
      {cut > 0 && (
        <button type="button" className="pt-quiet pt-more" onClick={more}>
          지난 대화 {Math.min(cut, SHOWN_ITEMS)}개 더 보기
        </button>
      )}
      {shown.slice(cut).map((item) => {
        const turn = folded.get(item.key)
        if (turn && !opened.has(turn.key)) {
          return item === turn.items.find((entry) => shown.indexOf(entry) >= cut) ? (
            <button key={`old-${turn.key}`} type="button" className="pt-old" aria-expanded={false} onClick={() => toggle(turn.key)}>
              <time>{turnDate(turn)}</time>
              <span>{summaryOf(turn)}</span>
            </button>
          ) : null
        }
        return (
          <Fragment key={item.key}>
            {turn && item === turn.items[0] && (
              <button type="button" className="pt-old" aria-expanded onClick={() => toggle(turn.key)}>
                <time>{turnDate(turn)}</time>
                <span>접기</span>
              </button>
            )}
            {item.kind === 'tool' && item.name !== 'ask_user' ? (
              <Handoff name={item.name} input={item.input} />
            ) : (
              <ChatItemView item={item} sessionId={sessionId} />
            )}
          </Fragment>
        )
      })}
      {running && <p className="pt-busy" role="status">Peter가 알아보는 중…</p>}
    </section>
  )
}

/** Peter가 코디네이터나 작업자에게 일을 넘긴 표시. */
function Handoff({ name, input }: { name: string; input: unknown }) {
  const fields = (input ?? {}) as { project?: string; title?: string }
  const project = useProjects((state) => state.list.find((item) => item.project.id === fields.project)?.project)
  const label = name === 'project_ask' ? `${project?.name ?? '프로젝트'} 코디네이터에게 넘겼어요` : `작업자에게 맡겼어요${fields.title ? ` · ${fields.title}` : ''}`
  return (
    <p className="pt-handoff">
      {project ? <ProjectIcon project={project} size={16} /> : <Icon name="threads" size={14} />}
      {label}
    </p>
  )
}

function Reports({ onGoals }: { onGoals: () => void }) {
  const { data, error, refresh } = usePolled<Report[]>('/api/brief/reports', { intervalMs: SLOW_MS, errorLabel: '지난 보고를 읽지 못했습니다' })
  const status = <ReportStatus label="지난 보고" error={error} cached={!!data} refresh={refresh} />
  return (
    <>
      {status}
      {data?.length === 0 && <p className="pt-none">아직 남은 보고가 없어요. 아침 보고가 오면 여기에 모여요.</p>}
      {data?.map(report => <ReportEntry key={report.date} report={report} onGoals={onGoals} />)}
    </>
  )
}

function ReportEntry({ report, onGoals }: { report: Report; onGoals: () => void }) {
  return (
    <section className="pt-report">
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
  )
}
