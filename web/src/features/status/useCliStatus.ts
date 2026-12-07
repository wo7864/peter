import { usePolled } from '../../shared/api/usePolled'
import type { ProviderStatus } from '../../shared/types/ProviderStatus'

/** 상태를 펼쳐 볼 때와 접어 둘 때 다시 읽는 간격. */
export const OPEN_POLL_MS = 10_000
export const CLOSED_POLL_MS = 60_000

/** 모델 CLI의 실행 상태. 처음과 `pollMs`마다 다시 읽는다. */
export function useCliStatus(token: string, pollMs: number): ProviderStatus[] | null {
  return usePolled<ProviderStatus[]>(token, '/api/status', { intervalMs: pollMs }).data
}
