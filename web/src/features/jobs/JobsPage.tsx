import { useCallback, useMemo, useState, type ReactNode } from 'react'
import { patchJson, postJson, putJson } from '../../shared/api/http'
import { usePolled } from '../../shared/api/usePolled'
import { useNarrowScreen } from '../../shared/platform/viewport'
import { Icon } from '../../shared/ui/icons'
import { SideRow } from '../../shared/ui/SideRow'
import { showToast } from '../../shared/ui/toastStore'
import { JobsMail } from '../mail/JobsMail'
import { MailSide } from '../mail/MailSide'
import { waiting, type Suggestion } from '../mail/model'
import { PageTalk, type TalkKind } from '../talk/PageTalk'
import { usePaneHistory } from '../talk/usePaneHistory'
import '../tokens/tokens.css'
import { AddDialog } from './AddDialog'
import { BrowserSide } from './BrowserSide'
import { DetailSide } from './DetailSide'
import {
  STATUSES,
  TABS,
  day,
  daysLeft,
  leftLabel,
  resumeName,
  siteLabel,
  splitContext,
  statusLabel,
  syncSummary,
  withContext,
  type Application,
  type Group,
  type Overview,
  type Site,
  type SiteSync,
  type Status,
  TALK_KEY,
  type Tab,
} from './model'
import './jobs.css'

const POLL_MS = 20_000
const TAB_KEY = 'peter.jobs.tab'

const TALK: TalkKind = {
  api: 'jobs',
  storageKey: TALK_KEY,
  title: '구직 대화',
  intro: '공고를 찾아 이력서와 견주고, 지원 기록을 정리해요. 동의 체크와 제출은 직접 합니다.',
  suggestions: ['리멤버에서 풀스택 공고를 찾아 맞는 곳만 후보에 넣어줘', '후보들의 적합도를 견줘줘', '지금까지 반응을 정리해줘'],
  placeholder: '공고를 찾거나 기록을 고쳐 달라고 해보세요',
  busy: { jobs_read: '지원 기록을 읽는 중…', jobs_site: '구직 사이트를 읽는 중…', jobs_write: '기록을 고치는 중…' },
  auto: { label: 'Gemini 자동', note: '기본. 정리는 Hydrogen, 상담은 Neon' },
  privacy: '고른 모델의 회사로 질문과 공고, 이력서 글이 전송돼요. 이름·전화·이메일은 빼고 보내요.',
  split: splitContext,
}

/** 내장 브라우저가 연 곳. `id`가 없으면 로그인 화면이다. */
type Browsing = { site: Site; id: number | null }

function storedTab(): Tab {
  const value = localStorage.getItem(TAB_KEY)
  return TABS.some((item) => item.id === value) ? (value as Tab) : 'status'
}

const reason = (cause: unknown): string => (cause instanceof Error ? cause.message : String(cause))

