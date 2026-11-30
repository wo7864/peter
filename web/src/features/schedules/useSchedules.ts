import { useCallback, useEffect, useState } from 'react'
import { deleteRequest, getJson, patchJson, postJson } from '../../shared/api/http'
import type { ScheduleDraft } from '../../shared/types/ScheduleDraft'
import type { ScheduleInfo } from '../../shared/types/ScheduleInfo'
import type { ScheduleUpdate } from '../../shared/types/ScheduleUpdate'

/** 실행 중이거나 자동 진행이 켜져 있을 때는 빠르게, 아니면 느리게 다시 읽는다. */
const ACTIVE_POLL_MS = 4_000
const IDLE_POLL_MS = 15_000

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

  const hasActive = list.some((item) => item.running || item.enabled)

  useEffect(() => {
    void refresh()
    const timer = window.setInterval(() => void refresh(), hasActive ? ACTIVE_POLL_MS : IDLE_POLL_MS)
    return () => window.clearInterval(timer)
  }, [refresh, hasActive])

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

  const update = async (id: string, change: ScheduleUpdate): Promise<ScheduleInfo | null> => {
    const next = await attempt('예약을 바꿀 수 없습니다', () =>
      patchJson<ScheduleInfo>(`/api/schedules/${id}`, token, change),
    )
    if (next) replace(next)
    return next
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

  /** 자동 진행을 켜고, 현재 실행 중이 아니면 즉시 첫 턴을 시작한다. */
  const start = async (schedule: ScheduleInfo): Promise<string | null> => {
    const enabled = schedule.enabled ? schedule : await update(schedule.id, { enabled: true })
    if (!enabled) return null
    if (enabled.running) return enabled.last_session_id
    return await run(schedule.id)
  }

  /** 자동 진행을 끄고, 현재 진행 중인 세션이 있으면 중단 요청을 보낸다. */
  const pause = async (schedule: ScheduleInfo): Promise<boolean> => {
    const disabled = schedule.enabled ? await update(schedule.id, { enabled: false }) : schedule
    if (!disabled) return false
    if (disabled.running && disabled.last_session_id) {
      await attempt('실행 중인 세션을 중단할 수 없습니다', () =>
        postJson<unknown>(`/api/sessions/${disabled.last_session_id}/cancel`, token),
      )
      await refresh()
    }
    return true
  }

  const remove = async (id: string) => {
    const done = await attempt('예약을 삭제할 수 없습니다', () =>
      deleteRequest(`/api/schedules/${id}`, token),
    )
    if (done !== null) setList((previous) => previous.filter((item) => item.id !== id))
  }

  return { list, error, refresh, create, update, run, start, pause, remove }
}
