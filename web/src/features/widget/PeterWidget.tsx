import { useEffect, useState, type FormEvent } from 'react'
import { getJson, HttpError, postJson } from '../../shared/api/http'
import { usePolled } from '../../shared/api/usePolled'
import { getPersistentItem, setPersistentItem } from '../../shared/platform/storage'
import { openInMain } from '../../shared/platform/widget'
import { Icon } from '../../shared/ui/icons'
import { toKey } from '../calendar/dates'
import { answerText } from '../chat/decision'
import { TALK_KEY as JOBS_TALK, withContext as withJobs, type Overview } from '../jobs/model'
import { money, thisMonth, type MonthView } from '../ledger/model'
import { TALK_KEY as LEDGER_TALK, withContext as withLedger } from '../ledger/talk'
import { projectColor, useProjectPolling, useProjects } from '../projects/useProjects'
import { closingSoon, elapsed, plainReply, type GlanceItem, type Reply } from './model'
import { HeadButton, useSwitch, WidgetHead } from './parts'

const POLL_MS = 3_000
const SLOW_MS = 30_000
const MAX_ASKS = 3
const MAX_RUNS = 4
const TARGET_KEY = 'peter.widget.target'

/** 답을 지켜볼 대화. `target`은 큰 창에서 열 곳. */
interface Watch {
  session: string
  name: string
  target: string
}

const reason = (cause: unknown): string => (cause instanceof Error ? cause.message : String(cause))
const keyOf = (item: GlanceItem) => `${item.session}:${item.question}`

/** 여러 프로젝트의 답 필요·진행 중, 가계부와 구직 한 줄, 일 시키기. */
export function PeterWidget() {
  useProjectPolling()
  const projects = useProjects((state) => state.list)
  const [folded, fold] = useSwitch('peter.folded', false)
  const [showLedger, toggleLedger] = useSwitch('peter.ledger', true)
  const [showJobs, toggleJobs] = useSwitch('peter.jobs', true)
  const [menu, setMenu] = useState(false)
  const [now, setNow] = useState(() => Date.now())
  const [watching, setWatching] = useState<Watch | null>(null)
  const [error, setError] = useState<string | null>(null)
  /** 방금 답한 질문. 서버가 반영할 때까지 다시 보이지 않게 한다. */
  const [answered, setAnswered] = useState<string[]>([])
  const glance = usePolled<GlanceItem[]>('/api/widget', { intervalMs: POLL_MS, errorLabel: '상태를 읽지 못했습니다' })

  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 20_000)
    return () => window.clearInterval(timer)
  }, [])

  const items = glance.data ?? []
  const asks = items.filter((item) => item.question && !answered.includes(keyOf(item)))
  const runs = items.filter((item) => item.running && !item.question && item.session !== watching?.session)
  const projectOf = (id: string) => projects.find((item) => item.project.id === id)?.project

  const answer = async (item: GlanceItem, option: string) => {
    const key = keyOf(item)
    setAnswered((list) => [...list, key])
    setError(null)
    try {
      await postJson(`/api/sessions/${item.session}/messages`, { text: answerText(item.question ?? '', option) })
      await glance.refresh()
      setAnswered((list) => list.filter((other) => other !== key))
    } catch (cause) {
      setAnswered((list) => list.filter((other) => other !== key))
      setError(`답을 보내지 못했습니다: ${reason(cause)}`)
    }
  }

  if (folded) {
    return (
      <header className="wg-head" data-tauri-drag-region>
        <strong data-tauri-drag-region>Peter</strong>
        {asks.length > 0 && (
          <span className="wg-count" data-tauri-drag-region>
            <i className="wg-dot" data-tone="wait" />답 필요 {asks.length}
          </span>
        )}
        {runs.length > 0 && (
          <span className="wg-count" data-tauri-drag-region>
            <i className="wg-dot" data-tone="run" />진행 {runs.length}
          </span>
        )}
        {asks.length + runs.length === 0 && (
          <span className="wg-note" data-tauri-drag-region>
            쉬는 중
          </span>
        )}
        <span className="wg-space" data-tauri-drag-region />
        <HeadButton icon="caret" label="펼치기" onClick={fold} />
      </header>
    )
  }

  return (
    <>
      <WidgetHead
        title="Peter"
        actions={
          <>
            <HeadButton icon="more" label="보이는 것 고르기" pressed={menu} onClick={() => setMenu(!menu)} />
            <HeadButton icon="open" label="큰 창으로 열기" onClick={() => openInMain('')} />
            <HeadButton icon="minimize" label="접기" onClick={fold} />
          </>
        }
      />
      {menu && (
        <section className="wg-menu" aria-label="보이는 것">
          <label>
            <input type="checkbox" checked={showLedger} onChange={toggleLedger} /> 가계부 줄
          </label>
          <label>
            <input type="checkbox" checked={showJobs} onChange={toggleJobs} /> 구직 줄
          </label>
        </section>
      )}
      <div className="wg-body">
        {asks.length > 0 && (
          <section className="wg-part">
            <h2 data-tone="wait">답 필요</h2>
            {asks.slice(0, MAX_ASKS).map((item) => {
              const project = projectOf(item.project)
              return (
                <div key={item.session} className="wg-ask">
                  <button type="button" className="wg-row" title={project?.name} onClick={() => openInMain(`session:${item.session}`)}>
                    <i className="wg-swatch" style={{ background: project && projectColor(project) }} />
                    <span className="wg-question">{item.question}</span>
                  </button>
                  <div className="wg-options">
                    {item.options.map((option, index) => (
                      <button key={option} type="button" className={index === 0 ? 'wg-first' : undefined} onClick={() => void answer(item, option)}>
                        {option}
                      </button>
                    ))}
                  </div>
                </div>
              )
            })}
            {asks.length > MAX_ASKS && <p className="wg-note">외 {asks.length - MAX_ASKS}개</p>}
          </section>
        )}
        {runs.length > 0 && (
          <section className="wg-part">
            <h2 data-tone="run">진행 중</h2>
            {runs.slice(0, MAX_RUNS).map((item) => {
              const project = projectOf(item.project)
              return (
                <button key={item.session} type="button" className="wg-run" title={project?.name} onClick={() => openInMain(`session:${item.session}`)}>
                  <span className="wg-row">
                    <i className="wg-swatch" style={{ background: project && projectColor(project) }} />
                    <span className="wg-title">{item.title ?? project?.name ?? '대화'}</span>
                    <time>{elapsed(item.since, now)}</time>
                  </span>
                  {item.activity && <span className="wg-activity">{item.activity}</span>}
                </button>
              )
            })}
            {runs.length > MAX_RUNS && <p className="wg-note">외 {runs.length - MAX_RUNS}개</p>}
          </section>
        )}
        {glance.data && asks.length + runs.length === 0 && !watching && <p className="wg-part wg-note">진행 중인 일이 없어요.</p>}
        {(showLedger || showJobs) && (
          <section className="wg-glances">
            {showLedger && <LedgerLine today={toKey(new Date(now))} />}
            {showJobs && <JobsLine />}
          </section>
        )}
      </div>
      {watching && <ReplyBox key={watching.session} watch={watching} onClose={() => setWatching(null)} />}
      {(error ?? glance.error) && (
        <p className="wg-error" role="alert">
          {error ?? glance.error}
        </p>
      )}
      <Ask
        onSent={(next) => {
          setError(null)
          setWatching(next)
          void glance.refresh()
        }}
        onError={setError}
      />
    </>
  )
}

