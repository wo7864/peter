import { useCallback, useMemo, useState } from 'react'
import { patchJson, postJson, putJson } from '../../shared/api/http'
import { usePolled } from '../../shared/api/usePolled'
import { useNarrowScreen } from '../../shared/platform/viewport'
import { Icon } from '../../shared/ui/icons'
import { SideRow } from '../../shared/ui/SideRow'
import { showToast } from '../../shared/ui/toastStore'
import { MailSide } from '../mail/MailSide'
import type { Suggestion } from '../mail/model'
import { PageTalk, type TalkKind } from '../talk/PageTalk'
import { usePaneHistory } from '../talk/usePaneHistory'
import '../tokens/tokens.css'
import { AddDialog } from './AddDialog'
import { BrowserSide } from './BrowserSide'
import { DetailSide } from './DetailSide'
import { JobsHome } from './JobsHome'
import {
  STATUSES,
  TABS,
  day,
  daysLeft,
  leftLabel,
  resumeName,
  siteLabel,
  splitContext,
  staleSync,
  whenLabel,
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
  const [menu, setMenu] = useState(false)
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

  const sync = async (site: Site | null = null) => {
    setSyncing(true)
    await run(async () => {
      const results = (await postJson<SiteSync[]>('/api/jobs/sync', site ? { site } : {})) ?? []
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
        <header className="tk-head jb-head">
          {tab === 'status' ? (
            <h1>구직</h1>
          ) : (
            <>
              <button type="button" className="tk-icon jb-back" aria-label="구직 홈으로" title="구직 홈으로" onClick={() => go('status')}>
                <Icon name="back" size={18} />
              </button>
              <h1>{TABS.find((item) => item.id === tab)?.label}</h1>
            </>
          )}
          {data && tab === 'status' && <SyncLine data={data} syncing={syncing} onLogin={login} />}
          <div className="tk-actions">
            <button type="button" className="tk-icon" aria-label="공고 추가" title="공고 추가" onClick={() => setAdding(true)}>
              <Icon name="plus" size={18} />
            </button>
            <div className="tk-menu">
              <button type="button" className="tk-icon" aria-label="더 보기" title="더 보기" aria-expanded={menu} onClick={() => setMenu(!menu)}>
                <Icon name="more" size={18} />
              </button>
              {menu && (
                <div role="menu">
                  <button
                    type="button"
                    role="menuitem"
                    disabled={syncing}
                    onClick={() => {
                      setMenu(false)
                      void sync()
                    }}
                  >
                    지금 사이트와 맞추기
                    <i>{data?.synced_at ? `마지막 ${data.synced_at.slice(5)} · Peter가 3시간마다 맞춰요` : 'Peter가 3시간마다 맞춰요'}</i>
                  </button>
                  <button type="button" role="menuitem" onClick={() => (setMenu(false), go('list'))}>
                    전체 지원
                  </button>
                  <button type="button" role="menuitem" onClick={() => (setMenu(false), go('resume'))}>
                    이력서
                  </button>
                </div>
              )}
            </div>
            <button type="button" className="tk-icon tk-talk-toggle" aria-label="구직 대화" title="구직 대화" aria-pressed={talking} onClick={() => (talking ? closeTalk() : openTalk())}>
              <Icon name="chat" size={18} />
            </button>
          </div>
        </header>
        {view.error && <p className="hint error">{view.error}</p>}
        <div className="tk-body">
          {!data && !view.error && <p className="tk-empty">불러오는 중…</p>}
          {data && tab === 'status' && (
            <JobsHome data={data} mail={suggestions} run={run} runMail={runMail} onGo={go} onOpen={open} onOpenMail={openMail} onLogin={login} onApply={openPosting} />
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
      {browsing && <BrowserSide site={browsing.site} item={find(browsing.id)} syncing={syncing} onSync={() => void sync(browsing.id === null ? browsing.site : null).then(() => setBrowsing(null))} run={run} onClose={() => setBrowsing(null)} />}
      {shown && data && (
        <DetailSide key={shown.id} item={shown} data={data} run={run} onAsk={ask} onApply={() => openPosting(shown)} onClose={() => setDetail(null)} />
      )}
      {shownMail && data && <MailSide key={shownMail.id} item={shownMail} applications={data.applications} narrow={narrow} run={runMail} onClose={() => setMail(null)} />}
      {talking && <PageTalk kind={TALK} picked={picked?.company ?? null} wrap={wrap} onUnpick={unpick} request={request} onRequestSent={sent} onClose={closeTalk} />}
      {adding && data && <AddDialog onClose={() => setAdding(false)} onAdded={(item) => void refresh().then(() => open(item))} />}
    </SideRow>
  )
}

function Due({ item, today }: { item: Application; today: string }) {
  const left = daysLeft(item.deadline, today)
  if (item.draft) return <span className="tk-muted">임시저장</span>
  if (left === null) return <span className="tk-muted">상시</span>
  return <span className={left <= 3 ? 'tk-warn' : undefined}>{leftLabel(left)}</span>
}

/** 마지막으로 맞춘 때와 멈춘 사이트. 못 맞춘 지 하루가 넘으면 그렇게 말한다. */
function SyncLine({ data, syncing, onLogin }: { data: Overview; syncing: boolean; onLogin: (site: Site) => void }) {
  const sync = data.last_sync ?? []
  const stuck = sync.filter((result) => result.state === 'login')
  const at = data.synced_at
  const text = syncing
    ? '사이트와 맞추는 중…'
    : !at
      ? '곧 사이트와 맞춰요'
      : staleSync(at)
        ? `${whenLabel(at, data.today)} 이후 못 맞췄어요`
        : `${whenLabel(at, data.today)}에 맞춤`
  return (
    <div className="jb-chips">
      <span className="jb-chip" title="Peter가 생활 시간에 3시간마다, PC가 깨면, 채용 메일이 오면 맞춰요">
        <span className="tk-dot" data-tone={syncing ? undefined : at && !staleSync(at) ? 'ok' : 'wait'} aria-hidden="true" />
        {text}
      </span>
      {!syncing &&
        stuck.map((result) => (
          <button key={result.site} type="button" className="jb-chip" onClick={() => onLogin(result.site)}>
            <span className="tk-dot" data-tone="wait" aria-hidden="true" />
            {siteLabel(result.site)} 로그인 필요
          </button>
        ))}
    </div>
  )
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
                  <span className="jb-title">{item.title ?? ''}</span>
                </td>
                <td className="tk-left tk-muted">{siteLabel(item.site)}</td>
                <td className="tk-left">{statusLabel(item.status)}</td>
                <td>{item.status === 'candidate' ? <Due item={item} today={data.today} /> : day(item.applied_at, data.today)}</td>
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
                모름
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
