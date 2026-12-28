/** 서버 `/api/mail`의 응답(`server/mail`). */
import { STATUSES, type Status } from '../jobs/model'

export type MailKind = 'job_result' | 'interview' | 'offer' | 'card_bill' | 'other'
export type MailAction = 'apply' | 'both' | 'calendar' | 'link' | 'ignore' | 'reject' | 'ok'

export interface Suggestion {
  id: number
  state: 'suggested' | 'applied' | 'dismissed'
  target: 'jobs' | 'ledger'
  kind: MailKind
  title: string
  body: string
  actions: MailAction[]
  from: string
  sender: string
  subject: string
  received_at: string
  url: string
  application_id: number | null
  company: string | null
  role: string | null
  before: Status | null
  after: Status | null
  datetime: string | null
  place: string | null
  amount: number | null
  due: string | null
  ledger_total: number | null
  ledger_month: string | null
  reasons: string[]
  record_line: string | null
  decided_at: string | null
}

export interface MailSettings {
  jobs: boolean
  card: boolean
  peter: boolean
  other: boolean
}

export interface MailStatus {
  configured: boolean
  connected: boolean
  email: string | null
  synced_at: string | null
  error: string | null
  notice?: string | null
  redirect_uri: string | null
  settings: MailSettings
  stats: { fetched: number; ruled: number; model_calls: number; tokens: number; ignored: number }
  rules: number
}

export interface MailRule {
  id: number
  match: string
  created_from: string
  created_at: string
}

export const KIND_LABELS: Record<MailKind, string> = {
  job_result: '전형 결과',
  interview: '면접 일정',
  offer: '최종 합격',
  card_bill: '카드 명세서',
  other: '기타',
}

const label = (id: Status | null) => STATUSES.find((item) => item.id === id)?.label ?? ''

/** `2026-12-22 14:00` → `12/22 14:00`. */
export function shortAt(text: string | null): string {
  const found = /^\d{4}-(\d{2})-(\d{2})(.*)$/.exec(text ?? '')
  return found ? `${Number(found[1])}/${Number(found[2])}${found[3]}` : ''
}

/** 줄에 붙는 알약: `지원함 → 서류통과`, `서류통과 → 면접 12/22 14:00`. */
export function changeLabel(item: Suggestion): string {
  if (!item.before || !item.after) return ''
  const when = item.datetime ? ` ${shortAt(item.datetime)}` : ''
  return item.before === item.after ? `${label(item.after)}${when}` : `${label(item.before)} → ${label(item.after)}${when}`
}

/** 상태별로 반영을 기다리는 수. */
export function waiting(list: Suggestion[]): Partial<Record<Status, number>> {
  const out: Partial<Record<Status, number>> = {}
  for (const item of list) {
    if (item.target === 'jobs' && item.after && item.after !== item.before) out[item.after] = (out[item.after] ?? 0) + 1
  }
  return out
}
