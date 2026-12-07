import type { ProviderStatus } from '../../shared/types/ProviderStatus'

/** 문제가 있는 공급자가 있는지(한도, 시작 점검 경고, 최근 실행 실패). */
export function hasTrouble(status: ProviderStatus[] | null): boolean {
  return (status ?? []).some(
    (provider) =>
      provider.limited_until !== null ||
      provider.warning !== null ||
      (provider.recent[0] !== undefined && !['completed', 'cancelled'].includes(provider.recent[0].outcome)),
  )
}

export function durationText(ms: number): string {
  if (ms < 1000) return `${ms}ms`
  const seconds = ms / 1000
  if (seconds < 60) return `${seconds.toFixed(1)}초`
  return `${Math.floor(seconds / 60)}분 ${Math.round(seconds % 60)}초`
}
