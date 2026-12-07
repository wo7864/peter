import { useCallback, useEffect, useRef, useState } from 'react'
import { deleteRequest, patchJson, postJson } from '../../shared/api/http'
import { usePolled } from '../../shared/api/usePolled'
import type { ScheduleDraft } from '../../shared/types/ScheduleDraft'
import type { ScheduleInfo } from '../../shared/types/ScheduleInfo'
import type { ScheduleUpdate } from '../../shared/types/ScheduleUpdate'

/** 서버가 예약을 실행해도 알림이 없으므로 목록을 이 간격으로 다시 읽는다. 실행 중이거나 자동 진행이 켜져 있으면 빠르게 읽는다. */
const ACTIVE_POLL_MS = 4_000
const IDLE_POLL_MS = 15_000
const EMPTY: ScheduleInfo[] = []

/** 예약 실행 목록과 조작. */
export function useSchedules() {
  const polled = usePolled<ScheduleInfo[]>('/api/schedules', {
    intervalMs: (data) =>
      data?.some((item) => item.running || item.enabled) ? ACTIVE_POLL_MS : IDLE_POLL_MS,
    errorLabel: '예약 목록을 불러올 수 없습니다',
  })
  // 조작 오류는 그때의 목록에 묶어 둔다. 목록을 새로 읽으면 사라진다.
  const [failure, setFailure] = useState<{ message: string; list: ScheduleInfo[] | null } | null>(null)
  const list = polled.data ?? EMPTY
  const error = (failure && failure.list === polled.data ? failure.message : null) ?? polled.error
  const refresh = polled.refresh
  const dataRef = useRef(polled.data)
  useEffect(() => {
    dataRef.current = polled.data
  })
  const setList = (update: (previous: ScheduleInfo[]) => ScheduleInfo[]) =>
    polled.setData((previous) => update(previous ?? []))

  const replace = (next: ScheduleInfo) =>
    setList((previous) => previous.map((item) => (item.id === next.id ? next : item)))

  /** 실패하면 오류를 보여 주고 `null`. */
  const attempt = useCallback(async <T>(label: string, action: () => Promise<T>): Promise<T | null> => {
    try {
      const result = await action()
      setFailure(null)
      return result
    } catch (cause) {
      setFailure({ message: `${label}: ${String(cause)}`, list: dataRef.current })
      return null
    }
  }, [])

  const create = async (draft: ScheduleDraft): Promise<boolean> => {
    const created = await attempt('예약을 만들 수 없습니다', () =>
      postJson<ScheduleInfo>('/api/schedules', draft),
    )
    if (created) setList((previous) => [...previous, created])
    return created !== null
  }

  const update = async (id: string, change: ScheduleUpdate): Promise<ScheduleInfo | null> => {
    const next = await attempt('예약을 바꿀 수 없습니다', () =>
      patchJson<ScheduleInfo>(`/api/schedules/${id}`, change),
    )
    if (next) replace(next)
    return next
  }

  /** 지금 실행하고, 만든 세션 ID를 돌려준다. */
  const run = async (id: string): Promise<string | null> => {
    const next = await attempt('예약을 실행할 수 없습니다', () =>
      postJson<ScheduleInfo>(`/api/schedules/${id}/run`),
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
        postJson<unknown>(`/api/sessions/${disabled.last_session_id}/cancel`),
      )
      await refresh()
    }
    return true
  }

  const remove = async (id: string) => {
    const done = await attempt('예약을 삭제할 수 없습니다', () =>
      deleteRequest(`/api/schedules/${id}`),
    )
    if (done !== null) setList((previous) => previous.filter((item) => item.id !== id))
  }

  return { list, error, refresh, create, update, run, start, pause, remove }
}
