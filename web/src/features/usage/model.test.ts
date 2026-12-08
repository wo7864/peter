import { describe, expect, it } from 'vitest'
import type { AccountUsage } from '../../shared/types/AccountUsage'
import { compactNumber, limitReached, providerLabel, resetText, tokenText, usageLines, windowLabel } from './model'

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
    provider: null,
    model: null,
    tokens: null,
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
    expect(limitReached(reached, now)).toBe(true)
  })

  it('hides a window past its reset and the limit it set', () => {
    const stale: AccountUsage = {
      ...usage,
      primary: { used_percent: 100, window_minutes: 300, resets_at: seconds(new Date(2026, 10, 17, 3, 30)) },
      limit_reached: 'rejected',
    }
    expect(usageLines(stale, now).map((line) => line.label)).toEqual(['주간'])
    expect(limitReached(stale, now)).toBe(false)
  })
})

describe('provider usage', () => {
  const base: AccountUsage = {
    provider: 'claude',
    model: 'claude-opus-5-5',
    plan: null,
    primary: null,
    secondary: null,
    limit_reached: null,
    tokens: null,
  }

  it('names known providers', () => {
    expect(providerLabel(base)).toBe('Claude')
    expect(providerLabel({ ...base, provider: 'other' })).toBe('other')
    expect(providerLabel({ ...base, provider: null })).toBeNull()
  })

  it('summarizes tokens and cost', () => {
    expect(compactNumber(999)).toBe('999')
    expect(compactNumber(12_345)).toBe('12.3k')
    expect(compactNumber(2_500_000)).toBe('2.5M')
    expect(tokenText(null)).toBeNull()
    const tally = { turns: 2, input_tokens: 1000, output_tokens: 500, cache_read_tokens: 11_000, cost_usd: 0.4213 }
    expect(tokenText(tally)).toBe('입력 12.0k · 출력 500 · $0.42')
    expect(tokenText({ ...tally, cost_usd: null })).toBe('입력 12.0k · 출력 500')
  })
})
