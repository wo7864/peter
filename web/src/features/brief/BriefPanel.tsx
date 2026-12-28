import { useState, type ReactNode } from 'react'
import { postJson } from '../../shared/api/http'
import { Icon } from '../../shared/ui/icons'
import { showToast } from '../../shared/ui/toastStore'
import { answerText } from '../chat/decision'
import type { PeterView } from '../games/route'
import { ProjectIcon } from '../projects/ProjectIcon'
import { useProjects } from '../projects/useProjects'
import { elapsed } from '../widget/model'
import { SuggestionCard, WakeCard } from './AssistantCards'
import { clock, dayName, LINE_ICON, type Ask, type Line, type Overview } from './model'
import { ReportStatus } from './ReportStatus'
import { workRows, type WorkRow } from './work'
import './brief.css'

/** 확인할 메일이 이보다 많으면 한 줄로 접어 작업과 오늘 일정이 밀려나지 않게 한다. */
const SHOWN_MAIL = 2

interface Props {
  data: Overview | null
  error: string | null
  refresh: () => Promise<void>
  /** Peter 대화. 그 대화의 질문과 진행은 가운데에 보이므로 여기서 뺀다. */
  chief: string | undefined
  mobile?: boolean
  /** 이 기기의 푸시 알림이 꺼져 있다. */
  pushOff?: boolean
  onView: (view: PeterView) => void
  /** 다른 화면(`#ledger` 등)을 연다. */
  onOpen: (href: string) => void
  onOpenSession: (id: string) => void
  onAccept: () => void
}

