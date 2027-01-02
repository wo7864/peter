/** 서버 `/api/jobs`의 응답(`server/jobs`). */
export type Status = 'candidate' | 'applied' | 'passed' | 'interview' | 'rejected' | 'hold'
export type Site = 'wanted' | 'remember' | 'saramin' | 'jobkorea' | 'direct'

export const STATUSES: { id: Status; label: string }[] = [
  { id: 'candidate', label: '후보' },
  { id: 'applied', label: '지원함' },
  { id: 'passed', label: '서류통과' },
  { id: 'interview', label: '면접' },
  { id: 'rejected', label: '탈락' },
  { id: 'hold', label: '보류' },
]

export const SITES: { id: Site; label: string }[] = [
  { id: 'wanted', label: '원티드' },
  { id: 'remember', label: '리멤버' },
  { id: 'saramin', label: '사람인' },
  { id: 'jobkorea', label: '잡코리아' },
  { id: 'direct', label: '자사 사이트' },
]

export const statusLabel = (id: Status): string => STATUSES.find((item) => item.id === id)?.label ?? id
export const siteLabel = (id: Site): string => SITES.find((item) => item.id === id)?.label ?? id

export interface Application {
  id: number
  company: string
  size: string | null
  site: Site
  external_id: string | null
  url: string | null
  title: string | null
  deadline: string | null
  status: Status
  /** 사이트에 임시저장만 한 상태. */
  draft: boolean
  applied_at: string | null
  resume: number | null
  memo: string | null
  summary: string | null
  summary_at: string | null
  fit: number | null
  fit_reason: string | null
}

export interface JobEvent {
  at: string
  actor: string
  text: string
}

export interface Resume {
  id: number
  name: string
  label: string
  path: string
  modified_at: string
  note: string | null
  current: boolean
  applications: number
  replies: number
}

export interface SiteResume {
  site: Site
  resume: number | null
  modified_at: string | null
  checked_at: string | null
  state: 'ok' | 'stale' | 'unknown'
}

export interface JobInsight {
  id: number
  created_at: string
  body: string
  suggestion: string
  state: 'open' | 'done' | 'skipped'
}

export interface Group {
  name: string
  applied: number
  passed: number
  rejected: number
  silent: number
}

export interface SiteSync {
  site: Site
  state: 'ok' | 'login' | 'blocked' | 'empty' | 'error'
  found: number
  added: string[]
  changed: string[]
  message: string | null
}

export interface Overview {
  today: string
  counts: Record<Status, number>
  applications: Application[]
  closing: number[]
  silent: number[]
  soon_silent: number[]
  resumes: Resume[]
  resume_dir: string | null
  sites: SiteResume[]
  insights: JobInsight[]
  stats: {
    results: number
    replies: number
    enough: boolean
    needed: number
    by_role: Group[]
    by_size: Group[]
    by_resume: Group[]
  }
  synced_at: string | null
  last_sync: SiteSync[] | null
  /** Peter가 지금 묻는 것. */
  asks: Ask[]
  /** Peter가 다음에 물을 것. */
  upcoming: Ask[]
  /** Peter가 최근에 알아서 한 일. */
  done: DoneItem[]
}

export interface AskChoice {
  id: string
  label: string
  primary: boolean
}

/** Peter가 규칙으로 만든 질문(`server/jobs/src/asks.rs`). */
export interface Ask {
  key: string
  kind: 'login' | 'deadline' | 'silent' | 'note' | 'site' | 'insight'
  title: string
  body: string | null
  choices: AskChoice[]
  application_id: number | null
  site: Site | null
  /** 다음에 물을 시각 `YYYY-MM-DD HH:MM`. */
  when: string | null
  draft: string | null
}

export interface DoneItem {
  at: string
  actor: 'sync' | 'gmail' | 'peter'
  text: string
  application_id: number | null
  company: string | null
  undo: boolean
}

/** 지원 화면에서 채운 칸과 사람이 할 일. */
export interface Filled {
  filled: string[]
  left: string[]
  checks: number
}

