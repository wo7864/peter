import { useCallback, useEffect, useState } from 'react'
import { deleteRequest, getJson, patchJson, postJson } from '../../shared/api/http'
import type { ScheduleDraft } from '../../shared/types/ScheduleDraft'
import type { ScheduleInfo } from '../../shared/types/ScheduleInfo'
import type { ScheduleUpdate } from '../../shared/types/ScheduleUpdate'

/** 서버가 예약을 실행해도 알림이 없으므로 목록을 이 간격으로 다시 읽는다. */
const POLL_MS = 30_000

/** 예약 실행 목록과 조작. */
export function useSchedules(token: string) {
  const [list, setList] = useState<ScheduleInfo[]>([])
  const [error, setError] = useState<string | null>(null)

  const refresh = useCallback(
    () =>
      getJson<ScheduleInfo[]>('/api/schedules', token).then(
        (next) => {
          setList(next)
          setError(null)
        },
        (cause: unknown) => setError(`예약 목록을 불러올 수 없습니다: ${String(cause)}`),
      ),
    [token],
  )

  useEffect(() => {
    void refresh()
    const timer = window.setInterval(() => void refresh(), POLL_MS)
    return () => window.clearInterval(timer)
  }, [refresh])

  const replace = (next: ScheduleInfo) =>
    setList((previous) => previous.map((item) => (item.id === next.id ? next : item)))

  /** 실패하면 오류를 보여 주고 `null`. */
  const attempt = useCallback(async <T>(label: string, action: () => Promise<T>): Promise<T | null> => {
    try {
      const result = await action()
      setError(null)
      return result
    } catch (cause) {
      setError(`${label}: ${String(cause)}`)
      return null
    }
  }, [])

  const create = async (draft: ScheduleDraft): Promise<boolean> => {
    const created = await attempt('예약을 만들 수 없습니다', () =>
      postJson<ScheduleInfo>('/api/schedules', token, draft),
    )
    if (created) setList((previous) => [...previous, created])
    return created !== null
  }

  const update = async (id: string, change: ScheduleUpdate) => {
    const next = await attempt('예약을 바꿀 수 없습니다', () =>
      patchJson<ScheduleInfo>(`/api/schedules/${id}`, token, change),
    )
    if (next) replace(next)
  }

  /** 지금 실행하고, 만든 세션 ID를 돌려준다. */
  const run = async (id: string): Promise<string | null> => {
    const next = await attempt('예약을 실행할 수 없습니다', () =>
      postJson<ScheduleInfo>(`/api/schedules/${id}/run`, token),
    )
    if (!next) return null
    replace(next)
    return next.last_session_id
  }

  const remove = async (id: string) => {
    const done = await attempt('예약을 삭제할 수 없습니다', () =>
      deleteRequest(`/api/schedules/${id}`, token),
    )
    if (done !== null) setList((previous) => previous.filter((item) => item.id !== id))
  }

  return { list, error, refresh, create, update, run, remove }
}
