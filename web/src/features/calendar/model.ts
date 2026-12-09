import type { CalendarAccess } from '../../shared/types/CalendarAccess'
import type { EventView } from '../../shared/types/EventView'
import type { ScheduleRun } from '../../shared/types/ScheduleRun'
import { WEEKDAYS, eventDays, eventEnd, eventStart, fromKey, toKey } from './dates'
import type { Span } from './layout'

/**
 * 화면에 놓는 항목: 일정, 또는 겹쳐 보는 예약 실행(읽기 전용).
 * 같은 예약이 하루에 여러 번 돌면 한 항목으로 묶는다. `run`은 그날 첫 회차, `runs`는 그날 모든 회차(시각 순)다.
 */
export type CalendarItem = { kind: 'event'; event: EventView } | { kind: 'run'; run: ScheduleRun; runs: ScheduleRun[] }

/** 예약 실행은 짧은 표시로 그린다. */
const RUN_MINUTES = 20

export function itemSpan(item: CalendarItem): Span {
  if (item.kind === 'run') {
    const last = item.runs[item.runs.length - 1]
    return { start: new Date(item.run.at), end: new Date(last.at + RUN_MINUTES * 60_000), allDay: false }
  }
  return { start: eventStart(item.event), end: eventEnd(item.event), allDay: item.event.all_day }
}

export function itemKey(item: CalendarItem): string {
  return item.kind === 'event' ? `e:${item.event.id}` : `r:${item.run.schedule_id}:${item.run.at}`
}

/** `from`~`to`(배타적) 사이 날짜별 항목(시작 시각 순). 여러 날 일정은 걸친 날마다 넣는다. */
export function itemsByDay(items: CalendarItem[], from: string, to: string): Map<string, CalendarItem[]> {
  const byDay = new Map<string, CalendarItem[]>()
  for (const item of items) {
    const days = item.kind === 'event' ? eventDays(item.event) : [toKey(itemSpan(item).start)]
    for (const day of days) {
      if (day < from || day >= to) continue
      byDay.set(day, [...(byDay.get(day) ?? []), item])
    }
  }
  for (const list of byDay.values()) list.sort((a, b) => itemSpan(a).start.getTime() - itemSpan(b).start.getTime())
  return byDay
}

export function itemsOf(events: EventView[], runs: ScheduleRun[], hidden: Set<string>): CalendarItem[] {
  return [
    ...events.filter((event) => !hidden.has(event.calendar_id)).map((event) => ({ kind: 'event' as const, event })),
    ...groupRuns(runs),
  ]
}

/** 같은 예약의 같은 날 회차를 한 항목으로 묶는다. 1분마다 도는 예약이 날짜 칸을 덮지 않게 한다. */
export function groupRuns(runs: ScheduleRun[]): CalendarItem[] {
  const groups = new Map<string, ScheduleRun[]>()
  for (const run of [...runs].sort((a, b) => a.at - b.at)) {
    const key = `${run.schedule_id}:${toKey(new Date(run.at))}`
    groups.set(key, [...(groups.get(key) ?? []), run])
  }
  return [...groups.values()].map((list) => ({ kind: 'run' as const, run: list[0], runs: list }))
}

export const ACCESS_LABEL: Record<CalendarAccess, string> = {
  owner: '소유자',
  writer: '편집 가능',
  reader: '구독·공유',
}

export const CREATOR_LABEL = { user: '직접 추가', agent: '에이전트가 추가', google: 'Google에서 추가' } as const

/** 반복 편집 양식. */
export type RepeatKind = 'none' | 'daily' | 'weekly' | 'monthly-date' | 'monthly-weekday' | 'yearly' | 'custom'
export type RepeatEnd = { kind: 'never' } | { kind: 'until'; date: string } | { kind: 'count'; count: number }

export interface RepeatForm {
  kind: RepeatKind
  /** 매주 반복할 요일(0=일). */
  weekdays: number[]
  /** 간격(2주마다 등). */
  interval: number
  end: RepeatEnd
  /** 사용자 지정 RRULE. */
  custom: string
}

const DAY_CODES = ['SU', 'MO', 'TU', 'WE', 'TH', 'FR', 'SA']

export function emptyRepeat(startDay: string): RepeatForm {
  return { kind: 'none', weekdays: [fromKey(startDay).getDay()], interval: 1, end: { kind: 'never' }, custom: '' }
}

/** 그달의 몇 번째 요일인지(1~5). */
export function weekOfMonth(day: string): number {
  return Math.ceil(fromKey(day).getDate() / 7)
}