function LedgerLine({ today }: { today: string }) {
  const { data } = usePolled<MonthView>(`/api/ledger?month=${thisMonth()}`, { intervalMs: SLOW_MS })
  if (!data) return null
  const spent = data.days.find((day) => day.date === today)?.spent ?? 0
  return (
    <button type="button" className="wg-glance" onClick={() => openInMain('#ledger')}>
      <Icon name="ledger" size={14} />
      <span className="wg-name">가계부</span>
      <span className="wg-main">이번 달 {money(data.spent)}</span>
      {data.suspect_count > 0 ? <span data-tone="wait">확인 필요 {data.suspect_count}</span> : <span className="wg-side">오늘 {money(spent)}</span>}
    </button>
  )
}

function JobsLine() {
  const { data } = usePolled<Overview>('/api/jobs', { intervalMs: SLOW_MS })
  if (!data) return null
  const closing = closingSoon(data)
  return (
    <button type="button" className="wg-glance" onClick={() => openInMain('#jobs')}>
      <Icon name="jobs" size={14} />
      <span className="wg-name">구직</span>
      <span className="wg-main">
        지원 {data.counts.applied} · 면접 {data.counts.interview}
      </span>
      {closing > 0 && <span data-tone="wait">마감 임박 {closing}</span>}
    </button>
  )
}

/** 시킨 일의 답. 끝날 때까지 지금 하는 일을 보여 준다. */
function ReplyBox({ watch, onClose }: { watch: Watch; onClose: () => void }) {
  const { data } = usePolled<Reply>(`/api/widget/replies/${watch.session}`, {
    intervalMs: (reply) => (reply && !reply.running ? SLOW_MS : 1_500),
  })
  return (
    <section className="wg-reply" aria-live="polite">
      <div className="wg-row">
        <strong>{watch.name}</strong>
        <span className="wg-space" />
        <HeadButton icon="open" label="큰 창에서 보기" onClick={() => openInMain(watch.target)} />
        <HeadButton icon="close" label="답 닫기" onClick={onClose} />
      </div>
      {data && !data.running ? <p>{plainReply(data.text)}</p> : <p className="wg-note">{data?.activity ?? '답을 기다리는 중'}</p>}
    </section>
  )
}

