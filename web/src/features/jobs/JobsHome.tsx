import { useState } from 'react'
import { postJson } from '../../shared/api/http'
import { showToast } from '../../shared/ui/toastStore'
import { ApplicationPicker } from '../mail/JobsMail'
import { act, link, type Run } from '../mail/actions'
import type { Suggestion } from '../mail/model'
import {
  day,
  resumeName,
  siteLabel,
  whenLabel,
  type Application,
  type Ask,
  type DoneItem,
  type Overview,
  type Site,
  type Status,
  type Tab,
} from './model'

interface Props {
  data: Overview
  /** 메일에서 찾아 아직 묻고 있는 구직 제안. */
  mail: Suggestion[]
  run: Run
  runMail: Run
  onGo: (tab: Tab, status?: Status | null) => void
  onOpen: (item: Application) => void
  onOpenMail: (item: Suggestion) => void
  onLogin: (site: Site) => void
  onApply: (item: Application) => void
}

/** 질문 하나: 메일 제안이거나 규칙으로 만든 질문. */
type Question = { mail: Suggestion } | { ask: Ask }

const SILENT_DAYS = 14

/** 구직 홈: Peter가 묻는 것 한 장, Peter가 한 일, 다음에 물을 것, 진행 중인 지원. */
export function JobsHome({ data, mail, run, runMail, onGo, onOpen, onOpenMail, onLogin, onApply }: Props) {
  const questions: Question[] = [...mail.map((item) => ({ mail: item })), ...data.asks.map((ask) => ({ ask }))]
  const first = questions[0]
  const by = new Map(data.applications.map((item) => [item.id, item]))
  return (
    <div className="jb-home">
      <div className="jb-col">
        <h2 className="jb-h">
          Peter가 물어봐요{questions.length > 1 && <em>{questions.length}개 남음</em>}
        </h2>
        {!first ? (
          <p className="jb-calm">지금 물어볼 것이 없어요. 바뀌는 것이 생기면 먼저 알려 드릴게요.</p>
        ) : 'mail' in first ? (
          <MailCard key={`mail-${first.mail.id}`} item={first.mail} stacked={questions.length > 1} data={data} run={runMail} onOpen={onOpenMail} />
        ) : (
          <AskCard key={first.ask.key} ask={first.ask} stacked={questions.length > 1} item={first.ask.application_id === null ? null : (by.get(first.ask.application_id) ?? null)} run={run} onLogin={onLogin} onApply={onApply} />
        )}

        <Done items={data.done} today={data.today} run={run} />

        {(questions.length > 1 || data.upcoming.length > 0) && (
          <section>
            <h2 className="jb-h">다음에 물어볼 것</h2>
            <ul className="jb-group">
              {questions.slice(1, 3).map((question) => (
                <li key={'mail' in question ? `mail-${question.mail.id}` : question.ask.key} className="jb-row">
                  <span className="tk-dot" data-tone="wait" aria-hidden="true" />
                  <p>{'mail' in question ? mailLine(question.mail) : question.ask.title}</p>
                  <small>이어서</small>
                </li>
              ))}
              {data.upcoming.slice(0, 4).map((ask) => (
                <li key={ask.key} className="jb-row">
                  <span className="tk-dot" aria-hidden="true" />
                  <p>{ask.title}</p>
                  <small>{whenLabel(ask.when, data.today)}</small>
                </li>
              ))}
            </ul>
          </section>
        )}
      </div>

      <div className="jb-col">
        <h2 className="jb-h">진행 중</h2>
        <Pipeline data={data} onGo={onGo} />
        <Active data={data} onOpen={onOpen} onGo={onGo} />
        <ul className="jb-group">
          <li>
            <button type="button" className="jb-row" onClick={() => onGo('resume')}>
              <p>이력서</p>
              <small>{resumeLine(data)}</small>
              <span className="jb-more" aria-hidden="true">›</span>
            </button>
          </li>
        </ul>
      </div>
    </div>
  )
}

function Stack({ stacked, children }: { stacked: boolean; children: React.ReactNode }) {
  return (
    <div className="jb-stack" data-stacked={stacked || undefined}>
      {children}
    </div>
  )
}

