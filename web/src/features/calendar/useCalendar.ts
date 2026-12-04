import { useCallback, useEffect, useRef, useState } from 'react'
import type { CalendarSettings } from '../../shared/types/CalendarSettings'
import type { CalendarUpdate } from '../../shared/types/CalendarUpdate'
import type { CalendarView } from '../../shared/types/CalendarView'
import type { EventView } from '../../shared/types/EventView'
import type { ScheduleRun } from '../../shared/types/ScheduleRun'
import type { SyncStatus } from '../../shared/types/SyncStatus'
import { calendarApi } from './api'
import { subscribeCalendar } from './socket'

const OVERLAY_KEY = 'calendar.showSchedules'

function loadOverlay(): boolean {
  try {
    return localStorage.getItem(OVERLAY_KEY) !== 'false'
  } catch {
    return true
  }
}

/** 캘린더 페이지의 서버 상태: 캘린더 목록, 보고 있는 기간의 일정, 설정, 동기화 상태. */
export function useCalendar(token: string, range: { from: string; to: string }) {
  const [calendars, setCalendars] = useState<CalendarView[]>([])
  const [events, setEvents] = useState<EventView[]>([])
  const [runs, setRuns] = useState<ScheduleRun[]>([])
  const [settings, setSettings] = useState<CalendarSettings | null>(null)
  const [sync, setSync] = useState<SyncStatus | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [showSchedules, setShowSchedules] = useState(loadOverlay)
  const latest = useRef(0)

  const loadEvents = useCallback(() => {
    const request = ++latest.current
    return calendarApi.events(token, range.from, range.to, showSchedules).then(
      (list) => {
        // 기간을 빨리 넘기면 늦게 온 이전 응답은 버린다.
        if (request !== latest.current) return
        setEvents(list.events)
        setRuns(list.schedule_runs)
        setError(null)
      },
      (cause: unknown) => {
        if (request === latest.current) setError(`일정을 불러올 수 없습니다: ${String(cause)}`)
      },
    )
  }, [token, range.from, range.to, showSchedules])

  const loadCalendars = useCallback(
    () =>
      Promise.all([calendarApi.calendars(token), calendarApi.settings(token)]).then(
        ([list, view]) => {
          setCalendars(list)
          setSettings(view.settings)
          setSync(view.sync)
        },
        (cause: unknown) => setError(`캘린더를 불러올 수 없습니다: ${String(cause)}`),
      ),
    [token],
  )

  useEffect(() => {
    void loadEvents()
  }, [loadEvents])

  // 페이지를 열 때 캘린더 목록을 읽고 동기화한다.
  useEffect(() => {
    void loadCalendars()
    void calendarApi.sync(token).catch(() => {})
  }, [token, loadCalendars])

  useEffect(
    () =>
      subscribeCalendar(token, (notice) => {
        if (notice.type === 'events_changed') {
          void loadEvents()
          void loadCalendars()
        } else if (notice.type === 'sync_status') {
          setSync(notice.status)
        }
      }),
    [token, loadEvents, loadCalendars],
  )

  /** 실패하면 오류를 보여 주고 `false`. */
  const attempt = useCallback(async (label: string, action: () => Promise<unknown>): Promise<boolean> => {
    try {
      await action()
      setError(null)
      return true
    } catch (cause) {
      setError(`${label}: ${cause instanceof Error ? cause.message : String(cause)}`)
      return false
    }
  }, [])

  const updateCalendar = (id: string, update: CalendarUpdate) =>
    attempt('캘린더를 바꾸지 못했습니다', async () => {
      const next = await calendarApi.updateCalendar(token, id, update)
      setCalendars((list) => list.map((item) => (item.id === next.id ? next : item)))
      if (update.enabled !== undefined) await loadEvents()
    })

  const saveSettings = (next: CalendarSettings) =>
    attempt('설정을 저장하지 못했습니다', async () => {
      const view = await calendarApi.saveSettings(token, next)
      setSettings(view.settings)
      await loadCalendars()
    })

  const syncNow = () => attempt('동기화하지 못했습니다', () => calendarApi.sync(token))

  const toggleSchedules = () =>
    setShowSchedules((value) => {
      try {
        localStorage.setItem(OVERLAY_KEY, String(!value))
      } catch {
        // 저장하지 못해도 이번 화면에서는 바뀐다.
      }
      return !value
    })

  return {
    calendars,
    events,
    runs: showSchedules ? runs : [],
    settings,
    sync,
    error,
    setError,
    showSchedules,
    toggleSchedules,
    reload: loadEvents,
    attempt,
    updateCalendar,
    saveSettings,
    syncNow,
  }
}

export type CalendarData = ReturnType<typeof useCalendar>
