import { describe, expect, it } from 'vitest'
import type { AccountUsage } from '../../shared/types/AccountUsage'
import { resetText, usageLines, windowLabel } from './model'

const now = new Date(2026, 10, 17, 15, 0)
const seconds = (date: Date) => date.getTime() / 1000

describe('windowLabel', () => {
  it('names common windows', () => {
    expect(windowLabel(300)).toBe('5시간')
    expect(windowLabel(10080)).toBe('주간')
    expect(windowLabel(45)).toBe('45분')
    expect(windowLabel(null)).toBe('한도')
  })
})

describe('resetText', () => {
  it('shows only the time today and the date otherwise', () => {
    expect(resetText(seconds(new Date(2026, 10, 17, 18, 30)), now)).toBe('18:30')
    expect(resetText(seconds(new Date(2026, 10, 24, 9, 5)), now)).toBe('11/24 09:05')
    expect(resetText(null, now)).toBeNull()
  })
})

describe('usageLines', () => {
  const usage: AccountUsage = {
    plan: 'plus',
    primary: { used_percent: 12.4, window_minutes: 300, resets_at: seconds(new Date(2026, 10, 17, 18, 30)) },
    secondary: { used_percent: 85, window_minutes: 10080, resets_at: null },
    limit_reached: null,
  }

  it('lists primary then secondary with warning levels', () => {
    expect(usageLines(usage, now)).toEqual([
      { label: '5시간', percent: 12, resets: '18:30', level: 'ok' },
      { label: '주간', percent: 85, resets: null, level: 'warn' },
    ])
  })

  it('skips missing windows and marks a reached limit', () => {
    const reached: AccountUsage = {
      ...usage,
      primary: { used_percent: 100, window_minutes: 300, resets_at: null },
      secondary: null,
      limit_reached: 'rate_limit_reached',
    }
    expect(usageLines(reached, now)).toEqual([{ label: '5시간', percent: 100, resets: null, level: 'full' }])
  })
})
