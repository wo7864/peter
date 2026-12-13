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
