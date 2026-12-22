import { useEffect, useRef, useState, type FormEvent, type ReactNode, type RefObject } from 'react'
import { getJson, postJson, putJson } from '../../shared/api/http'
import { usePolled } from '../../shared/api/usePolled'
import { Icon } from '../../shared/ui/icons'
import { useNarrowScreen } from '../../shared/platform/viewport'
import { showToast } from '../../shared/ui/toastStore'
import { NotificationSettings } from '../calendar/Sidebar'
import { ChatItemView } from '../chat/ChatItemView'
import { Collapsible } from '../chat/Collapsible'
import { answerText } from '../chat/decision'
import type { ChatItem } from '../chat/model'
import { ChatStoreProvider, useChatStore } from '../chat/store'
import { useChatSession } from '../chat/useChatSession'
import type { PeterView } from '../games/route'
import { ProjectIcon } from '../projects/ProjectIcon'
import { useProjects } from '../projects/useProjects'
import { useChatVoice } from '../voice/ChatVoice'
import { elapsed } from '../widget/model'
import { clock, dayName, LINE_ICON, PETER_TITLE, RULES, WHEN, type Ask, type Line, type Overview, type Report, type Settings, type Work } from './model'
import '../chat/chat.css'
import './brief.css'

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
          {view === 'reports' ? <Reports /> : <AlertSettings />}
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
  const aside = data && (
    <>
      <Section title="오늘">{data.today.length > 0 ? lines(data.today) : <li className="pt-none">남은 일정이 없어요.</li>}</Section>
      {data.notes.length > 0 && <Section title="살펴본 것">{lines(data.notes)}</Section>}
      {data.problems.map((problem) => (
        <p key={problem} className="pt-none">
          {problem}
        </p>
      ))}
    </>
  )

  const page = (
    <div className="pt" data-mobile={mobile || undefined}>
      <div className="pt-scroll m-scroll" ref={scroller}>
        <div className="pt-wide">
          <header className="pt-head">
            <span>{data && [dayName(data.now), data.reported_at && `${clock(data.reported_at)} 보고`].filter(Boolean).join(' · ')}</span>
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
                <h1 className="pt-headline">{data.headline}</h1>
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
                {team.length > 0 && (
                  <Section title="팀 현황">
                    {team.map((group) => (
                      <TeamRow key={group.name} group={group} now={data.now} onOpenSession={onOpenSession} />
                    ))}
                  </Section>
                )}
                {mobile && aside}
                {chief && <Conversation sessionId={chief.session} project={chief.project} scroller={scroller} />}
              </div>
              {!mobile && <aside>{aside}</aside>}
            </div>
          )}
        </div>
      </div>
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
function Conversation({ sessionId, project, scroller }: { sessionId: string; project: string; scroller: RefObject<HTMLDivElement | null> }) {
  useChatSession(sessionId, project, () => undefined)
  const items = useChatStore((state) => state.items)
  const running = useChatStore((state) => state.running)
  const loaded = useChatStore((state) => state.loaded)
  const [all, setAll] = useState(false)
  const last = items.at(-1)
  const started = useRef(false)
  useEffect(() => {
    // 처음 기록을 받았을 때는 보고가 먼저 보이게 그대로 두고, 그 뒤 새 말이 오면 아래로 내린다.
    if (!loaded) return
    if (!started.current) {
      started.current = true
      return
    }
    scrollDown(scroller.current)
  }, [last, running, loaded, scroller])
  const shown = items.filter(visible)
  const cut = all ? 0 : Math.max(0, shown.length - SHOWN_ITEMS)
  if (!loaded || (shown.length === 0 && !running)) return null
  return (
    <section className="pt-talk" aria-label="Peter와 나눈 대화">
      <div className="pt-divider">대화</div>
      {cut > 0 && (
        <button type="button" className="pt-quiet pt-more" onClick={() => setAll(true)}>
          지난 대화 {cut}개 더 보기
        </button>
      )}
      {shown.slice(cut).map((item) =>
        item.kind === 'tool' && item.name !== 'ask_user' ? (
          <Handoff key={item.key} name={item.name} input={item.input} />
        ) : item.kind === 'user' && item.from ? (
          <Relay key={item.key} text={item.text} />
        ) : (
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

/** 코디네이터·작업자가 올린 결과. Peter가 아래에서 정리해 답하므로 접어 둔다. 첫 줄은 누가 보냈는지다. */
function Relay({ text }: { text: string }) {
  const [head, ...rest] = text.split('\n\n')
  const body = rest.join('\n\n').trim()
  if (!body) return <p className="pt-handoff">{head}</p>
  return (
    <details className="pt-relay">
      <summary>
        <Icon name="chevron" size={13} /> {head}가 보낸 결과
      </summary>
      <Collapsible text={body} />
    </details>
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

function Reports() {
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

function AlertSettings() {
  const { data, error, setData, refresh } = usePolled<Settings>('/api/brief/settings', { intervalMs: SLOW_MS, errorLabel: '설정을 읽지 못했습니다' })
  if (!data) return error ? <p className="pt-error">{error}</p> : null

  const save = async (change: Partial<Settings>) => {
    const next = { ...data, ...change }
    setData(() => next)
    try {
      await putJson('/api/brief/settings', next)
    } catch (cause) {
      showToast(`설정을 저장하지 못했습니다: ${reason(cause)}`, 'error')
      void refresh()
    }
  }
  const time = (label: string, key: 'time' | 'quiet_from' | 'quiet_to', disabled: boolean) => (
    <input type="time" aria-label={label} value={data[key]} disabled={disabled} onChange={(event) => event.target.value && void save({ [key]: event.target.value })} />
  )

  return (
    <div className="pt-settings">
      <div className="pt-set">
        <label>
          <input type="checkbox" checked={data.enabled} onChange={(event) => void save({ enabled: event.target.checked })} /> 아침 보고
        </label>
        {time('아침 보고 시각', 'time', !data.enabled)}
      </div>
      <div className="pt-set">
        <label>
          <input type="checkbox" checked={data.quiet} onChange={(event) => void save({ quiet: event.target.checked })} /> 조용한 시간
        </label>
        <span>
          {time('조용한 시간 시작', 'quiet_from', !data.quiet)} ~ {time('조용한 시간 끝', 'quiet_to', !data.quiet)}
        </span>
      </div>
      <h2>이럴 때 알려요</h2>
      {RULES.map((rule) => (
        <div key={rule.id} className="pt-set">
          <div>
            {rule.label}
            <small>{rule.detail}</small>
          </div>
          <div className="pt-seg" role="group" aria-label={rule.label}>
            {WHEN.map((when) => (
              <button key={when.id} type="button" aria-pressed={data.rules[rule.id] === when.id} onClick={() => void save({ rules: { ...data.rules, [rule.id]: when.id } })}>
                {when.label}
              </button>
            ))}
          </div>
        </div>
      ))}
      <p className="pt-none">일정 알림은 캘린더에서 정한 시각에 그대로 와요.</p>
      <div className="cal-side pt-device">
        <NotificationSettings />
      </div>
    </div>
  )
}
