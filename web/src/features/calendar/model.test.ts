import { describe, expect, it } from 'vitest'
import { buildRecurrence, describeRecurrence, emptyRepeat, groupRuns, parseRecurrence } from './model'

// 2026-12-08은 둘째 주 화요일이다.
const day = '2026-12-08'

describe('recurrence form', () => {
  it('builds rules from the editor', () => {
    expect(buildRecurrence(emptyRepeat(day), day)).toEqual([])
    expect(buildRecurrence({ ...emptyRepeat(day), kind: 'weekly', weekdays: [4, 2] }, day)).toEqual([
      'RRULE:FREQ=WEEKLY;BYDAY=TU,TH',
    ])
    expect(
      buildRecurrence({ ...emptyRepeat(day), kind: 'monthly-weekday', end: { kind: 'count', count: 6 } }, day),
    ).toEqual(['RRULE:FREQ=MONTHLY;BYDAY=2TU;COUNT=6'])
    expect(
      buildRecurrence({ ...emptyRepeat(day), kind: 'daily', interval: 2, end: { kind: 'until', date: '2026-12-31' } }, day),
    ).toEqual(['RRULE:FREQ=DAILY;INTERVAL=2;UNTIL=20261231'])
  })

  it('reads stored rules back and describes them', () => {
    expect(parseRecurrence(['RRULE:FREQ=WEEKLY;BYDAY=TU'], day)).toMatchObject({ kind: 'weekly', weekdays: [2] })
    expect(parseRecurrence(['RRULE:FREQ=WEEKLY;BYDAY=TU;UNTIL=20261214T235959Z'], day).end).toEqual({
      kind: 'until',
      date: '2026-12-14',
    })
    expect(parseRecurrence(['RRULE:FREQ=MONTHLY;BYMONTHDAY=-1'], day).kind).toBe('custom')
    expect(describeRecurrence(['RRULE:FREQ=WEEKLY;BYDAY=TU'], day)).toBe('매주 화요일')
    expect(describeRecurrence(['RRULE:FREQ=MONTHLY;BYDAY=2TU;COUNT=6'], day)).toBe('매월 2번째 화요일, 6회')
    expect(describeRecurrence([], day)).toBe('')
  })
})

describe('groupRuns', () => {
  it('같은 예약의 같은 날 회차를 하나로 묶는다', () => {
    const at = new Date(2026, 11, 9, 12, 0).getTime()
    const runs = [0, 1, 2].map((minute) => ({ schedule_id: 's1', name: '게임', at: at + minute * 60_000, past: true }))
    const other = { schedule_id: 's2', name: '다른 예약', at, past: false }
    const nextDay = { schedule_id: 's1', name: '게임', at: at + 24 * 3_600_000, past: false }
    const items = groupRuns([...runs, other, nextDay])
    expect(items.map((item) => (item.kind === 'run' ? item.runs.length : 0))).toEqual([3, 1, 1])
  })
})
