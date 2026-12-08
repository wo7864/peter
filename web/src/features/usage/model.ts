import type { AccountUsage } from '../../shared/types/AccountUsage'
import type { TokenTally } from '../../shared/types/TokenTally'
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

/** 초기화 시각이 지난 창은 지난 값이라 보이지 않는다(다음 실행이 새 값을 알려 줄 때까지). */
function current(window: UsageWindow | null, now: Date): window is UsageWindow {
  return window !== null && (window.resets_at === null || window.resets_at * 1000 > now.getTime())
}

/** 보여 줄 한도 창들(주 창, 보조 창 순). */
export function usageLines(usage: AccountUsage, now: Date = new Date()): UsageLine[] {
  const reached = usage.limit_reached !== null
  return [usage.primary, usage.secondary]
    .filter((window) => current(window, now))
    .map((window) => line(window, reached && window.used_percent >= 100, now))
}

/** 아직 다 쓴 창이 있을 때만 한도 도달이다. 창이 모두 지났으면 한도도 풀렸다. */
export function limitReached(usage: AccountUsage, now: Date = new Date()): boolean {
  if (usage.limit_reached === null) return false
  const windows = [usage.primary, usage.secondary].filter((window) => window !== null)
  if (windows.length === 0) return true
  return windows.some((window) => current(window, now) && window.used_percent >= 100)
}

const PROVIDER_NAMES: Record<string, string> = { codex: 'Codex', claude: 'Claude', gemini: 'Gemini' }

/** 공급자 이름. 모르면 `null`(하나뿐인 백엔드). */
export function providerLabel(usage: AccountUsage): string | null {
  if (usage.provider === null) return null
  return PROVIDER_NAMES[usage.provider] ?? usage.provider
}

/** 1234 → `1.2k`, 1234567 → `1.2M`. */
export function compactNumber(n: number): string {
  if (n < 1000) return String(n)
  if (n < 1_000_000) return `${(n / 1000).toFixed(1)}k`
  return `${(n / 1_000_000).toFixed(1)}M`
}

/** 서버 실행 뒤 누적 토큰·비용 한 줄(입력은 캐시 읽기 포함). 아직 쓴 적이 없으면 `null`. */
export function tokenText(tally: TokenTally | null): string | null {
  if (tally === null || tally.turns === 0) return null
  const parts = [
    `입력 ${compactNumber(tally.input_tokens + tally.cache_read_tokens)}`,
    `출력 ${compactNumber(tally.output_tokens)}`,
  ]
  if (tally.cost_usd !== null) parts.push(`$${tally.cost_usd.toFixed(2)}`)
  return parts.join(' · ')
}
