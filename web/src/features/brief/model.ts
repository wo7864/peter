import type { IconName } from '../../shared/ui/icons'
import type { PeterView } from '../games/route'

export const PETER_TITLE: Record<Exclude<PeterView, 'home'>, string> = { reports: '지난 보고', settings: '알림 설정' }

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
  at: number | null
}

export interface Line {
  kind: 'calendar' | 'jobs' | 'ledger' | 'tokens' | 'mail'
  title: string
  detail: string
  href: string
}

export interface Overview {
  now: number
  reported_at: number | null
  headline: string
  asks: Ask[]
  /** 반영할지 골라야 하는 채용 메일. */
  confirms?: Line[]
  running: Work[]
  done: Work[]
  today: Line[]
  /** 오늘 남은 일정이 없을 때 가장 가까운 앞날 일정. */
  next?: Line | null
  notes: Line[]
  problems: string[]
}

export interface Report {
  date: string
  at: number
  headline: string
  lines: string[]
}

export type When = 'now' | 'brief' | 'off'
export type Rule = 'ask' | 'deadline' | 'failure' | 'ledger' | 'silent' | 'done' | 'mail'

export interface Settings {
  enabled: boolean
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
