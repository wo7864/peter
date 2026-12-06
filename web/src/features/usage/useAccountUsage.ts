import { useEffect, useState } from 'react'
import { getJson } from '../../shared/api/http'
import type { AccountUsage } from '../../shared/types/AccountUsage'

const POLL_MS = 60_000

/** 공급자별 사용량. 처음, 1분마다, 그리고 `refreshKey`가 바뀔 때(턴 종료 등) 다시 읽는다. */
export function useAccountUsage(token: string, refreshKey: unknown): AccountUsage[] {
  const [usages, setUsages] = useState<AccountUsage[]>([])

  useEffect(() => {
    let cancelled = false
    const load = () =>
      getJson<AccountUsage[]>('/api/usages', token).then(
        (next) => {
          if (!cancelled) setUsages(next)
        },
        // 사용량은 부가 정보라 실패하면 이전 값을 그대로 둔다.
        () => undefined,
      )
    void load()
    const timer = window.setInterval(() => void load(), POLL_MS)
    return () => {
      cancelled = true
      window.clearInterval(timer)
    }
  }, [token, refreshKey])

  return usages
}
