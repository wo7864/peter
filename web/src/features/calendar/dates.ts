import type { EventView } from '../../shared/types/EventView'

/** 날짜는 이 PC 시간대의 `YYYY-MM-DD`로 다룬다(서버가 같은 PC에서 돈다). */
/** `day`(하루 시간표)는 휴대폰에서만 고를 수 있다. */
export type ViewMode = 'month' | 'week' | 'list' | 'day'

export const WEEKDAYS = ['일', '월', '화', '수', '목', '금', '토']
const DAY_MS = 86_400_000
/** 목록 보기가 보여 주는 기간(일). */
export const LIST_DAYS = 30

const pad = (value: number) => String(value).padStart(2, '0')

export function toKey(date: Date): string {
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`
}

export function fromKey(key: string): Date {
  const [year, month, day] = key.split('-').map(Number)
  return new Date(year, month - 1, day)
}

export function isDateKey(text: string): boolean {
  return /^\d{4}-\d{2}-\d{2}$/.test(text) && toKey(fromKey(text)) === text
}

export function todayKey(): string {
  return toKey(new Date())
}

export function addDays(key: string, days: number): string {
  const date = fromKey(key)
  date.setDate(date.getDate() + days)
  return toKey(date)
}

/** 달을 옮긴다. 그 달에 없는 날(31일 등)은 말일로 맞춘다. */
export function addMonths(key: string, months: number): string {
  const date = fromKey(key)
  const day = date.getDate()
  date.setDate(1)
  date.setMonth(date.getMonth() + months)
  const last = new Date(date.getFullYear(), date.getMonth() + 1, 0).getDate()
  date.setDate(Math.min(day, last))
  return toKey(date)
}

/** 그 주의 일요일. */
export function startOfWeek(key: string): string {
  return addDays(key, -fromKey(key).getDay())
}

export function startOfMonth(key: string): string {
  return `${key.slice(0, 7)}-01`
}

/** 월 보기 칸: 그 달을 덮는 주(일~토)들의 날짜. */
export function monthWeeks(key: string): string[][] {
  const first = startOfMonth(key)
  const next = addMonths(first, 1)
  const weeks: string[][] = []
  for (let start = startOfWeek(first); start < next; start = addDays(start, 7)) {
    weeks.push(Array.from({ length: 7 }, (_, index) => addDays(start, index)))
  }
  return weeks
}

/** 보기마다 서버에 요청할 기간(`to`는 배타적). */
export function viewRange(view: ViewMode, key: string): { from: string; to: string } {
  switch (view) {
    case 'month': {
      const weeks = monthWeeks(key)
      return { from: weeks[0][0], to: addDays(weeks[weeks.length - 1][6], 1) }
    }
    case 'week': {
      const from = startOfWeek(key)
      return { from, to: addDays(from, 7) }
    }
    case 'list':
      return { from: key, to: addDays(key, LIST_DAYS) }
    case 'day':
      return { from: key, to: addDays(key, 1) }
  }
}

/** 이전·다음 기간으로 옮긴 날짜. */
export function shiftView(view: ViewMode, key: string, step: number): string {
  switch (view) {
    case 'month':
      return addMonths(key, step)
    case 'week':
      return addDays(key, 7 * step)
    case 'list':
      return addDays(key, LIST_DAYS * step)
    case 'day':
      return addDays(key, step)
  }
}

export function viewTitle(view: ViewMode, key: string): string {
  const date = fromKey(key)
  if (view === 'month') return `${date.getFullYear()}년 ${date.getMonth() + 1}월`
  if (view === 'day') return formatDay(date)
  const { from, to } = viewRange(view, key)
  const start = fromKey(from)
  const end = fromKey(addDays(to, -1))
  const tail =
    start.getMonth() === end.getMonth()
      ? `${end.getDate()}일`
      : `${end.getMonth() + 1}월 ${end.getDate()}일`
  return `${start.getFullYear()}년 ${start.getMonth() + 1}월 ${start.getDate()}일 – ${tail}`
}

/** 일정의 시작·끝(끝은 배타적). 종일 일정은 이 PC의 그날 0시다. */
export function eventStart(event: Pick<EventView, 'start' | 'all_day'>): Date {
  return event.all_day ? fromKey(event.start) : new Date(event.start)
}

export function eventEnd(event: Pick<EventView, 'end' | 'start' | 'all_day'>): Date {
  const end = event.all_day ? fromKey(event.end) : new Date(event.end)
  const start = eventStart(event)
  return end > start ? end : new Date(start.getTime() + 1)
}

/** 일정이 걸친 날짜들. */
export function eventDays(event: Pick<EventView, 'end' | 'start' | 'all_day'>): string[] {
  const days: string[] = []
  const last = toKey(new Date(eventEnd(event).getTime() - 1))
  for (let day = toKey(eventStart(event)); day <= last; day = addDays(day, 1)) days.push(day)
  return days
}

/** 여러 날에 걸친 일정인지(월 보기에서 막대로 그린다). */
export function spansDays(event: Pick<EventView, 'end' | 'start' | 'all_day'>): boolean {
  return eventDays(event).length > 1
}

export function formatTime(date: Date): string {
  const hours = date.getHours()
  const minutes = date.getMinutes()
  const half = hours < 12 ? '오전' : '오후'
  const hour = hours % 12 === 0 ? 12 : hours % 12
  return `${half} ${hour}:${pad(minutes)}`
}

/** 짧은 시각(월 보기): `15:00`. */
export function shortTime(date: Date): string {
  return `${pad(date.getHours())}:${pad(date.getMinutes())}`
}

export function formatDay(date: Date): string {
  return `${date.getMonth() + 1}월 ${date.getDate()}일 (${WEEKDAYS[date.getDay()]})`
}

/** 상세·카드용 일시: `12월 3일 (목) 오후 3:00 – 4:00`. */
export function formatWhen(event: Pick<EventView, 'end' | 'start' | 'all_day'>): string {
  const start = eventStart(event)
  const end = eventEnd(event)
  if (event.all_day) {
    const last = new Date(end.getTime() - DAY_MS)
    return toKey(last) === toKey(start) ? `${formatDay(start)} 종일` : `${formatDay(start)} – ${formatDay(last)}`
  }
  const sameDay = toKey(start) === toKey(new Date(end.getTime() - 1))
  if (sameDay) {
    const endText = formatTime(end)
    const startText = formatTime(start)
    // 오전/오후가 같으면 끝에서는 뺀다.
    const trimmed = startText.slice(0, 2) === endText.slice(0, 2) ? endText.slice(3) : endText
    return `${formatDay(start)} ${startText} – ${trimmed}`
  }
  return `${formatDay(start)} ${formatTime(start)} – ${formatDay(end)} ${formatTime(end)}`
}

/** `30분 전`, `1시간 전`, `1일 전`. */
export function formatReminder(minutes: number): string {
  if (minutes === 0) return '시작할 때'
  if (minutes % 1440 === 0) return `${minutes / 1440}일 전`
  if (minutes % 60 === 0) return `${minutes / 60}시간 전`
  return `${minutes}분 전`
}

/** 앞으로 남은 시간: `30분 뒤`. */
export function formatUntil(target: Date, now: Date = new Date()): string {
  const minutes = Math.round((target.getTime() - now.getTime()) / 60_000)
  if (minutes <= 0) return '지금'
  if (minutes < 60) return `${minutes}분 뒤`
  if (minutes < 1440) return `${Math.round(minutes / 60)}시간 뒤`
  return `${Math.round(minutes / 1440)}일 뒤`
}

/** `방금`, `2분 전`. */
export function formatAgo(millis: number, now: number = Date.now()): string {
  const minutes = Math.floor((now - millis) / 60_000)
  if (minutes < 1) return '방금'
  if (minutes < 60) return `${minutes}분 전`
  if (minutes < 1440) return `${Math.floor(minutes / 60)}시간 전`
  return `${Math.floor(minutes / 1440)}일 전`
}

/** `<input type="datetime-local">` 값과 서버 형식(오프셋 붙은 RFC 3339) 사이 변환. */
export function toLocalInput(date: Date): string {
  return `${toKey(date)}T${pad(date.getHours())}:${pad(date.getMinutes())}`
}

export function fromLocalInput(value: string): string {
  const date = new Date(value)
  const offset = -date.getTimezoneOffset()
  const sign = offset >= 0 ? '+' : '-'
  const abs = Math.abs(offset)
  return `${value.length === 16 ? `${value}:00` : value}${sign}${pad(Math.floor(abs / 60))}:${pad(abs % 60)}`
}
