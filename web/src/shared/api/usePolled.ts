import { useCallback, useEffect, useRef, useState } from 'react'
import { getJson } from './http'

export interface PolledOptions<T> {
  /** 이 간격(밀리초)마다 다시 읽는다. 함수면 지금 값을 보고 정한다(예: 진행 중일 때만 빠르게). */
  intervalMs: number | ((data: T | null) => number)
  /** 실패했을 때 오류 앞에 붙일 설명. 없으면 실패를 조용히 넘기고 이전 값을 그대로 둔다. */
  errorLabel?: string
  /** 이 값이 바뀌면 바로 다시 읽는다(예: 턴이 끝났을 때). */
  reloadKey?: unknown
  /** 새 값이 이전 값과 같으면 이전 객체를 돌려줘 불필요한 다시 그리기를 막는다. */
  keep?: (previous: T, next: T) => T
}

export interface Polled<T> {
  data: T | null
  error: string | null
  /** 기다리지 않고 지금 다시 읽는다. */
  refresh: () => Promise<void>
  /** 서버 응답을 기다리지 않고 화면의 값을 먼저 바꾼다(다음 읽기에 서버 값으로 덮인다). */
  setData: (update: (previous: T | null) => T | null) => void
}

type State<T> = { path: string; data: T | null; error: string | null }

/**
 * `path`를 읽고 `intervalMs`마다 다시 읽는다. 실패해도 마지막으로 읽은 값은 남긴다.
 * `path`가 `null`이면 읽지 않는다. 다른 `path`로 바뀌면 이전 경로의 값은 보이지 않는다.
 */
export function usePolled<T>(path: string | null, options: PolledOptions<T>): Polled<T> {
  const { errorLabel, reloadKey, keep } = options
  const [state, setState] = useState<State<T> | null>(null)
  const current = state !== null && state.path === path ? state : null
  const intervalMs =
    typeof options.intervalMs === 'function' ? options.intervalMs(current?.data ?? null) : options.intervalMs
  // 호출할 때마다 바뀌는 옵션은 ref로 들고 있어 읽기 효과가 다시 돌지 않게 한다.
  const latest = useRef({ errorLabel, keep })
  useEffect(() => {
    latest.current = { errorLabel, keep }
  })
  // 자동 갱신과 수동 재시도가 겹쳐도 이미 반영한 응답이나 직접 저장한 값보다
  // 오래된 요청이 나중에 도착해 화면을 되돌리지 않게 한다.
  const issued = useRef(0)
  const applied = useRef(0)
  const load = useRef<() => Promise<void>>(() => Promise.resolve())

  useEffect(() => {
    if (path === null) return
    let cancelled = false
    load.current = () => {
      const request = ++issued.current
      return getJson<T>(path).then(
        (data) => {
          if (cancelled || request < applied.current) return
          applied.current = request
          setState((previous) => {
            const before = previous?.path === path ? previous.data : null
            const { keep } = latest.current
            return { path, data: before !== null && keep ? keep(before, data) : data, error: null }
          })
        },
        (cause: unknown) => {
          const { errorLabel } = latest.current
          if (cancelled || request < applied.current || errorLabel === undefined) return
          applied.current = request
          const message = cause instanceof Error ? cause.message : String(cause)
          setState((previous) => ({
            path,
            data: previous?.path === path ? previous.data : null,
            error: `${errorLabel}: ${message}`,
          }))
        },
      )
    }
    void load.current()
    const timer = window.setInterval(() => void load.current(), intervalMs)
    return () => {
      cancelled = true
      window.clearInterval(timer)
    }
  }, [path, intervalMs, reloadKey])

  const refresh = useCallback(() => load.current(), [])
  const setData = useCallback(
    (update: (previous: T | null) => T | null) => {
      if (path === null) return
      applied.current = ++issued.current
      setState((previous) => ({
        path,
        data: update(previous?.path === path ? previous.data : null),
        error: previous?.path === path ? previous.error : null,
      }))
    },
    [path],
  )

  return { data: current?.data ?? null, error: current?.error ?? null, refresh, setData }
}
