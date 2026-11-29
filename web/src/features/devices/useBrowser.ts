import { useCallback, useEffect, useState } from 'react'
import { getJson, postJson } from '../../shared/api/http'
import type { BrowserNavigation } from '../../shared/types/BrowserNavigation'
import type { BrowserStatus } from '../../shared/types/BrowserStatus'

const POLL_MS = 2_000

/** 내장 브라우저 상태(실행 여부, 현재 탭 URL)와 실행·이동. */
export function useBrowser(token: string) {
  const [status, setStatus] = useState<BrowserStatus | null>(null)
  const [starting, setStarting] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const load = useCallback(
    () =>
      getJson<BrowserStatus>('/api/browser', token).then(
        (next) => setStatus(next),
        (cause: unknown) => setError(`브라우저 상태를 읽지 못했습니다: ${String(cause)}`),
      ),
    [token],
  )

  useEffect(() => {
    let alive = true
    const tick = () => {
      if (alive) void load()
    }
    tick()
    const timer = window.setInterval(tick, POLL_MS)
    return () => {
      alive = false
      window.clearInterval(timer)
    }
  }, [load])

  const start = useCallback(() => {
    setStarting(true)
    setError(null)
    postJson('/api/browser/start', token)
      .then(load, (cause: unknown) => setError(`브라우저를 실행하지 못했습니다: ${String(cause)}`))
      .finally(() => setStarting(false))
  }, [token, load])

  const navigate = useCallback(
    (to: BrowserNavigation) => {
      setError(null)
      postJson('/api/browser/navigate', token, to).then(load, (cause: unknown) =>
        setError(`이동하지 못했습니다: ${String(cause)}`),
      )
    },
    [token, load],
  )

  const resize = useCallback(
    (width: number, height: number) => {
      void postJson('/api/browser/resize', token, { width, height }).catch(() => {
        // 리사이즈 실패는 치명적이지 않으므로 조용히 무시한다.
      })
    },
    [token],
  )

  const focus = useCallback(() => {
    setError(null)
    postJson('/api/browser/focus', token).then(load, (cause: unknown) =>
      setError(`브라우저 창을 앞으로 가져오지 못했습니다: ${String(cause)}`),
    )
  }, [token, load])

  return { status, starting, error, start, navigate, resize, focus }
}