function MailCard({ item, stacked, data, run, onOpen }: { item: Suggestion; stacked: boolean; data: Overview; run: Run; onOpen: (item: Suggestion) => void }) {
  const both = item.actions.includes('both')
  return (
    <Stack stacked={stacked}>
      <article className="jb-ask" aria-label="Peter의 질문">
        <p className="jb-who">
          <span className="jb-p" aria-hidden="true">P</span>메일에서 찾음{item.received_at ? ` · ${whenLabel(item.received_at, data.today)}` : ''}
        </p>
        <h3>{mailLine(item)}</h3>
        <p className="jb-quote">“{item.subject}”</p>
        <div className="jb-acts">
          {item.application_id === null ? (
            <>
              <ApplicationPicker label="지원 고르기" applications={data.applications} onPick={(id) => void link(run, item, id)} />
              <button type="button" onClick={() => void act(run, item, 'ignore')}>
                무시
              </button>
            </>
          ) : (
            <>
              <button type="button" className="jb-primary" onClick={() => void act(run, item, both ? 'both' : 'apply')}>
                {both ? '바꾸고 일정 넣기' : '그렇게 바꾸기'}
              </button>
              {both && (
                <button type="button" onClick={() => void act(run, item, 'apply')}>
                  상태만
                </button>
              )}
              <button type="button" className="jb-quiet" onClick={() => void act(run, item, 'reject')}>
                아니에요
              </button>
            </>
          )}
          <button type="button" className="jb-quiet jb-end" onClick={() => onOpen(item)}>
            메일 보기
          </button>
        </div>
      </article>
    </Stack>
  )
}

const STATUS_WORD: Record<string, string> = { passed: '서류통과', interview: '면접', rejected: '탈락', applied: '지원함' }

const mailLine = (item: Suggestion): string =>
  item.application_id === null ? `${item.sender}의 메일이 어느 지원 것인지 모르겠어요. 골라 주세요.` : question(item)

function question(item: Suggestion): string {
  const who = item.company ?? item.sender
  const to = item.after ? STATUS_WORD[item.after] ?? item.after : null
  if (item.kind === 'interview' && item.datetime) {
    const at = item.datetime.replace(/^\d{4}-(\d{2})-(\d{2})/, (_, m: string, d: string) => `${Number(m)}월 ${Number(d)}일`)
    return `${who}에서 면접 안내가 왔어요. ${to && item.before !== item.after ? `${to}으로 바꾸고 ` : ''}${at} 일정을 넣을까요?`
  }
  if (to && item.before !== item.after) return `${who} 메일을 보니 ${to} 같아요. 상태를 바꿀까요?`
  return `${who}에서 메일이 왔어요. 기록에 남길까요?`
}

function AskCard({ ask, stacked, item, run, onLogin, onApply }: { ask: Ask; stacked: boolean; item: Application | null; run: Run; onLogin: (site: Site) => void; onApply: (item: Application) => void }) {
  const [editing, setEditing] = useState(false)
  const [text, setText] = useState(ask.draft ?? '')
  const answer = (choice: string, note?: string) =>
    run(async () => {
      showToast((await postJson<string>(`/api/jobs/asks/${encodeURIComponent(ask.key)}`, { choice, text: note })) ?? '알겠어요')
    }).then(() => undefined)
  const press = (choice: string) => {
    if (choice === 'login' && ask.site) return onLogin(ask.site)
    if (choice === 'edit') return setEditing(true)
    if (choice === 'apply' && item) onApply(item)
    void answer(choice, choice === 'save' ? (ask.draft ?? undefined) : undefined)
  }
  return (
    <Stack stacked={stacked}>
      <article className="jb-ask" aria-label="Peter의 질문">
        <p className="jb-who">
          <span className="jb-p" aria-hidden="true">P</span>
          {WHO[ask.kind]}
        </p>
        <h3>{ask.title}</h3>
        {editing ? (
          <textarea aria-label="바뀐 점" value={text} rows={2} onChange={(event) => setText(event.target.value)} />
        ) : (
          ask.body && <p className="jb-quote">{ask.body}</p>
        )}
        <div className="jb-acts">
          {editing ? (
            <>
              <button type="button" className="jb-primary" disabled={!text.trim()} onClick={() => void answer('save', text)}>
                적기
              </button>
              <button type="button" className="jb-quiet" onClick={() => setEditing(false)}>
                취소
              </button>
            </>
          ) : (
            ask.choices.map((choice) => (
              <button key={choice.id} type="button" className={choice.primary ? 'jb-primary' : choice.id === 'later' ? 'jb-quiet' : undefined} onClick={() => press(choice.id)}>
                {choice.label}
              </button>
            ))
          )}
        </div>
      </article>
    </Stack>
  )
}

const WHO: Record<Ask['kind'], string> = {
  login: '사이트 맞추기',
  deadline: '마감이 가까운 후보',
  silent: '답이 없는 지원',
  note: '새 이력서',
  site: '사이트에 올린 이력서',
  insight: '주간 반응 분석',
}

const ACTOR: Record<DoneItem['actor'], string> = { sync: '사이트', gmail: '메일', peter: 'Peter' }

