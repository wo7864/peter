import type { IconName } from '../../shared/ui/icons'
import type { PeterView } from '../games/route'

export const PETER_TITLE: Record<Exclude<PeterView, 'home'>, string> = { goals: '목표 관리', reports: '지난 보고', settings: '알림 설정' }

/** 서버 `api/brief.rs`의 응답. */
export interface Ask {
  session: string
  project_name: string
  title: string | null
  question: string
  options: string[]
}

export interface Work {
  session: string
  project_name: string
  title: string
  activity: string | null
  outcome?: 'completed' | 'error' | 'cancelled' | 'max_iterations' | 'max_tokens' | 'refusal' | null
  at: number | null
}

export const OUTCOMES: Record<NonNullable<Work['outcome']>, string> = {
  completed: '응답 완료',
  cancelled: '취소',
  error: '오류로 중단',
  max_iterations: '반복 한도 중단',
  max_tokens: '토큰 한도 중단',
  refusal: '요청 거절',
}

/** 이 PC에서 도는 Claude Code·Codex 작업. 보기만 한다. */
export interface Coding {
  id: string
  tool: 'claude' | 'codex'
  title: string | null
  folder: string
  state: 'waiting' | 'running' | 'answered'
  at: number | null
}

export interface Line {
  kind: 'calendar' | 'jobs' | 'ledger' | 'tokens' | 'mail'
  title: string
  detail: string
  href: string
}

export interface WakeSummary {
  date: string
  at: number | null
  pending: boolean
  manual: boolean
  paused_until: number | null
  from: string
  fallback: string
  quiet_until: string | null
  typical: string | null
  days: number
  waiting_for_return: boolean
}

export interface Suggestion {
  id: string
  at: number
  until: number
  topic: 'interview' | 'jobs' | 'silent' | 'questions' | 'running' | 'review' | 'recovery' | 'quota' | 'plan'
  question: string
  detail: string
  label: string
  reminded: boolean
}

export interface GoalFocus {
  title: string
  category: string
  next: string
  due: string | null
  pinned: boolean
}

export interface Overview {
  goal?: GoalFocus | null
  wake?: WakeSummary | null
  suggestion?: Suggestion | null
  now: number
  reported_at: number | null
  wake_at?: number | null
  wake_pending?: boolean
  headline: string
  asks: Ask[]
  /** 반영할지 골라야 하는 채용 메일. */
  confirms?: Line[]
  running: Work[]
  done: Work[]
  /** 이전 서버는 보내지 않는다. */
  coding?: Coding[]
  today: Line[]
  /** 오늘 남은 일정이 없을 때 가장 가까운 앞날 일정. */
  next?: Line | null
  notes: Line[]
  problems: string[]
}

export interface Report {
  has_goal?: boolean
  date: string
  at: number
  headline: string
  lines: string[]
}

export type When = 'now' | 'brief' | 'off'
export type Rule = 'ask' | 'deadline' | 'failure' | 'ledger' | 'silent' | 'done' | 'mail'

export const TOPICS = [
  { id: 'projects', label: '개발 작업', hint: '밤사이 끝난 작업 검토와 진행 상황 점검' },
  { id: 'hiring', label: '구직과 면접', hint: '지원 마감과 면접 15분~2시간 전 연습' },
  { id: 'quota', label: 'AI 계정 한도', hint: '30분 안에 20%p 이상 증가하거나 잔여량이 15% 이하일 때' },
  { id: 'planning', label: '짧은 계획', hint: '다른 제안이 없을 때 30분 안에 할 일 추천' },
] as const

export interface Settings {
  suggestions: Record<(typeof TOPICS)[number]['id'], boolean>
  wake_from: string
  proactive: boolean
  enabled: boolean
  pc_wake: boolean
  fallback_time: string
  time: string
  quiet: boolean
  quiet_from: string
  quiet_to: string
  rules: Record<Rule, When>
}

export const WHEN: { id: When; label: string }[] = [
  { id: 'now', label: '바로' },
  { id: 'brief', label: '보고 때' },
  { id: 'off', label: '끔' },
]

export const RULES: { id: Rule; label: string; detail: string }[] = [
  { id: 'ask', label: '답이 필요할 때', detail: '작업이 멈추고 기다려요' },
  { id: 'deadline', label: '지원 마감', detail: '하루 전' },
  { id: 'failure', label: '작업 실패·사용 한도', detail: '이어서 못 할 때' },
  { id: 'ledger', label: '가계부 정산', detail: '어제 지출' },
  { id: 'silent', label: '2주 넘게 답 없는 곳', detail: '구직' },
  { id: 'mail', label: 'Gmail에서 온 소식', detail: '면접·서류 결과·카드 명세서' },
  { id: 'done', label: '작업이 끝났을 때', detail: '답이 필요 없는 일' },
]

export const LINE_ICON: Record<Line['kind'], IconName> = { calendar: 'calendar', jobs: 'jobs', ledger: 'ledger', tokens: 'tokens', mail: 'jobs' }

export function clock(at: number): string {
  return new Date(at).toLocaleTimeString('ko-KR', { hour: '2-digit', minute: '2-digit', hour12: false })
}

/** `12월 17일 목요일` */
export function dayName(at: number | string): string {
  const date = typeof at === 'string' ? new Date(`${at}T00:00:00`) : new Date(at)
  return date.toLocaleDateString('ko-KR', { month: 'long', day: 'numeric', weekday: 'long' })
}
