import { useEffect, useState, type ReactNode } from 'react'
import { getJson, HttpError } from '../../shared/api/http'

const RETRY_MS = 2_000

/** 토큰으로 서버 인증을 확인한 뒤에만 `children`을 보여준다. 서버가 아직 없으면 주기적으로 다시 확인한다. */
export function AuthGate({
  children,
  onUnauthorized,
  waiting,
}: {
  children: ReactNode
  /** 확인 중이거나 서버에 닿지 않을 때 보여 줄 화면. */
  waiting: ReactNode
  /** 토큰이 틀렸을 때(서버가 다시 켜져 바뀜). */
  onUnauthorized: () => void
}) {
  const [ok, setOk] = useState(false)

  useEffect(() => {
    let cancelled = false
    let timer: number | undefined
    const check = () =>
      getJson('/api/health')
        .then(() => !cancelled && setOk(true))
        .catch((error: unknown) => {
          if (cancelled) return
          if (error instanceof HttpError && error.status === 401) onUnauthorized()
          else timer = window.setTimeout(check, RETRY_MS)
        })
    void check()
    return () => {
      cancelled = true
      window.clearTimeout(timer)
    }
  }, [onUnauthorized])

  return ok ? children : waiting
}
