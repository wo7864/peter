import { describe, expect, it } from 'vitest'
import { hiddenPerDay, layoutDay, layoutWeek, type Span } from './layout'

interface Item {
  id: string
  span: Span
}

const at = (day: number, hour = 0, minute = 0) => new Date(2026, 11, day, hour, minute)
const timed = (id: string, day: number, from: number, to: number): Item => ({
  id,
  span: { start: at(day, from), end: at(day, to), allDay: false },
})
const allDay = (id: string, first: number, afterLast: number): Item => ({
  id,
  span: { start: at(first), end: at(afterLast), allDay: true },
})
const spanOf = (item: Item) => item.span

describe('layoutWeek (월 보기 겹침)', () => {
  // 2026-11-29(일) ~ 12-05(토) 주.
  const week = '2026-11-29'

  it('keeps multi-day events on one lane and stacks overlaps below', () => {
    const items = [
      timed('dentist', 3, 15, 16),
      allDay('trip', 2, 5),
      allDay('birthday', 4, 5),
      timed('meeting', 3, 17, 18),
    ]
    const segments = layoutWeek(items, week, spanOf)
    const byId = Object.fromEntries(segments.map((segment) => [segment.item.id, segment]))
    expect(byId.trip).toMatchObject({ column: 3, span: 3, lane: 0 })
    expect(byId.dentist).toMatchObject({ column: 4, span: 1, lane: 1 })
    expect(byId.meeting).toMatchObject({ column: 4, span: 1, lane: 2 })
    expect(byId.birthday).toMatchObject({ column: 5, span: 1, lane: 1 })
  })

  it('clips events that continue from or into other weeks', () => {
    // 11월 27일 ~ 12월 1일.
    const long: Item = { id: 'long', span: { start: new Date(2026, 10, 27), end: at(2), allDay: true } }
    const [segment] = layoutWeek([long], week, spanOf)
    expect(segment).toMatchObject({ column: 0, span: 3, continuesBefore: true, continuesAfter: false })
    const [next] = layoutWeek([allDay('next', 5, 9)], week, spanOf)
    expect(next).toMatchObject({ column: 6, span: 1, continuesAfter: true })
    expect(layoutWeek([allDay('other', 7, 8)], week, spanOf)).toEqual([])
  })

  it('counts events hidden by the lane limit per day', () => {
    const items = [timed('a', 1, 9, 10), timed('b', 1, 10, 11), timed('c', 1, 11, 12), timed('d', 1, 12, 13)]
    const hidden = hiddenPerDay(layoutWeek(items, week, spanOf), 3)
    expect(hidden).toEqual([0, 0, 1, 0, 0, 0, 0])
  })
})

describe('layoutDay (주 보기)', () => {
  it('puts overlapping events side by side', () => {
    const items = [timed('a', 3, 9, 11), timed('b', 3, 10, 12), timed('c', 3, 11, 13), timed('d', 3, 14, 15)]
    const blocks = Object.fromEntries(layoutDay(items, '2026-12-03', spanOf).map((block) => [block.item.id, block]))
    expect(blocks.a).toMatchObject({ top: 540, height: 120, column: 0, columns: 2 })
    expect(blocks.b).toMatchObject({ column: 1, columns: 2 })
    // a가 끝나면 그 열을 다시 쓴다.
    expect(blocks.c).toMatchObject({ column: 0, columns: 2 })
    expect(blocks.d).toMatchObject({ column: 0, columns: 1 })
  })

  it('clips events crossing midnight and skips all-day ones', () => {
    const late: Item = { id: 'late', span: { start: at(3, 23), end: at(4, 1), allDay: false } }
    const [today] = layoutDay([late, allDay('x', 3, 4)], '2026-12-03', spanOf)
    expect(today).toMatchObject({ top: 1380, height: 60 })
    const [tomorrow] = layoutDay([late], '2026-12-04', spanOf)
    expect(tomorrow).toMatchObject({ top: 0, height: 60 })
  })
})