/** 오늘 보고: 확인할 것, 작업, 오늘. 데스크톱은 오른쪽 칸, 휴대폰은 사이드바 위쪽에 놓인다. */
export function BriefPanel({ data, error, refresh, chief, mobile = false, pushOff = false, onView, onOpen, onOpenSession, onAccept }: Props) {
  const header = (label: string, icon: 'pin' | 'history' | 'bell', view: PeterView) => (
    <button type="button" className="pt-icon" aria-label={label} title={label} onClick={() => onView(view)}>
      <Icon name={icon} size={17} />
    </button>
  )
  const asks = data?.asks.filter((ask) => ask.session !== chief) ?? []
  const confirms = data?.confirms ?? []
  const lines = (list: Line[]) => list.map((line, index) => <LineRow key={`${line.kind}:${index}`} line={line} onOpen={onOpen} />)
  return (
    <div className="pt-panel" data-mobile={mobile || undefined}>
      <header className="pt-head">
        <span>{data && dayName(data.now)}</span>
        {header('목표 관리', 'pin', 'goals')}
        {header('지난 보고', 'history', 'reports')}
        {header('알림 설정', 'bell', 'settings')}
      </header>
      <div className="pt-body">
        <ReportStatus label="오늘 보고" error={error} cached={!!data} refresh={refresh} />
        {data && (
          <>
            {(asks.length > 0 || confirms.length > 0 || data.suggestion) && (
              <Section title="확인할 것">
                {asks.map((ask) => (
                  <Question key={JSON.stringify([ask.session, ask.question, ask.options])} ask={ask} onOpenSession={onOpenSession} refresh={refresh} />
                ))}
                {confirms.length > SHOWN_MAIL
                  ? <Fold icon={<Icon name={LINE_ICON.mail} size={14} />} label={`확인할 메일 ${confirms.length}개`}>{lines(confirms)}</Fold>
                  : lines(confirms)}
                {data.suggestion && (
                  <li>
                    <SuggestionCard key={data.suggestion.id} item={data.suggestion} now={data.now} refresh={refresh}
                      onOpen={onOpen} onAccept={onAccept} connected={!!chief} />
                  </li>
                )}
              </Section>
            )}
            <Works data={data} chief={chief} onOpenSession={onOpenSession} />
            <Section title="오늘">
              {data.today.length > 0 ? (
                lines(data.today)
              ) : (
                <>
                  <li className="pt-none">남은 일정이 없어요.</li>
                  {data.next && <LineRow line={data.next} onOpen={onOpen} />}
                </>
              )}
              {data.goal && (
                <li>
                  <button type="button" className="pt-row" title={data.goal.pinned ? '오늘 먼저' : '오늘의 한 가지'} onClick={() => onView('goals')}>
                    <span className="pt-mark"><Icon name="pin" size={17} /></span>
                    <span className="pt-main">
                      <span>{data.goal.title}</span>
                      <small>{data.goal.next}</small>
                    </span>
                  </button>
                </li>
              )}
              {data.notes.length > 0 && (
                <Fold icon={<Icon name={LINE_ICON[data.notes[0].kind]} size={14} />} label={data.notes.map((note) => note.title).join(' · ')}>
                  {lines(data.notes)}
                </Fold>
              )}
            </Section>
            {data.problems.map((problem) => (
              <p key={problem} className="pt-problem">{problem}</p>
            ))}
            {data.wake && (
              <WakeCard key={data.wake.date} wake={data.wake} now={data.now} reported={data.reported_at} refresh={refresh} settings={() => onView('settings')} />
            )}
          </>
        )}
        {pushOff && (
          <button className="pt-quiet pt-push" type="button" onClick={() => onView('settings')}>
            <Icon name="bell" size={16} /> 이 기기의 푸시 알림이 꺼져 있어요 · 설정 보기
          </button>
        )}
      </div>
    </div>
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

/** 접힌 줄. 누르면 그 자리에서 아래로 펼친다. */
function Fold({ icon, label, children }: { icon: ReactNode; label: string; children: ReactNode }) {
  const [open, setOpen] = useState(false)
  return (
    <li>
      <button type="button" className="pt-fold" aria-expanded={open} title={label} onClick={() => setOpen(!open)}>
        <span className="pt-mark">{icon}</span>
        <span>{label}</span>
        <Icon name="caret" size={15} />
      </button>
      {open && <ul>{children}</ul>}
    </li>
  )
}

function Works({ data, chief, onOpenSession }: { data: Overview; chief: string | undefined; onOpenSession: (id: string) => void }) {
  const { shown, more, finished } = workRows({ running: data.running, done: data.done, coding: data.coding, mine: chief })
  if (!shown.length && !finished.length) return null
  const rows = (list: WorkRow[]) => list.map((row) => <WorkItem key={row.key} row={row} now={data.now} onOpenSession={onOpenSession} />)
  return (
    <Section title="작업">
      {rows(shown)}
      {more.length > 0 && <Fold icon={<Icon name="more" size={14} />} label={`${more.length}개 더 보기`}>{rows(more)}</Fold>}
      {finished.length > 0 && <Fold icon={<Icon name="check" size={14} />} label={`오늘 끝난 일 ${finished.length}개`}>{rows(finished)}</Fold>}
    </Section>
  )
}

function WorkItem({ row, now, onOpenSession }: { row: WorkRow; now: number; onOpenSession: (id: string) => void }) {
  const project = useProjects((state) => state.list.find((item) => row.kind === 'peter' && item.project.name === row.place)?.project)
  const active = row.state === 'waiting' || row.state === 'running'
  const time = row.at === null ? '' : active ? elapsed(row.at, now) : clock(row.at)
  const content = (
    <>
      <span className="pt-mark">
        {row.kind === 'coding' ? (
          <span className="pt-tile"><Icon name="terminal" size={14} /></span>
        ) : project ? (
          <ProjectIcon project={project} size={24} />
        ) : (
          <img src="/favicon.svg" width={24} height={24} alt="" />
        )}
      </span>
      <span className="pt-main">
        <span>{row.title}</span>
        <small data-state={row.state}>
          {row.state === 'interrupted' ? <Icon name="alert" size={13} /> : active && <i className="pt-dot" />}
          {row.label && <span><em>{row.label}</em> · </span>}
          <span className="pt-place">{row.place}</span>
          {row.kind === 'coding' && row.suffix && <span> · {row.suffix}</span>}
        </small>
      </span>
      {time && <time>{time}</time>}
    </>
  )
  return (
    <li>
      {row.kind === 'coding' ? (
        <div className="pt-row" title={`${row.tool === 'claude' ? 'Claude Code' : 'Codex'} · ${row.title}`}>{content}</div>
      ) : (
        <button type="button" className="pt-row" title={row.title} onClick={() => onOpenSession(row.session)}>{content}</button>
      )}
    </li>
  )
}

function LineRow({ line, onOpen }: { line: Line; onOpen: (href: string) => void }) {
  return (
    <li>
      <button type="button" className="pt-row" onClick={() => onOpen(line.href)}>
        <span className="pt-mark"><Icon name={LINE_ICON[line.kind]} size={17} /></span>
        <span className="pt-main">
          <span>{line.title}</span>
          {line.detail && <small>{line.detail}</small>}
        </span>
      </button>
    </li>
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
      showToast(`답을 보내지 못했습니다: ${cause instanceof Error ? cause.message : String(cause)}`, 'error')
    }
  }
  return (
    <li className="pt-ask">
      <button type="button" className="pt-open" title="대화 열기" onClick={() => onOpenSession(ask.session)}>
        <small>{ask.project_name || ask.title}</small>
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
