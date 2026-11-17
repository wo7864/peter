import type { AccountUsage } from '../../shared/types/AccountUsage'
import type { UsageWindow } from '../../shared/types/UsageWindow'

/** 이 사용률 이상이면 경고로 보여 준다. */
const WARN_PERCENT = 80

export type UsageLevel = 'ok' | 'warn' | 'full'

export interface UsageLine {
  label: string
  percent: number
  /** 초기화 시각 표시. 모르면 `null`. */
  resets: string | null
  level: UsageLevel
}

export function windowLabel(minutes: number | null): string {
  if (minutes === null) return '한도'
  if (minutes === 10080) return '주간'
  if (minutes === 1440) return '일간'
  if (minutes % 60 === 0) return `${minutes / 60}시간`
  return `${minutes}분`
}

/** 오늘이면 시각만, 아니면 월/일과 시각. `resetsAt`은 Unix 초. */
export function resetText(resetsAt: number | null, now: Date): string | null {
  if (resetsAt === null) return null
  const date = new Date(resetsAt * 1000)
  const time = date.toLocaleTimeString('ko-KR', { hour: '2-digit', minute: '2-digit', hour12: false })
  if (date.toDateString() === now.toDateString()) return time
  return `${date.getMonth() + 1}/${date.getDate()} ${time}`
}

function line(window: UsageWindow, reached: boolean, now: Date): UsageLine {
  const percent = Math.round(window.used_percent)
  const level: UsageLevel = reached || percent >= 100 ? 'full' : percent >= WARN_PERCENT ? 'warn' : 'ok'
  return { label: windowLabel(window.window_minutes), percent, resets: resetText(window.resets_at, now), level }
}

/** 상단 바에 보여 줄 한도 창들(주 창, 보조 창 순). */
export function usageLines(usage: AccountUsage, now: Date = new Date()): UsageLine[] {
  const reached = usage.limit_reached !== null
  return [usage.primary, usage.secondary]
    .filter((window): window is UsageWindow => window !== null)
    .map((window) => line(window, reached && window.used_percent >= 100, now))
}