/** 구직: 지원 기록 하나를 원본으로 두고, 사이트 네 곳의 지원 현황을 맞추고, 오른쪽 대화로 공고를 찾는다. */
export function JobsPage() {
  const view = usePolled<Overview>('/api/jobs', { intervalMs: POLL_MS, errorLabel: '지원 기록을 불러올 수 없습니다' })
  const { data, refresh } = view
  const [tab, setTab] = useState<Tab>(storedTab)
  const [filter, setFilter] = useState<Status | null>(null)
  const found = usePolled<Suggestion[]>('/api/mail/suggestions?state=suggested', { intervalMs: POLL_MS })
  const done = usePolled<Suggestion[]>('/api/mail/suggestions?state=applied', { intervalMs: 60_000 })
  const jobsOnly = (list: Suggestion[] | null) => (Array.isArray(list) ? list.filter((item) => item.target === 'jobs') : [])
  const suggestions = jobsOnly(found.data)
  const applied = jobsOnly(done.data)
  const [mail, setMail] = useState<number | null>(null)
  const shownMail = [...suggestions, ...applied].find((item) => item.id === mail) ?? null
  // 상세·브라우저·대화는 저마다 여닫고 나란히 놓인다.
  const [detail, setDetail] = useState<number | null>(null)
  const [talking, setTalking] = useState(false)
  const [browsing, setBrowsing] = useState<Browsing | null>(null)
  const narrow = useNarrowScreen()
  const [about, setAbout] = useState<number | null>(null)
  const [request, setRequest] = useState<string | null>(null)
  const [syncing, setSyncing] = useState(false)
  const [adding, setAdding] = useState(false)
  const closeTalk = useCallback(() => setTalking(false), [])
  const closeAll = useCallback(() => {
    setDetail(null)
    setBrowsing(null)
    setTalking(false)
    setMail(null)
  }, [])
  usePaneHistory(detail !== null || browsing !== null || talking || (mail !== null && !narrow), closeAll)
  /** 휴대폰에서는 칸이 화면을 다 덮으므로 다른 칸을 닫고 연다. */
  const alone = () => {
    if (narrow) closeAll()
  }
  const openTalk = () => {
    alone()
    setTalking(true)
  }
  const open = (item: Application) => {
    alone()
    setDetail(item.id)
  }
  const browse = (next: Browsing) => {
    alone()
    setBrowsing(next)
  }

  const openMail = (item: Suggestion) => {
    alone()
    setMail(item.id)
  }
  const find = (id: number | null) => data?.applications.find((item) => item.id === id) ?? null
  const picked = find(about)

  const go = (next: Tab, status: Status | null = null) => {
    setTab(next)
    setFilter(status)
    localStorage.setItem(TAB_KEY, next)
  }

  /** 서버에 시키고 화면을 다시 읽는다. 실패하면 알리고 `false`. */
  const run = useCallback(
    async (job: () => Promise<unknown>, done?: string) => {
      try {
        await job()
        await refresh()
        if (done) showToast(done)
        return true
      } catch (cause) {
        showToast(reason(cause), 'error')
        return false
      }
    },
    [refresh],
  )

  /** 제안을 처리한 뒤에는 메일 목록도 다시 읽는다. */
  const runMail = async (job: () => Promise<unknown>, message?: string) => {
    const ok = await run(job, message)
    await Promise.all([found.refresh(), done.refresh()])
    return ok
  }

  const sync = async () => {
    setSyncing(true)
    await run(async () => {
      const results = (await postJson<SiteSync[]>('/api/jobs/sync', {})) ?? []
      showToast(syncSummary(results))
    })
    setSyncing(false)
  }

  const login = (site: Site) => void run(() => postJson(`/api/jobs/sites/${site}/login`)).then((ok) => ok && browse({ site, id: null }))
  const openPosting = (item: Application) =>
    void run(() => postJson(`/api/jobs/applications/${item.id}/open`)).then((ok) => {
      if (!ok) return
      setAbout(item.id)
      browse({ site: item.site, id: item.id })
    })

  const ask = (text: string, item: Application | null = null) => {
    setAbout(item?.id ?? null)
    setRequest(text)
    openTalk()
  }
  const unpick = useCallback(() => setAbout(null), [])
  const sent = useCallback(() => setRequest(null), [])
  const wrap = useCallback((text: string) => withContext(text, tab, picked), [tab, picked])

  const shown = find(detail)

  return (
    <SideRow className="tk-page jb-page">
      <div className="tk panes-main">
        <header className="tk-head">
          <h1>구직</h1>
          <div className="tk-seg" role="group" aria-label="보기">
            {TABS.map((item) => (
              <button key={item.id} type="button" aria-pressed={item.id === tab} onClick={() => go(item.id)}>
                {item.label}
              </button>
            ))}
          </div>
          <div className="tk-actions">
            <button type="button" className="jb-sync" aria-label="지금 상태 동기화" disabled={syncing} onClick={() => void sync()} title={data?.synced_at ? `마지막 동기화 ${data.synced_at}` : '아직 동기화하지 않음'}>
              <Icon name="rotate" size={15} />
              <span>{syncing ? '읽는 중…' : '지금 상태 동기화'}</span>
            </button>
            <button type="button" className="tk-icon" aria-label="공고 추가" title="공고 추가" onClick={() => setAdding(true)}>
              <Icon name="plus" size={18} />
            </button>
            <button type="button" className="tk-icon tk-talk-toggle" aria-label="구직 대화" title="구직 대화" aria-pressed={talking} onClick={() => (talking ? closeTalk() : openTalk())}>
              <Icon name="chat" size={18} />
            </button>
          </div>
        </header>
        {view.error && <p className="hint error">{view.error}</p>}
        <div className="tk-body">
          {!data && !view.error && <p className="tk-empty">불러오는 중…</p>}
          {data && tab === 'status' && (
            <StatusTab data={data} onGo={go} onOpen={open} onLogin={login} pending={waiting(suggestions)}>
              <JobsMail suggestions={suggestions} applied={applied} applications={data.applications} selected={shownMail?.id ?? null} run={runMail} onOpen={openMail} />
            </StatusTab>
          )}
          {data && tab === 'list' && <ListTab data={data} filter={filter} onFilter={setFilter} selected={shown?.id ?? null} onOpen={open} />}
          {data && tab === 'resume' && <ResumeTab data={data} run={run} />}
        </div>
        {!talking && (
          <button type="button" className="tk-ask" onClick={openTalk}>
            <Icon name="chat" size={18} />
            구직에 대해 시키기
          </button>
        )}
      </div>
      {browsing && <BrowserSide site={browsing.site} item={find(browsing.id)} syncing={syncing} onSync={() => void sync().then(() => setBrowsing(null))} run={run} onClose={() => setBrowsing(null)} />}
      {shown && data && (
        <DetailSide key={shown.id} item={shown} data={data} run={run} onAsk={ask} onApply={() => openPosting(shown)} onClose={() => setDetail(null)} />
      )}
      {shownMail && data && <MailSide key={shownMail.id} item={shownMail} applications={data.applications} narrow={narrow} run={runMail} onClose={() => setMail(null)} />}
      {talking && <PageTalk kind={TALK} picked={picked?.company ?? null} wrap={wrap} onUnpick={unpick} request={request} onRequestSent={sent} onClose={closeTalk} />}
      {adding && data && <AddDialog onClose={() => setAdding(false)} onAdded={(item) => void refresh().then(() => open(item))} />}
    </SideRow>
  )
}

