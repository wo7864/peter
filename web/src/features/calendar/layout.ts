import { addDays, toKey } from './dates'

/** 배치할 항목의 시간. 끝은 배타적이다. */
export interface Span {
  start: Date
  end: Date
  allDay: boolean
}

/** 월 보기 한 주 안의 막대. `lane`은 위에서부터 몇 번째 줄인지. */
export interface WeekSegment<T> {
  item: T
  /** 0(일)~6(토). */
  column: number
  span: number
  lane: number
  /** 이 주 앞에서 이어지는지, 뒤로 이어지는지. */
  continuesBefore: boolean
  continuesAfter: boolean
}

const dayOf = (date: Date) => toKey(date)
const lastDayOf = (span: Span) => toKey(new Date(Math.max(span.end.getTime() - 1, span.start.getTime())))

/**
 * 한 주(일요일 `weekStart`부터 7일) 안에 항목을 줄(lane)에 배치한다.
 * 여러 날에 걸친 항목은 같은 줄에 이어서 그리고, 겹치는 항목은 비어 있는 가장 위 줄을 쓴다.
 * 종일·긴 항목이 먼저, 그다음 시작 시각 순이다.
 */
export function layoutWeek<T>(items: T[], weekStart: string, spanOf: (item: T) => Span): WeekSegment<T>[] {
  const days = Array.from({ length: 7 }, (_, index) => addDays(weekStart, index))
  const weekEnd = days[6]
  const candidates = items
    .map((item) => {
      const span = spanOf(item)
      const first = dayOf(span.start)
      const last = lastDayOf(span)
      if (last < weekStart || first > weekEnd) return null
      const column = first < weekStart ? 0 : days.indexOf(first)
      const end = last > weekEnd ? 6 : days.indexOf(last)
      return {
        item,
        span,
        column,
        length: end - column + 1,
        continuesBefore: first < weekStart,
        continuesAfter: last > weekEnd,
      }
    })
    .filter((entry): entry is NonNullable<typeof entry> => entry !== null)
    .sort(
      (a, b) =>
        a.column - b.column ||
        b.length - a.length ||
        Number(b.span.allDay) - Number(a.span.allDay) ||
        a.span.start.getTime() - b.span.start.getTime(),
    )

  const lanes: boolean[][] = []
  return candidates.map((entry) => {
    let lane = 0
    for (; ; lane += 1) {
      const row = (lanes[lane] ??= Array<boolean>(7).fill(false))
      const free = row.slice(entry.column, entry.column + entry.length).every((used) => !used)
      if (free) {
        row.fill(true, entry.column, entry.column + entry.length)
        break
      }
    }
    return {
      item: entry.item,
      column: entry.column,
      span: entry.length,
      lane,
      continuesBefore: entry.continuesBefore,
      continuesAfter: entry.continuesAfter,
    }
  })
}

/** 줄 수 제한 때문에 날마다 보이지 않는 항목 수. */
export function hiddenPerDay<T>(segments: WeekSegment<T>[], maxLanes: number): number[] {
  const hidden = Array<number>(7).fill(0)
  for (const segment of segments) {
    if (segment.lane < maxLanes) continue
    for (let day = segment.column; day < segment.column + segment.span; day += 1) hidden[day] += 1
  }
  return hidden
}

/** 주 보기 하루 칸 안의 시각 일정. 위치는 0시부터 분. */
export interface DayBlock<T> {
  item: T
  top: number
  height: number
  column: number
  columns: number
}

const MINUTES_PER_DAY = 24 * 60
const MIN_HEIGHT = 20

/**
 * 하루(`day`) 안의 시각 일정을 겹치지 않게 나란히 놓는다.
 * 서로 겹치는 일정 묶음마다 필요한 열 수를 세고, 각 일정은 비어 있는 가장 왼쪽 열을 쓴다.
 */
export function layoutDay<T>(items: T[], day: string, spanOf: (item: T) => Span): DayBlock<T>[] {
  const dayStart = new Date(`${day}T00:00:00`)
  const dayEnd = new Date(`${addDays(day, 1)}T00:00:00`)
  const minutes = (date: Date) => (date.getTime() - dayStart.getTime()) / 60_000
  const placed = items
    .map((item) => ({ item, span: spanOf(item) }))
    .filter(({ span }) => !span.allDay && span.start < dayEnd && span.end > dayStart)
    .map(({ item, span }) => {
      const top = Math.max(0, minutes(span.start))
      const bottom = Math.min(MINUTES_PER_DAY, minutes(span.end))
      return { item, top, bottom: Math.max(bottom, top + MIN_HEIGHT) }
    })
    .sort((a, b) => a.top - b.top || b.bottom - a.bottom)

  const blocks: DayBlock<T>[] = []
  let cluster: { entry: (typeof placed)[number]; column: number }[] = []
  let clusterEnd = -1
  const flush = () => {
    const columns = Math.max(1, ...cluster.map((entry) => entry.column + 1))
    for (const { entry, column } of cluster) {
      blocks.push({ item: entry.item, top: entry.top, height: entry.bottom - entry.top, column, columns })
    }
    cluster = []
  }
  for (const entry of placed) {
    if (entry.top >= clusterEnd) flush()
    const busy = cluster.filter((other) => other.entry.bottom > entry.top).map((other) => other.column)
    let column = 0
    while (busy.includes(column)) column += 1
    cluster.push({ entry, column })
    clusterEnd = Math.max(clusterEnd, entry.bottom)
  }
  flush()
  return blocks
}
