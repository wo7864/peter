import { describe, expect, it } from 'vitest'
import { dayLabel, monthLabel, shiftMonth, statusLine, versus } from './model'

describe('ledger model', () => {
  it('moves months across years', () => {
    expect(shiftMonth('2026-12', 1)).toBe('2027-01')
    expect(shiftMonth('2026-01', -1)).toBe('2025-12')
  })

  it('labels', () => {
    expect(monthLabel('2026-12')).toBe('2026년 12월')
    expect(dayLabel('2026-12-13')).toBe('12월 13일 일')
  })

  it('warns when the chat window is missing', () => {
    const status = { chat_title: '삼성카드', auto_interval_secs: 180, last_scan_at: '2026-12-13 20:30:00', last_result: 'not_found' as const, last_message: '창 없음', last_added: 0, label_error: null }
    expect(statusLine(status)).toEqual({ text: '20:30 창 없음', warn: true })
  })
})

describe('settlement compare', () => {
  it('compares with a base and skips when there is none', () => {
    expect(versus(15000, 10000)).toBe('50% 많음')
    expect(versus(5000, 10000)).toBe('50% 적음')
    expect(versus(10000, 10000)).toBe('같음')
    expect(versus(5000, null)).toBeNull()
    expect(versus(5000, 0)).toBeNull()
  })
})
