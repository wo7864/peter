import { describe, expect, it } from 'vitest'
import type { ScheduleInfo } from '../../shared/types/ScheduleInfo'
import { intervalLabel, scheduleStatus } from './model'

const now = new Date(2026, 10, 18, 12, 0)

function schedule(overrides: Partial<ScheduleInfo>): ScheduleInfo {
  return {
    id: 's',
    name: '보상',
    prompt: 'p',
    interval_minutes: 240,
    enabled: true,
    created_at: 0,
    next_run_at: new Date(2026, 10, 18, 16, 0).getTime(),
    last_run_at: null,
    last_session_id: null,
    running: false,
    ...overrides,
  }
}

describe('intervalLabel', () => {
  it('formats minutes and hours', () => {
    expect(intervalLabel(30)).toBe('30분마다')
    expect(intervalLabel(240)).toBe('4시간마다')
    expect(intervalLabel(90)).toBe('1시간 30분마다')
  })
})

describe('scheduleStatus', () => {
  it('prefers running, then disabled, then the next run time', () => {
    expect(scheduleStatus(schedule({ running: true, enabled: false }), now)).toBe('실행 중')
    expect(scheduleStatus(schedule({ enabled: false }), now)).toBe('꺼짐')
    expect(scheduleStatus(schedule({ next_run_at: 0 }), now)).toBe('곧 실행')
    expect(scheduleStatus(schedule({}), now)).toMatch(/^다음 /)
  })
})
