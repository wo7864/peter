import { describe, expect, it } from 'vitest'
import { addMonths, formatWhen, fromLocalInput, monthWeeks, shiftView, viewRange, viewTitle } from './dates'
import { calendarHash, parseCalendarHash } from './route'

describe('calendar route', () => {
  it('parses view, date and selected event', () => {
    expect(parseCalendarHash('#calendar', '2026-11-30')).toEqual({ view: 'month', date: '2026-11-30', event: null })
    expect(parseCalendarHash('#calendar/week/2026-12-03', '2026-11-30')).toEqual({
      view: 'week',
      date: '2026-12-03',
      event: null,
    })
    const id = 'abc@2026-12-08T00:00:00Z'
    const hash = calendarHash({ view: 'list', date: '2026-12-08', event: id })
    expect(hash).toBe('#calendar/list/2026-12-08/abc%402026-12-08T00%3A00%3A00Z')
    expect(parseCalendarHash(hash, '2026-11-30').event).toBe(id)
  })

  it('parses the phone-only day view', () => {
    expect(parseCalendarHash('#calendar/day/2026-12-24', '2026-11-30').view).toBe('day')
  })

  it('falls back on unknown views and invalid dates', () => {
    expect(parseCalendarHash('#calendar/year/2026-02-30', '2026-11-30')).toEqual({
      view: 'month',
      date: '2026-11-30',
      event: null,
    })
  })
})

describe('dates', () => {
  it('covers whole weeks in the month view', () => {
    const weeks = monthWeeks('2026-11-15')
    expect(weeks).toHaveLength(5)
    expect(weeks[0][0]).toBe('2026-11-01')
    expect(weeks[4][6]).toBe('2026-12-05')
    expect(viewRange('month', '2026-11-15')).toEqual({ from: '2026-11-01', to: '2026-12-06' })
    expect(viewRange('week', '2026-12-03')).toEqual({ from: '2026-11-29', to: '2026-12-06' })
    expect(viewTitle('week', '2026-12-03')).toBe('2026년 11월 29일 – 12월 5일')
    expect(addMonths('2026-01-31', 1)).toBe('2026-02-28')
  })

  it('formats event times like the mockup', () => {
    const start = fromLocalInput('2026-12-03T15:00')
    const end = fromLocalInput('2026-12-03T16:00')
    expect(formatWhen({ start, end, all_day: false })).toBe('12월 3일 (목) 오후 3:00 – 4:00')
    expect(formatWhen({ start: '2026-12-04', end: '2026-12-05', all_day: true })).toBe('12월 4일 (금) 종일')
  })
})

describe('day view', () => {
  it('covers one day, steps by a day and titles the date', () => {
    expect(viewRange('day', '2026-12-31')).toEqual({ from: '2026-12-31', to: '2027-01-01' })
    expect(shiftView('day', '2026-12-31', 1)).toBe('2027-01-01')
    expect(shiftView('day', '2026-12-01', -1)).toBe('2026-11-30')
    expect(viewTitle('day', '2026-12-24')).toBe('12월 24일 (목)')
  })
})
