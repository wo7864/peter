import { useCallback, useEffect, useState } from 'react'
import { getJson, postJson } from '../../shared/api/http'
import { usePolled } from '../../shared/api/usePolled'
import type { DeviceInfo } from '../../shared/types/DeviceInfo'

const POLL_MS = 3_000

/** 연결된 디바이스 목록. 에뮬레이터가 켜지고 꺼지는 것을 보려고 주기적으로 다시 읽는다. */
export function useDevices(token: string) {
  const { data, error } = usePolled<DeviceInfo[]>(token, '/api/devices', {
    intervalMs: POLL_MS,
    errorLabel: '디바이스 목록을 읽지 못했습니다',
  })
  return { devices: data, error }
}

/** 이 PC의 AVD 목록과 실행. */
export function useEmulators(token: string) {
  const [names, setNames] = useState<string[] | null>(null)
  const [started, setStarted] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    let alive = true
    getJson<string[]>('/api/emulators', token).then(
      (list) => {
        if (alive) setNames(list)
      },
      (cause: unknown) => {
        if (alive) setError(`에뮬레이터 목록을 읽지 못했습니다: ${String(cause)}`)
      },
    )
    return () => {
      alive = false
    }
  }, [token])

  const start = useCallback(
    (name: string) => {
      setError(null)
      postJson(`/api/emulators/${encodeURIComponent(name)}/start`, token).then(
        () => setStarted(name),
        (cause: unknown) => setError(`실행하지 못했습니다: ${String(cause)}`),
      )
    },
    [token],
  )

  return { names, started, error, start }
}