// ── 현황 ──

interface StatusProps {
  data: Overview
  onGo: (tab: Tab, status?: Status | null) => void
  onOpen: (item: Application) => void
  onLogin: (site: Site) => void
  /** 메일에서 찾아 반영을 기다리는 수. */
  pending: Partial<Record<Status, number>>
  children: ReactNode
}

function StatusTab({ data, onGo, onOpen, onLogin, pending, children }: StatusProps) {
  const by = new Map(data.applications.map((item) => [item.id, item]))
  const closing = data.closing.map((id) => by.get(id)).filter((item): item is Application => item !== undefined)
  const names = (ids: number[]) => {
    const list = ids.map((id) => by.get(id)?.company).filter(Boolean)
    return list.length > 4 ? `${list.slice(0, 4).join(', ')} 외 ${list.length - 4}곳` : list.join(', ')
  }
  const trouble = (data.last_sync ?? []).filter((result) => result.state !== 'ok')
  const open = data.insights.filter((item) => item.state === 'open')
  const quiet = data.silent.length + data.soon_silent.length + trouble.length + open.length === 0 && data.synced_at !== null
  return (
    <>
      <div className="tk-kpis jb-kpis">
        {STATUSES.map((item) => (
          <button key={item.id} type="button" className="tk-kpi" data-zero={data.counts[item.id] === 0 || undefined} onClick={() => onGo('list', item.id)}>
            <span>{item.label}</span>
            <strong>{data.counts[item.id]}</strong>
            {pending[item.id] ? <em className="ml-waiting">+{pending[item.id]} 대기</em> : null}
          </button>
        ))}
      </div>

      {children}

      <section className="tk-sec">
        <h2>지금 볼 것</h2>
        {quiet && <p className="jb-none">지금 챙길 것이 없습니다.</p>}
        <div className="tk-insights">
          {data.synced_at === null && trouble.length === 0 && <Note text="아직 사이트와 맞춰 보지 않았습니다" detail="네 사이트에 로그인해 두고 위의 동기화를 누르면 지원일과 상태가 채워집니다" />}
          {trouble.map((result) => (
            <Note key={result.site} text={`${siteLabel(result.site)}: ${result.message ?? '읽지 못했습니다'}`}>
              {result.state === 'login' && (
                <button type="button" className="tk-ask-chip" onClick={() => onLogin(result.site)}>
                  로그인 열기
                </button>
              )}
            </Note>
          ))}
          {data.silent.length > 0 && (
            <Note text={`${data.silent.length}곳이 2주 넘게 답이 없습니다`} detail={names(data.silent)}>
              <button type="button" className="tk-ask-chip" onClick={() => onGo('list', 'applied')}>
                보기
              </button>
            </Note>
          )}
          {data.soon_silent.length > 0 && (
            <Note text={`${data.soon_silent.length}곳이 사흘 안에 응답 없이 2주가 됩니다`} detail={names(data.soon_silent)}>
              <button type="button" className="tk-ask-chip" onClick={() => onGo('list', 'applied')}>
                보기
              </button>
            </Note>
          )}
          {open.map((item) => (
            <Note key={item.id} tone="ok" text={item.suggestion} detail={item.body}>
              <button type="button" className="tk-ask-chip" onClick={() => onGo('resume')}>
                보기
              </button>
            </Note>
          ))}
        </div>
      </section>

      <section className="tk-sec">
        <h2>마감이 가까운 후보</h2>
        {closing.length === 0 ? (
          <p className="jb-none">2주 안에 마감하는 후보가 없습니다.</p>
        ) : (
          <table className="tk-table">
            <tbody>
              {closing.map((item) => (
                <tr key={item.id} onClick={() => onOpen(item)}>
                  <td>
                    <button type="button" className="tk-name">
                      {item.company}
                    </button>
                  </td>
                  <td className="tk-left tk-muted tk-hide-p">{item.title ?? ''}</td>
                  <td className="tk-left tk-muted">{siteLabel(item.site)}</td>
                  <td className="tk-muted">{item.fit === null ? '' : `적합 ${item.fit}`}</td>
                  <td>
                    <Due item={item} today={data.today} />
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </section>

      <section className="tk-sec">
        <h2>
          사이트별 이력서<span>기준: {resumeName(data.resumes.find((item) => item.current), data.today) ?? '없음'}</span>
        </h2>
        <table className="tk-table">
          <tbody>
            {data.sites.map((row) => (
              <tr key={row.site} onClick={() => onGo('resume')}>
                <td>{siteLabel(row.site)}</td>
                <td className="tk-left">{resumeName(data.resumes.find((item) => item.id === row.resume), data.today) ?? <span className="tk-muted">버전 확인 전</span>}</td>
                <td className="tk-muted">{row.modified_at ? `수정 ${day(row.modified_at, data.today)}` : ''}</td>
                <td className={row.state === 'stale' ? 'tk-warn' : 'tk-muted'}>{row.state === 'ok' ? '최신' : row.state === 'stale' ? '갱신 필요' : ''}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>
    </>
  )
}

function Note({ text, detail, tone = 'wait', children }: { text: string; detail?: string; tone?: string; children?: ReactNode }) {
  return (
    <div className="tk-ins">
      <span className="tk-dot" data-tone={tone} aria-hidden="true" />
      <p>
        {text}
        {detail && <small>{detail}</small>}
      </p>
      {children}
    </div>
  )
}

function Due({ item, today }: { item: Application; today: string }) {
  const left = daysLeft(item.deadline, today)
  if (item.draft) return <span className="tk-muted">임시저장</span>
  if (left === null) return <span className="tk-muted">상시</span>
  return <span className={left <= 3 ? 'tk-warn' : undefined}>{leftLabel(left)}</span>
}

// ── 지원 ──

interface ListProps {
  data: Overview
  filter: Status | null
  onFilter: (status: Status | null) => void
  selected: number | null
  onOpen: (item: Application) => void
}

function ListTab({ data, filter, onFilter, selected, onOpen }: ListProps) {
  const rows = useMemo(() => (filter ? data.applications.filter((item) => item.status === filter) : data.applications), [data, filter])
  const used = STATUSES.filter((item) => data.counts[item.id] > 0 || item.id === filter)
  return (
    <>
      <div className="jb-filter" role="group" aria-label="상태">
        <button type="button" aria-pressed={filter === null} onClick={() => onFilter(null)}>
          전체 {data.applications.length}
        </button>
        {used.map((item) => (
          <button key={item.id} type="button" aria-pressed={filter === item.id} onClick={() => onFilter(item.id)}>
            {item.label} {data.counts[item.id]}
          </button>
        ))}
      </div>
      {rows.length === 0 ? (
        <p className="tk-empty">{filter ? `${statusLabel(filter)} 기록이 없습니다.` : '아직 지원 기록이 없습니다. 위의 + 로 공고 주소를 넣거나, 구직 대화에서 찾아 달라고 하세요.'}</p>
      ) : (
        <table className="tk-table">
          <thead>
            <tr>
              <th>회사</th>
              <th className="tk-left tk-hide-p">직무</th>
              <th className="tk-left">사이트</th>
              <th className="tk-left">상태</th>
              <th>지원일·마감</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((item) => (
              <tr key={item.id} className={item.id === selected ? 'pick' : undefined} onClick={() => onOpen(item)}>
                <td>
                  <button type="button" className="tk-name">
                    {item.company}
                  </button>
                </td>
                <td className="tk-left tk-muted tk-hide-p">
                  <span className="jb-title">{item.title ?? '확인 전'}</span>
                </td>
                <td className="tk-left tk-muted">{siteLabel(item.site)}</td>
                <td className="tk-left">{statusLabel(item.status)}</td>
                <td>{item.status === 'candidate' ? <Due item={item} today={data.today} /> : (day(item.applied_at, data.today) ?? <span className="tk-muted">확인 전</span>)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </>
  )
}

// ── 이력서 ──

function ResumeTab({ data, run }: { data: Overview; run: (job: () => Promise<unknown>, done?: string) => Promise<boolean> }) {
  const { stats, today } = data
  const open = data.insights.filter((item) => item.state === 'open')
  const past = data.insights.filter((item) => item.state !== 'open')
  const base = data.resumes.find((item) => item.current)
  const [all, setAll] = useState(false)
  const versions = all ? data.resumes : data.resumes.filter((item, index) => index < 4 || item.current || item.applications > 0)
  return (
    <>
      <section className="tk-sec">
        <h2>
          사이트에 올린 이력서<span>기준: {resumeName(base, today) ?? '없음'}</span>
        </h2>
        {data.sites.map((row) => (
          <div key={row.site} className="jb-check">
            <span className="tk-dot" data-tone={row.state === 'ok' ? 'ok' : row.state === 'stale' ? 'wait' : undefined} aria-hidden="true" />
            <p>
              {siteLabel(row.site)}
              <small>
                {row.state === 'ok' ? '기준과 같음' : row.state === 'stale' ? '기준 이력서로 갱신하세요' : '올린 버전을 골라 주세요'}
                {row.modified_at ? ` · 사이트 수정일 ${day(row.modified_at, today)}` : ''}
              </small>
            </p>
            <select
              aria-label={`${siteLabel(row.site)}에 올린 버전`}
              value={row.resume ?? ''}
              onChange={(event) => void run(() => putJson(`/api/jobs/sites/${row.site}/resume`, { resume: Number(event.target.value) }), `${siteLabel(row.site)} 이력서를 적었습니다`)}
            >
              <option value="" disabled>
                확인 전
              </option>
              {data.resumes.map((item) => (
                <option key={item.id} value={item.id}>
                  {resumeName(item, today)}
                </option>
              ))}
            </select>
          </div>
        ))}
      </section>

      <section className="tk-sec">
        <h2>버전</h2>
        {data.resumes.length === 0 ? (
          <p className="jb-none">아래 폴더에서 이름에 ‘이력서’가 들어간 PDF를 찾습니다.</p>
        ) : (
          <table className="tk-table jb-versions">
            <thead>
              <tr>
                <th>이력서</th>
                <th className="tk-left tk-hide-p">바뀐 점</th>
                <th>지원</th>
                <th>통과</th>
                <th aria-label="기준" />
              </tr>
            </thead>
            <tbody>
              {versions.map((item) => (
                <tr key={item.id} title={item.name}>
                  <td>{resumeName(item, today)}</td>
                  <td className="tk-left tk-hide-p">
                    <input
                      defaultValue={item.note ?? ''}
                      placeholder="바뀐 점 적기"
                      aria-label={`${item.label} 바뀐 점`}
                      onBlur={(event) => {
                        const note = event.target.value.trim()
                        if (note !== (item.note ?? '')) void run(() => patchJson(`/api/jobs/resumes/${item.id}`, { note }))
                      }}
                    />
                  </td>
                  <td>{item.applications || <span className="tk-muted">0</span>}</td>
                  <td>{item.replies || <span className="tk-muted">0</span>}</td>
                  <td>
                    {item.current ? (
                      <span className="tk-muted">기준</span>
                    ) : (
                      <button type="button" className="tk-ask-chip jb-show" onClick={() => void run(() => patchJson(`/api/jobs/resumes/${item.id}`, { current: true }), '기준 이력서를 바꿨습니다')}>
                        기준으로
                      </button>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
        {versions.length < data.resumes.length && (
          <button type="button" className="jb-quiet" onClick={() => setAll(true)}>
            나머지 {data.resumes.length - versions.length}개 보기
          </button>
        )}
        <label className="jb-folder">
          이력서 폴더
          <input
            key={data.resume_dir ?? ''}
            defaultValue={data.resume_dir ?? ''}
            placeholder="이력서 PDF가 있는 폴더 경로"
            onBlur={(event) => {
              const folder = event.target.value.trim()
              if (folder && folder !== data.resume_dir) void run(() => postJson('/api/jobs/resumes/scan', { folder }), '이력서 폴더를 읽었습니다')
            }}
          />
        </label>
      </section>

      <section className="tk-sec">
        <h2>
          반응 분석<span>매주 월요일 9시</span>
        </h2>
        {open.map((item) => (
          <div key={item.id} className="tk-card jb-insight">
            <p>{item.suggestion}</p>
            <small>{item.body}</small>
            <div>
              <button type="button" onClick={() => void run(() => patchJson(`/api/jobs/insights/${item.id}`, { state: 'done' }))}>
                반영했음
              </button>
              <button type="button" className="jb-quiet" onClick={() => void run(() => patchJson(`/api/jobs/insights/${item.id}`, { state: 'skipped' }))}>
                넘기기
              </button>
            </div>
          </div>
        ))}
        {stats.enough ? (
          <>
            <Reactions title="직무" groups={stats.by_role} />
            <Reactions title="규모" groups={stats.by_size} />
            <Reactions title="이력서" groups={stats.by_resume} />
          </>
        ) : (
          <p className="jb-none">
            {stats.results < stats.needed
              ? `결과가 ${stats.results}건이라 아직 비교하지 않습니다. ${stats.needed}건이 모이면 직무·규모·이력서 버전별로 나눠 봅니다.`
              : '아직 통과나 탈락 답이 없어 비교하지 않습니다.'}
          </p>
        )}
        {past.length > 0 && (
          <p className="jb-none">
            지난 제안 {past.length}건 중 {past.filter((item) => item.state === 'done').length}건 반영
          </p>
        )}
      </section>
    </>
  )
}

function Reactions({ title, groups }: { title: string; groups: Group[] }) {
  return (
    <table className="tk-table jb-reactions">
      <thead>
        <tr>
          <th>{title}</th>
          <th>지원</th>
          <th>통과</th>
          <th>탈락</th>
          <th>무응답</th>
        </tr>
      </thead>
      <tbody>
        {groups.map((group) => (
          <tr key={group.name}>
            <td>{group.name}</td>
            <td>{group.applied}</td>
            <td>{group.passed}</td>
            <td>{group.rejected}</td>
            <td>{group.silent}</td>
          </tr>
        ))}
      </tbody>
    </table>
  )
}