/** 프로젝트나 가계부·구직 대화에 한 줄로 시킨다. */
function Ask({ onSent, onError }: { onSent: (watch: Watch) => void; onError: (message: string) => void }) {
  const projects = useProjects((state) => state.list)
  const [chosen, setChosen] = useState(() => getPersistentItem(TARGET_KEY))
  const [text, setText] = useState('')
  const [sending, setSending] = useState(false)
  const [chief, setChief] = useState<string | null>(null)
  useEffect(() => {
    getJson<{ session: string }>('/api/peter')
      .then((found) => setChief(found.session))
      .catch(() => setChief(null))
  }, [])
  const known = chosen === 'peter' || chosen === 'ledger' || chosen === 'jobs' || projects.some((item) => item.project.id === chosen)
  // 따로 고르지 않았으면 총책임자 Peter에게 보낸다.
  const target = known ? chosen : 'peter'
  const project = projects.find((item) => item.project.id === target)?.project

  const send = async (event: FormEvent) => {
    event.preventDefault()
    const body = text.trim()
    if (!body || sending) return
    setSending(true)
    try {
      if (target === 'peter') {
        // 위젯을 열 때 연결이 끊겨 있었어도 보낼 때 다시 확인한다.
        const session = chief ?? (await getJson<{ session: string }>('/api/peter')).session
        if (!session) throw new Error('Peter 대화를 찾지 못했습니다')
        setChief(session)
        await postJson(`/api/sessions/${session}/messages`, { text: body })
        onSent({ session, name: 'Peter', target: '#peter' })
      } else if (target === 'ledger') {
        const session = await talk('ledger', LEDGER_TALK, withLedger(body, thisMonth(), null))
        onSent({ session, name: '가계부', target: '#ledger' })
      } else if (target === 'jobs') {
        const session = await talk('jobs', JOBS_TALK, withJobs(body, 'status', null))
        onSent({ session, name: '구직', target: '#jobs' })
      } else {
        if (!project?.coordinator) throw new Error('보낼 대화가 없습니다')
        await postJson(`/api/sessions/${project.coordinator}/messages`, { text: body })
        onSent({ session: project.coordinator, name: project.name, target: `session:${project.coordinator}` })
      }
      setText(current => current === text ? '' : current)
    } catch (cause) {
      onError(`보내지 못했습니다: ${reason(cause)}`)
    } finally {
      setSending(false)
    }
  }

  return (
    <form className="wg-input" onSubmit={(event) => void send(event)}>
      <span className="wg-target">
        {project && <i className="wg-swatch" style={{ background: projectColor(project) }} />}
        <select
          aria-label="받는 곳"
          value={target ?? ''}
          onChange={(event) => {
            setPersistentItem(TARGET_KEY, event.target.value)
            setChosen(event.target.value)
          }}
        >
          <option value="peter">Peter</option>
          {projects.map(({ project: item }) => (
            <option key={item.id} value={item.id}>
              {item.name}
            </option>
          ))}
          <option value="ledger">가계부</option>
          <option value="jobs">구직</option>
        </select>
      </span>
      <input aria-label="할 일" placeholder="할 일 시키기" value={text} onChange={(event) => setText(event.target.value)} />
      <button type="submit" aria-label="보내기" disabled={!text.trim() || sending}>
        <Icon name="send" size={15} />
      </button>
    </form>
  )
}

/** 화면에 딸린 대화(가계부·구직)에 보낸다. 큰 창과 같은 대화를 쓰고, 없거나 지워졌으면 새로 연다. */
async function talk(api: 'ledger' | 'jobs', key: string, text: string): Promise<string> {
  const open = async () => {
    const opened = await postJson<{ session_id: string }>(`/api/${api}/talk`)
    if (!opened) throw new Error('대화를 열지 못했습니다')
    setPersistentItem(key, opened.session_id)
    return opened.session_id
  }
  const saved = getPersistentItem(key)
  const session = saved ?? (await open())
  try {
    await postJson(`/api/sessions/${session}/messages`, { text })
    return session
  } catch (cause) {
    if (!saved || !(cause instanceof HttpError) || cause.status !== 404) throw cause
    const fresh = await open()
    await postJson(`/api/sessions/${fresh}/messages`, { text })
    return fresh
  }
}