// ── 날짜 ──

/** `2026-12-04` → `12/4`. 해가 다르면 해도 붙인다. */
export function day(text: string | null, today: string): string | null {
  const found = /^(\d{4})-(\d{2})-(\d{2})/.exec(text ?? '')
  if (!found) return null
  const [, year, month, date] = found
  const short = `${Number(month)}/${Number(date)}`
  return year === today.slice(0, 4) ? short : `${year.slice(2)}. ${short}`
}

/** 오늘부터 남은 날. 지났으면 음수. */
export function daysLeft(deadline: string | null, today: string): number | null {
  if (!deadline) return null
  return Math.round((Date.parse(deadline) - Date.parse(today)) / 86_400_000)
}

export function leftLabel(left: number): string {
  if (left < 0) return '마감'
  return left === 0 ? '오늘 마감' : `D-${left}`
}

export const resumeName = (resume: Resume | undefined, today: string): string | null =>
  resume ? `${resume.label} ${day(resume.modified_at, today) ?? ''}`.trim() : null

// ── 대화에 붙이는 화면 정보 ──

export type Tab = 'status' | 'list' | 'resume'

export const TABS: { id: Tab; label: string }[] = [
  { id: 'status', label: '현황' },
  { id: 'list', label: '전체 지원' },
  { id: 'resume', label: '이력서' },
]

/** `2026-12-14 21:00` → 오늘이면 `21:00`, 내일이면 `내일 21:00`, 아니면 `12/16 21:00`. */
export function whenLabel(at: string | null, today: string): string {
  if (!at) return ''
  const time = at.slice(11, 16)
  const date = at.slice(0, 10)
  if (date === today) return time
  const next = new Date(Date.parse(today) + 86_400_000).toISOString().slice(0, 10)
  if (date === next) return `내일 ${time}`
  return `${day(date, today) ?? date} ${time}`.trim()
}

/** 마지막으로 맞춘 지 하루가 넘었는지(PC가 꺼져 있었을 때). */
export function staleSync(syncedAt: string | null, now: Date = new Date()): boolean {
  if (!syncedAt) return false
  const at = Date.parse(syncedAt.replace(' ', 'T'))
  return Number.isFinite(at) && now.getTime() - at > 24 * 3_600_000
}

/** 마지막 구직 대화를 기억하는 localStorage 열쇠. 위젯도 같은 대화를 쓴다. */
export const TALK_KEY = 'peter.jobsTalk'

const CONTEXT = /^\[화면: [^\n]*\]\n/

/** 보고 있는 탭과 고른 공고를 메시지 앞에 붙인다(모델만 보고, 화면에서는 뗀다). */
export function withContext(text: string, tab: Tab, picked: Application | null): string {
  const clean = (value: string) => value.replace(/[[\]<>\r\n]/g, ' ')
  const label = TABS.find((item) => item.id === tab)?.label ?? tab
  const item = picked ? `, 고른 것: #${picked.id} ${statusLabel(picked.status)} <${clean(picked.company)}>` : ''
  return `[화면: 구직 ${label}${item}]\n${text}`
}

export function splitContext(text: string): { text: string; picked: string | null } {
  const head = CONTEXT.exec(text)?.[0]
  if (!head) return { text, picked: null }
  return { text: text.slice(head.length), picked: /<([^>]*)>\]\n$/.exec(head)?.[1] ?? null }
}

/** 동기화 결과 한 줄. */
export function syncSummary(results: SiteSync[]): string {
  const added = results.flatMap((result) => result.added).length
  const changed = results.flatMap((result) => result.changed).length
  const read = results.filter((result) => result.state === 'ok').length
  if (read === 0) return '읽은 사이트가 없습니다'
  return added + changed === 0 ? `${read}곳을 읽었고 바뀐 것이 없습니다` : `${read}곳에서 새 지원 ${added}건, 바뀐 것 ${changed}건`
}
