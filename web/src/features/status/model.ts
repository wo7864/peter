import type { ProviderStatus } from '../../shared/types/ProviderStatus'

/** 지금 문제가 있는 공급자가 있는지(아직 안 풀린 한도, 시작 점검 경고). 지난 실패는 세지 않는다. */
export function hasTrouble(status: ProviderStatus[] | null, now: Date = new Date()): boolean {
  return (status ?? []).some(
    (provider) =>
      provider.warning !== null || (provider.limited_until !== null && provider.limited_until * 1000 > now.getTime()),
  )
}

export function durationText(ms: number): string {
  if (ms < 1000) return `${ms}ms`
  const seconds = ms / 1000
  if (seconds < 60) return `${seconds.toFixed(1)}초`
  return `${Math.floor(seconds / 60)}분 ${Math.round(seconds % 60)}초`
}
