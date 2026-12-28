import { Fragment, useCallback, useEffect, useLayoutEffect, useRef, useState, type RefObject } from 'react'
import { usePolled } from '../../shared/api/usePolled'
import { onPushOpen } from '../../shared/platform/push'
import { Icon } from '../../shared/ui/icons'
import { PeterComposer } from './PeterComposer'
import { AlertSettings } from './AlertSettings'
import { ChatItemView } from '../chat/ChatItemView'
import type { ChatItem } from '../chat/model'
import { ChatStoreProvider, useChatStore } from '../chat/store'
import { useChatSession } from '../chat/useChatSession'
import type { PeterView } from '../games/route'
import { ProjectIcon } from '../projects/ProjectIcon'
import { useProjects, useWaiting } from '../projects/useProjects'
import { showLatest, usePeterScroll, visible } from './usePeterScroll'
import { groupTurns, isOld, readLastSeen, summaryOf, turnDate, writeSeen, type Turn } from './oldTalk'
import type { LocatedSession } from '../workspace/openSession'
import { ReportStatus } from './ReportStatus'
import { clock, dayName, PETER_TITLE, type Report } from './model'
import { POLL_MS, SLOW_MS, useChief, useOpenSession, useOverview } from './overview'
import '../chat/chat.css'
import './brief.css'
import { BriefPanel } from './BriefPanel'
import { needsCheck } from './work'
import { GoalsPage } from './GoalsPage'

interface Props {
  view: PeterView
  onView: (view: PeterView) => void
  /** 다른 화면(`#ledger` 등)을 연다. */
  onOpen: (href: string) => void
  onOpenSession: (session: LocatedSession) => void
  /** 휴대폰은 제목 줄을 화면 틀이 그린다. */
  mobile?: boolean
}

/** Peter 탭: 가운데는 대화만. 오늘 보고는 데스크톱 오른쪽 칸(휴대폰은 사이드바)에 있다. */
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

function HomeContent({ mobile, onView, onOpen, onOpenSession, chief, failed, retry }: HomeProps & ReturnType<typeof useChief>) {
  const { scroller, content, latest, unseen, showJump } = usePeterScroll()
  return (
    <div className="pt pt-home" data-mobile={mobile || undefined}>
      <div className="pt-center">
        <div className="pt-view">
          <div className="pt-scroll m-scroll" ref={scroller}>
            <div className="pt-chat" ref={content}>
              {chief && <Conversation sessionId={chief.session} project={chief.project} scroller={scroller} />}
            </div>
          </div>
          {showJump && (
            <button type="button" className="pt-latest" onClick={latest} data-unseen={unseen || undefined}>
              {unseen ? '새 메시지' : '최근 대화'}<Icon name="down" size={15} />
            </button>
          )}
        </div>
        {failed && (
          <div className="pt-connection" role="alert">
            대화를 열지 못했어요.
            <button type="button" className="pt-quiet" onClick={retry}>다시 연결</button>
          </div>
        )}
        {!chief && !failed && <div className="pt-connection" role="status">Peter 대화 연결 중…</div>}
        {chief && <PeterComposer session={chief.session} project={chief.project} mobile={mobile} onSent={latest} />}
      </div>
      {!mobile && <Aside chief={chief?.session} onView={onView} onOpen={onOpen} onOpenSession={onOpenSession} />}
    </div>
  )
}

const OPEN_KEY = 'peter.report-open'
/** 이보다 좁은 창에서는 오늘 보고가 대화를 밀지 않고 위에 겹친다(`brief.css`와 같은 값). */
const OVERLAY = '(max-width: 999px)'

function readOpen(): boolean {
  try {
    return localStorage.getItem(OPEN_KEY) === 'open'
  } catch {
    return false
  }
}

/**
 * 데스크톱의 오늘 보고. 단추로 여닫고 마지막 상태를 기억하며, 저절로 열리지 않는다.
 * 보고를 다시 읽어도 대화는 다시 그리지 않게 따로 읽는다.
 */
function Aside({ chief, onView, onOpen, onOpenSession }: Omit<HomeProps, 'mobile'> & { chief: string | undefined }) {
  const { data, error, refresh } = useOverview(POLL_MS)
  const openSession = useOpenSession(onOpenSession)
  const [open, setOpen] = useState(readOpen)
  const panel = useRef<HTMLElement>(null)
  const button = useRef<HTMLButtonElement>(null)
  const waiting = useWaiting()
  const check = !open && needsCheck(data, chief, waiting)
  useEffect(() => onPushOpen((url) => {
    if (url.endsWith('#peter')) void refresh()
  }), [refresh])

  const change = useCallback((next: boolean) => {
    if (!next && panel.current?.contains(document.activeElement)) button.current?.focus()
    setOpen(next)
    try {
      localStorage.setItem(OPEN_KEY, next ? 'open' : 'closed')
    } catch {
      // 기억하지 못해도 지금은 여닫는다.
    }
  }, [])

  // 대화 위에 겹쳐 있을 때는 Esc나 바깥을 눌러 닫는다.
  useEffect(() => {
    if (!open) return
    const overlaid = () => window.matchMedia(OVERLAY).matches
    const key = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !event.defaultPrevented && overlaid()) change(false)
    }
    const press = (event: PointerEvent) => {
      const target = event.target as Node
      if (overlaid() && !panel.current?.contains(target) && !button.current?.contains(target)) change(false)
    }
    window.addEventListener('keydown', key)
    window.addEventListener('pointerdown', press)
    return () => {
      window.removeEventListener('keydown', key)
      window.removeEventListener('pointerdown', press)
    }
  }, [open, change])

  const label = open ? '오늘 보고 닫기' : check ? '오늘 보고 열기, 확인할 것 있음' : '오늘 보고 열기'
  return (
    <>
      <button ref={button} type="button" className="pt-toggle" aria-label={label} title={label} aria-expanded={open}
        data-waiting={check || undefined} onClick={() => change(!open)}>
        <Icon name="report" size={17} />
      </button>
      <div className="pt-space" data-open={open} aria-hidden="true" />
      <aside ref={panel} className="pt-aside glass" data-open={open} aria-label="오늘 보고" inert={!open}>
        <BriefPanel data={data} error={error} refresh={refresh} chief={chief} onView={onView} onOpen={onOpen}
          onOpenSession={(id) => void openSession(id)} onAccept={showLatest} />
      </aside>
    </>
  )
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
  if (!shown.length && !running) return <p className="pt-empty">Peter에게 시킬 일을 적어 주세요.</p>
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
