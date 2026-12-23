import { useCallback, useEffect, useRef, useState, type FormEvent, type ReactNode, type RefObject } from 'react'
import { getJson, postJson } from '../../shared/api/http'
import { getPushState, onPushOpen, type PushState } from '../../shared/platform/push'
import { usePolled } from '../../shared/api/usePolled'
import { Icon } from '../../shared/ui/icons'
import { useNarrowScreen } from '../../shared/platform/viewport'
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
import { useChatVoice } from '../voice/ChatVoice'
import { elapsed } from '../widget/model'
import { clock, dayName, LINE_ICON, PETER_TITLE, type Ask, type Line, type Overview, type Report, type Work } from './model'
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
  const chief = useChief()
  /** 방금 답한 질문. 서버가 반영할 때까지 다시 보이지 않게 한다. */
  const [answered, setAnswered] = useState<string[]>([])
  const scroller = useRef<HTMLDivElement>(null)
  /** 넓은 화면에서 대화를 내리면 위 고정 줄을 한 줄로 줄인다. 오르내림이 맞물려 떨리지 않게 문턱을 둘로 둔다. */
  const [stuck, setStuck] = useState(false)
  /** 최근 대화에서 멀리 올라와 있으면 아래로 가는 단추를 보인다. */
  const [away, setAway] = useState(false)
  const onScroll = useCallback(() => {
    const element = scroller.current
    if (!element) return
    const top = element.scrollTop
    setStuck((was) => (was ? top > 24 : top > 140))
    setAway(element.scrollHeight - top - element.clientHeight > 600)
  }, [])
  // 보고나 대화가 늘고 줄 때도 단추를 맞춘다(휴대폰은 처음에 보고부터 보여 스크롤이 없다).
  useEffect(() => {
    const content = scroller.current?.firstElementChild
    if (!content) return
    const observer = new ResizeObserver(() => onScroll())
    observer.observe(content)
    return () => observer.disconnect()
    // Peter 대화가 붙으면 화면이 새로 그려져 스크롤 칸도 바뀐다.
  }, [onScroll, chief])
  const [device, setDevice] = useState<PushState>()
  useEffect(() => {
    const check = () => {
      if (mobile && !document.hidden) void getPushState().then(setDevice).catch(() => setDevice(undefined))
    }
    check()
    document.addEventListener('visibilitychange', check)
    const unsubscribe = onPushOpen((url) => {
      if (url.endsWith('#peter')) {
        scroller.current?.scrollTo(0, 0)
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

  // Peter 대화 자신의 질문과 진행은 아래 대화에 보이므로 보고에서 뺀다.
  const mine = (session: string) => session === chief?.session
  const asks = data?.asks.filter((ask) => !mine(ask.session) && !answered.includes(keyOf(ask))) ?? []
  const team = data ? teamOf(data.running.filter((work) => !mine(work.session)), data.done) : []
  const lines = (list: Line[]) => list.map((line, index) => <LineRow key={`${line.kind}:${index}`} line={line} onOpen={onOpen} />)
  const teamSection = team.length > 0 && data && (
    <Section title="팀 현황">
      {team.map((group) => (
        <TeamRow key={group.name} group={group} now={data.now} onOpenSession={onOpenSession} />
      ))}
    </Section>
  )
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

  const page = (
    <div className="pt" data-mobile={mobile || undefined} data-stuck={(!mobile && stuck) || undefined}>
      <div className="pt-scroll m-scroll" ref={scroller} onScroll={onScroll}>
        <div className="pt-wide">
          <header className="pt-head">
            <span>{data && [dayName(data.now), data.reported_at && !mobile && `${clock(data.reported_at)} 보고`, `${clock(data.now)} 새로 고침`].filter(Boolean).join(' · ')}</span>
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
          {error && (
            <p className="pt-error" role="alert">
              {error}
            </p>
          )}
          {data && (
            <div className="pt-grid">
              <div className="pt-flow">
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
                {data.suggestion && (
                  <SuggestionCard key={data.suggestion.id} item={data.suggestion} now={data.now} refresh={refresh}
                    onOpen={onOpen} onAccept={() => scrollDown(scroller.current)} connected={!!chief} />
                )}
                {data.goal && <GoalPreview goal={data.goal} onOpen={() => onView('goals')} />}
                {asks.length > 0 && (
                  <Section title="답해 주실 것">
                    {asks.map((ask) => (
                      <li key={keyOf(ask)} className="pt-ask">
                        <button type="button" className="pt-open" title="대화 열기" onClick={() => onOpenSession(ask.session)}>
                          <small>{[ask.project_name, ask.title].filter(Boolean).join(' · ')}</small>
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
                {mobile && teamSection}
                {mobile && aside}
                {chief && <Conversation sessionId={chief.session} project={chief.project} scroller={scroller} openAtEnd={!mobile} />}
              </div>
              {!mobile && <aside>{aside}</aside>}
            </div>
          )}
        </div>
      </div>
      {chief && away && (
        <button type="button" className="pt-jump" aria-label="최근 대화로" title="최근 대화로" onClick={() => scrollDown(scroller.current)}>
          <Icon name="down" size={18} />
        </button>
      )}
      {chief && <Composer session={chief.session} project={chief.project} onSent={() => scrollDown(scroller.current)} />}
    </div>
  )
  return chief ? <ChatStoreProvider sessionId={chief.session}>{page}</ChatStoreProvider> : page
}

function keyOf(ask: Ask): string {
  return `${ask.session}:${ask.question}`
}

function scrollDown(element: HTMLElement | null) {
  element?.scrollTo({ top: element.scrollHeight, behavior: 'smooth' })
}

interface Chief {
  project: string
  session: string
}

/** Peter 섹션의 대화. 프로젝트 대화와 따로 서버가 하나 만들어 둔다. */
function useChief(): Chief | null {
  const [chief, setChief] = useState<Chief | null>(null)
  useEffect(() => {
    let live = true
    getJson<Chief>('/api/peter')
      .then((found) => live && setChief(found))
      .catch((cause: unknown) => showToast(`Peter 대화를 열지 못했습니다: ${reason(cause)}`, 'error'))
    return () => {
      live = false
    }
  }, [])
  return chief
}

/** Peter가 직접 띄운 일의 묶음 이름. */
const CHIEF_NAME = 'Peter'

interface Team {
  name: string
  running: Work[]
  done: Work[]
}

/** 하고 있는 일과 끝난 일을 프로젝트별로 묶는다. 일하는 곳이 먼저다. */
export function teamOf(running: Work[], done: Work[]): Team[] {
  const groups = new Map<string, Team>()
  const group = (name: string) => {
    const found = groups.get(name) ?? { name, running: [], done: [] }
    groups.set(name, found)
    return found
  }
  for (const work of running) group(work.project_name).running.push(work)
  for (const work of done) group(work.project_name).done.push(work)
  return [...groups.values()].sort((a, b) => Number(b.running.length > 0) - Number(a.running.length > 0))
}

function TeamRow({ group, now, onOpenSession }: { group: Team; now: number; onOpenSession: (id: string) => void }) {
  const project = useProjects((state) => state.list.find((item) => item.project.name === group.name)?.project)
  const working = group.running.length > 0
  const first = working ? group.running[0] : group.done[0]
  const started = Math.min(...group.running.map((work) => work.at ?? now))
  const titles = (working ? group.running : group.done).map((work) => work.title)
  const detail = working
    ? `${group.running.length > 1 ? `스레드 ${group.running.length}개 · ` : ''}${titles.join(', ')}`
    : `${titles.join(', ')} · 끝남`
  return (
    <li>
      <button type="button" className="pt-row" onClick={() => first && onOpenSession(first.session)}>
        <span className="pt-team-icon">{project ? <ProjectIcon project={project} size={24} /> : <img src="/favicon.svg" width={24} height={24} alt="" />}</span>
        <span className="pt-main">
          <span>{group.name === CHIEF_NAME ? 'Peter가 직접' : group.name}</span>
          <small>
            {working ? <i className="pt-dot" data-tone="run" /> : <Icon name="check" size={13} />} {detail}
          </small>
        </span>
        <time>{working ? elapsed(started, now).replace(/(분|시간)$/, '$1째') : first?.at ? clock(first.at) : ''}</time>
      </button>
    </li>
  )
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
function Conversation({ sessionId, project, scroller, openAtEnd }: { sessionId: string; project: string; scroller: RefObject<HTMLDivElement | null>; openAtEnd: boolean }) {
  useChatSession(sessionId, project, () => undefined)
  const items = useChatStore((state) => state.items)
  const running = useChatStore((state) => state.running)
  const loaded = useChatStore((state) => state.loaded)
  const [all, setAll] = useState(false)
  const last = items.at(-1)
  const started = useRef(false)
  useEffect(() => {
    // 처음 기록을 받았을 때: 넓은 화면은 최근 대화가 보이게 맨 아래로(보고는 오른쪽 칸에 따라다닌다), 휴대폰은 보고가 먼저 보이게 그대로 둔다. 그 뒤 새 말이 오면 아래로 내린다.
    if (!loaded) return
    if (!started.current) {
      started.current = true
      if (openAtEnd) scroller.current?.scrollTo({ top: scroller.current.scrollHeight })
      return
    }
    scrollDown(scroller.current)
  }, [last, running, loaded, scroller, openAtEnd])
  const shown = items.filter(visible)
  const cut = all ? 0 : Math.max(0, shown.length - SHOWN_ITEMS)
  if (!loaded || (shown.length === 0 && !running)) return null
  return (
    <section className="pt-talk" aria-label="Peter와 나눈 대화">
      <div className="pt-divider" />
      {cut > 0 && (
        <button type="button" className="pt-quiet pt-more" onClick={() => setAll(true)}>
          지난 대화 {cut}개 더 보기
        </button>
      )}
      {shown.slice(cut).map((item) =>
        item.kind === 'tool' && item.name !== 'ask_user' ? (
          <Handoff key={item.key} name={item.name} input={item.input} />
        ) : item.kind === 'user' && item.from ? null : (
          <ChatItemView key={item.key} item={item} sessionId={sessionId} />
        ),
      )}
      {running && <p className="pt-busy">Peter가 알아보는 중…</p>}
    </section>
  )
}

/** 대화에 보일 것: 말, 오류, 결정 카드, 일을 넘긴 표시. 생각과 다른 도구는 보이지 않는다. */
function visible(item: ChatItem): boolean {
  switch (item.kind) {
    case 'user':
    case 'assistant':
      return true
    case 'tool':
      return item.name === 'ask_user' || item.name === 'project_ask' || item.name === 'thread_start'
    case 'notice':
      return item.level === 'error'
    default:
      return false
  }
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

/** Peter 대화에 보낸다. 답은 위 대화에 이어진다. */
function Composer({ session, project, onSent }: { session: string; project: string; onSent: () => void }) {
  const voice = useChatVoice(project, session, useNarrowScreen())
  const running = useChatStore((state) => state.running)
  const [text, setText] = useState('')
  const [sending, setSending] = useState(false)

  const send = async (event: FormEvent) => {
    event.preventDefault()
    const body = text.trim()
    if (!body || sending) return
    setSending(true)
    try {
      await postJson(`/api/sessions/${session}/messages`, { text: body })
      setText('')
      onSent()
    } catch (cause) {
      showToast(`보내지 못했습니다: ${reason(cause)}`, 'error')
    }
    setSending(false)
  }

  return (
    <>
      {voice.panel}
      <form className="pt-composer" onSubmit={(event) => void send(event)}>
        {voice.inline}
        <input hidden={voice.inline !== null} aria-label="Peter에게 말하기" placeholder={running ? 'Peter가 일하는 중 · 이어서 말하기' : 'Peter에게 말하기'} value={text} onChange={(event) => setText(event.target.value)} />
        {voice.mic}
        <button type="submit" aria-label="보내기" disabled={!text.trim() || sending}>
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
