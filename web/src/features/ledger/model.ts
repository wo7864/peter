/** 서버 `ledger` 응답. */
export interface Transaction {
  id: string
  /** `YYYY-MM-DD HH:MM` */
  occurred_at: string
  merchant: string
  amount: number
  /** `approval` · `cancel` */
  kind: string
  card: string | null
  installment: string | null
  cumulative: number | null
  suspect: string | null
  category: string | null
  memo: string | null
}

export interface Day {
  date: string
  spent: number
  items: Transaction[]
}

export interface MonthView {
  month: string
  spent: number
  count: number
  suspect_count: number
  days: Day[]
  /** 이 달에 채팅방을 읽지 못한 시간들. */
  unread?: string[]
}

export interface LedgerStatus {
  chat_title: string
  auto_interval_secs: number
  last_scan_at: string | null
  last_result: 'ok' | 'not_found' | 'minimized' | 'error' | null
  last_message: string | null
  last_added: number
  /** 새 가맹점 자동 분류가 실패한 이유. */
  label_error: string | null
}

export interface ScanReport {
  result: string
  message: string | null
  found: number
  added: number
  skipped: number
}

export function money(value: number): string {
  return `${value.toLocaleString('ko-KR')}원`
}

/** `YYYY-MM`을 `delta`달 옮긴다. */
export function shiftMonth(month: string, delta: number): string {
  const [year, number] = month.split('-').map(Number)
  const index = year * 12 + (number - 1) + delta
  return `${Math.floor(index / 12)}-${String((index % 12) + 1).padStart(2, '0')}`
}

export function monthLabel(month: string): string {
  const [year, number] = month.split('-')
  return `${year}년 ${Number(number)}월`
}

const WEEKDAYS = ['일', '월', '화', '수', '목', '금', '토']

export function dayLabel(date: string): string {
  const [year, month, day] = date.split('-').map(Number)
  return `${month}월 ${day}일 ${WEEKDAYS[new Date(year, month - 1, day).getDay()]}`
}

export function thisMonth(now = new Date()): string {
  return `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, '0')}`
}

/** 마지막 읽기 결과를 한 줄로. */
export function statusLine(status: LedgerStatus | null): { text: string; warn: boolean } {
  if (!status) return { text: '', warn: false }
  if (status.last_result === null) {
    return status.auto_interval_secs > 0
      ? { text: `'${status.chat_title}' 채팅방을 ${Math.round(status.auto_interval_secs / 60)}분마다 읽습니다`, warn: false }
      : { text: '자동 읽기가 꺼져 있습니다', warn: true }
  }
  if (status.label_error) return { text: '새 가맹점을 분류하지 못했습니다. 대화에서 모델을 바꿔 다시 시켜 주세요', warn: true }
  const at = status.last_scan_at?.slice(11, 16) ?? ''
  if (status.last_result === 'ok') return { text: `${at} 읽음${status.last_added ? ` · 새 내역 ${status.last_added}건` : ''}`, warn: false }
  return { text: `${at} ${status.last_message ?? '읽지 못했습니다'}`, warn: true }
}

export interface SettlementCategory {
  category: string | null
  spent: number
  count: number
}

export interface SettlementNotable {
  id: string
  time: string
  merchant: string
  /** 취소는 음수. */
  amount: number
  category: string | null
  why: string[]
}

/** 하루 정산에 쓴 숫자. */
export interface SettlementFacts {
  date: string
  spent: number
  count: number
  cancelled: number
  categories: SettlementCategory[]
  notable: SettlementNotable[]
  uncategorized_count: number
  suspect_count: number
  average: number | null
  average_days: number
  month_spent: number
  month_day: number
  previous_month_spent: number | null
  /** 그날 채팅방을 읽지 못한 시간들. 있으면 결제가 빠졌을 수 있다. */
  unread?: string[]
}

/** 매일 자정에 남기는 하루 정산 보고서. */
export interface SettlementReport {
  date: string
  created_at: string
  spent: number
  count: number
  facts: SettlementFacts
  analysis: string
  /** `model` · `plain` */
  source: string
  notified: boolean
  /** 대화로 넣은 차트. */
  charts?: ReportChart[]
}

export interface ReportChart {
  title: string
  type: string
  labels: string[]
  series: { name: string; values: number[] }[]
  unit: string
}

/** `base`보다 얼마나 많거나 적은지. 견줄 수 없으면 `null`. */
export function versus(value: number, base: number | null): string | null {
  if (base === null || base <= 0) return null
  const percent = Math.round((Math.abs(value - base) / base) * 100)
  if (percent === 0) return '같음'
  return `${percent}% ${value > base ? '많음' : '적음'}`
}