function Done({ items, today, run }: { items: DoneItem[]; today: string; run: Run }) {
  // 메일로 바꾼 상태 줄과 같은 때의 "메일: …" 줄은 하나만 보인다.
  const shown = items.filter(
    (item) => !(item.text.startsWith('메일:') && items.some((other) => other !== item && other.application_id === item.application_id && other.at === item.at && other.text.includes('→'))),
  )
  if (shown.length === 0) return null
  return (
    <section>
      <h2 className="jb-h">
        Peter가 한 일<em>최근</em>
      </h2>
      <ul className="jb-group">
        {shown.slice(0, 6).map((item, index) => (
          <li key={`${item.at}-${index}`} className="jb-row">
            <span className="tk-dot" data-tone={item.actor === 'peter' ? undefined : 'ok'} aria-hidden="true" />
            <p>
              {item.company && !item.text.startsWith(item.company) && <b>{item.company} </b>}
              {item.text.replace(/^메일: /, '')}
              <i> · {ACTOR[item.actor]}</i>
            </p>
            <small>{whenLabel(item.at, today)}</small>
            {item.undo && item.application_id !== null && (
              <button type="button" className="jb-undo" onClick={() => void run(() => postJson(`/api/jobs/applications/${item.application_id}/undo`), '되돌렸어요')}>
                되돌리기
              </button>
            )}
          </li>
        ))}
      </ul>
    </section>
  )
}

const PIPE: { id: Status; label: string }[] = [
  { id: 'applied', label: '지원함' },
  { id: 'passed', label: '서류통과' },
  { id: 'interview', label: '면접' },
  { id: 'rejected', label: '탈락' },
]

function Pipeline({ data, onGo }: { data: Overview; onGo: (tab: Tab, status?: Status | null) => void }) {
  return (
    <div className="jb-pipe">
      {PIPE.map((item) => (
        <button key={item.id} type="button" data-zero={data.counts[item.id] === 0 || undefined} onClick={() => onGo('list', item.id)}>
          <span>{item.label}</span>
          <strong>{data.counts[item.id]}</strong>
        </button>
      ))}
    </div>
  )
}

const RANK: Partial<Record<Status, number>> = { interview: 0, passed: 1, applied: 2 }

function Active({ data, onOpen, onGo }: { data: Overview; onOpen: (item: Application) => void; onGo: (tab: Tab, status?: Status | null) => void }) {
  const moving = data.applications
    .filter((item) => RANK[item.status] !== undefined)
    .sort((a, b) => (RANK[a.status] ?? 9) - (RANK[b.status] ?? 9) || (b.applied_at ?? '').localeCompare(a.applied_at ?? ''))
  const candidates = data.counts.candidate
  return (
    <ul className="jb-group">
      {moving.slice(0, 5).map((item) => (
        <li key={item.id}>
          <button type="button" className="jb-row" onClick={() => onOpen(item)}>
            <p>
              <b>{item.company}</b>
              {item.title && <i> {item.title}</i>}
            </p>
            <Tag item={item} today={data.today} />
          </button>
        </li>
      ))}
      {candidates > 0 && (
        <li>
          <button type="button" className="jb-row" onClick={() => onGo('list', 'candidate')}>
            <p>후보 {candidates}곳</p>
            <span className="jb-more" aria-hidden="true">›</span>
          </button>
        </li>
      )}
      <li>
        <button type="button" className="jb-row jb-all" onClick={() => onGo('list')}>
          <p>전체 {data.applications.length}곳 보기</p>
          <span className="jb-more" aria-hidden="true">›</span>
        </button>
      </li>
    </ul>
  )
}

function Tag({ item, today }: { item: Application; today: string }) {
  if (item.status === 'interview') return <span className="jb-tag" data-tone="ok">면접</span>
  if (item.status === 'passed') return <span className="jb-tag">서류통과</span>
  const days = item.applied_at ? Math.round((Date.parse(today) - Date.parse(item.applied_at)) / 86_400_000) : null
  if (days !== null && days >= SILENT_DAYS) return <span className="jb-tag" data-tone="wait">{days}일째</span>
  const at = day(item.applied_at, today)
  return at ? <small>{at} 지원</small> : null
}

function resumeLine(data: Overview): string {
  const base = resumeName(data.resumes.find((item) => item.current), data.today)
  if (!base) return '폴더를 정해 주세요'
  const stale = data.sites.filter((row) => row.state === 'stale').map((row) => siteLabel(row.site))
  return stale.length > 0 ? `${base} · ${stale.join('·')} 갱신 필요` : `${base} · 사이트 최신`
}