/** 양식을 서버의 반복 줄로 만든다. 반복이 없으면 빈 목록. */
export function buildRecurrence(form: RepeatForm, startDay: string): string[] {
  if (form.kind === 'none') return []
  if (form.kind === 'custom') {
    const rule = form.custom.trim()
    return rule ? [rule.toUpperCase().startsWith('RRULE:') ? rule : `RRULE:${rule}`] : []
  }
  const start = fromKey(startDay)
  const parts: string[] = []
  switch (form.kind) {
    case 'daily':
      parts.push('FREQ=DAILY')
      break
    case 'weekly': {
      const days = (form.weekdays.length ? form.weekdays : [start.getDay()]).slice().sort()
      parts.push('FREQ=WEEKLY', `BYDAY=${days.map((day) => DAY_CODES[day]).join(',')}`)
      break
    }
    case 'monthly-date':
      parts.push('FREQ=MONTHLY')
      break
    case 'monthly-weekday':
      parts.push('FREQ=MONTHLY', `BYDAY=${weekOfMonth(startDay)}${DAY_CODES[start.getDay()]}`)
      break
    case 'yearly':
      parts.push('FREQ=YEARLY')
      break
  }
  if (form.interval > 1) parts.push(`INTERVAL=${form.interval}`)
  if (form.end.kind === 'until') parts.push(`UNTIL=${form.end.date.replaceAll('-', '')}`)
  if (form.end.kind === 'count') parts.push(`COUNT=${Math.max(1, form.end.count)}`)
  return [`RRULE:${parts.join(';')}`]
}

function ruleParts(lines: string[]): Map<string, string> | null {
  const rule = lines.find((line) => line.toUpperCase().startsWith('RRULE:'))
  if (!rule) return null
  return new Map(
    rule
      .slice(6)
      .split(';')
      .map((part) => part.split('=') as [string, string])
      .filter(([key, value]) => key && value !== undefined)
      .map(([key, value]) => [key.toUpperCase(), value.toUpperCase()]),
  )
}

/** 저장된 반복 줄을 양식으로 읽는다. 양식으로 나타낼 수 없으면 사용자 지정. */
export function parseRecurrence(lines: string[], startDay: string): RepeatForm {
  const form = emptyRepeat(startDay)
  const parts = ruleParts(lines)
  if (!parts) return form
  const rule = lines.find((line) => line.toUpperCase().startsWith('RRULE:')) ?? ''
  const freq = parts.get('FREQ')
  const byday = parts.get('BYDAY')
  const known = new Set(['FREQ', 'BYDAY', 'INTERVAL', 'UNTIL', 'COUNT', 'WKST'])
  form.interval = Number(parts.get('INTERVAL') ?? 1) || 1
  const until = parts.get('UNTIL')
  const count = parts.get('COUNT')
  if (until) form.end = { kind: 'until', date: `${until.slice(0, 4)}-${until.slice(4, 6)}-${until.slice(6, 8)}` }
  else if (count) form.end = { kind: 'count', count: Number(count) }
  const custom = () => ({ ...form, kind: 'custom' as const, custom: rule.slice(6) })
  if ([...parts.keys()].some((key) => !known.has(key))) return custom()
  if (freq === 'DAILY' && !byday) return { ...form, kind: 'daily' }
  if (freq === 'WEEKLY') {
    const codes = byday ? byday.split(',') : [DAY_CODES[fromKey(startDay).getDay()]]
    const weekdays = codes.map((code) => DAY_CODES.indexOf(code))
    return weekdays.includes(-1) ? custom() : { ...form, kind: 'weekly', weekdays }
  }
  if (freq === 'MONTHLY' && !byday) return { ...form, kind: 'monthly-date' }
  if (freq === 'MONTHLY' && byday && /^[1-5](SU|MO|TU|WE|TH|FR|SA)$/.test(byday)) return { ...form, kind: 'monthly-weekday' }
  if (freq === 'YEARLY' && !byday) return { ...form, kind: 'yearly' }
  return custom()
}

/** 사람이 읽는 반복 설명: `매주 화요일`, `매월 2번째 화요일, 6회`. */
export function describeRecurrence(lines: string[], startDay: string): string {
  if (lines.length === 0) return ''
  const form = parseRecurrence(lines, startDay)
  const start = fromKey(startDay)
  const every = (unit: string) => (form.interval > 1 ? `${form.interval}${unit}마다` : `매${unit}`)
  let text: string
  switch (form.kind) {
    case 'daily':
      text = form.interval > 1 ? `${form.interval}일마다` : '매일'
      break
    case 'weekly':
      text = `${every('주')} ${form.weekdays.map((day) => `${WEEKDAYS[day]}요일`).join(', ')}`
      break
    case 'monthly-date':
      text = `${every('월')} ${start.getDate()}일`
      break
    case 'monthly-weekday':
      text = `${every('월')} ${weekOfMonth(startDay)}번째 ${WEEKDAYS[start.getDay()]}요일`
      break
    case 'yearly':
      text = `${every('년')} ${start.getMonth() + 1}월 ${start.getDate()}일`
      break
    default:
      return `사용자 지정 (${form.custom})`
  }
  if (form.end.kind === 'until') {
    const until = fromKey(form.end.date)
    text += `, ${until.getFullYear()}년 ${until.getMonth() + 1}월 ${until.getDate()}일까지`
  }
  if (form.end.kind === 'count') text += `, ${form.end.count}회`
  return text
}

/** 일정이 시작하는 날(로컬). */
export function startDay(event: Pick<EventView, 'start' | 'all_day'>): string {
  return toKey(eventStart(event))
}
