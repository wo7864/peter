import { usePolled } from '../../shared/api/usePolled'
import type { AccountUsage } from '../../shared/types/AccountUsage'

const POLL_MS = 60_000
const EMPTY: AccountUsage[] = []

/** 공급자별 사용량. 처음, 1분마다, 그리고 `refreshKey`가 바뀔 때(턴 종료 등) 다시 읽는다. 사용량은 부가 정보라 실패하면 이전 값을 둔다. */
export function useAccountUsage(token: string, refreshKey: unknown): AccountUsage[] {
  return usePolled<AccountUsage[]>(token, '/api/usages', { intervalMs: POLL_MS, reloadKey: refreshKey }).data ?? EMPTY
}
