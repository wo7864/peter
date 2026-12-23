import { useEffect, useRef, useState } from 'react'
import { onNativeReminderClick, sendReminderNotification } from '../../shared/platform/notify'
import { hashOf, onPushOpen, syncPushSubscription } from '../../shared/platform/push'
import { isAppFocused } from '../../shared/platform/window'
import type { Reminder } from '../../shared/types/Reminder'
import { calendarApi } from './api'
import { eventStart, formatDay, formatTime, formatUntil, toKey } from './dates'
import { calendarHash } from './route'
import { subscribeCalendar } from './socket'
import './calendar.css'

const SNOOZE_MINUTES = 10

/** 알림 한 줄: `30분 뒤 치과 정기 검진 · 강남 미소치과`. */
function reminderText(reminder: Reminder, now: Date = new Date()): string {
  const start = eventStart(reminder)
  const when = reminder.all_day ? '오늘' : formatUntil(start, now)
  return [`${when} ${reminder.title}`, reminder.location].filter(Boolean).join(' · ')
}

function missedWhen(reminder: Reminder): string {
  const start = eventStart(reminder)
  return reminder.all_day ? formatDay(start) : `${formatDay(start)} ${formatTime(start)}`
}

function openInCalendar(reminder: Reminder) {
  window.location.hash = calendarHash({ view: 'week', date: toKey(eventStart(reminder)), event: reminder.instance_id })
}

function openReminderTarget(date: string, instanceId: string) {
  window.location.hash = calendarHash({ view: 'week', date, event: instanceId || null })
}

/**
 * 모든 페이지 공통 비서 알림. `/ws/calendar`의 `reminder`를 받아 오른쪽 아래에 카드로 띄우고,
 * 탭이 백그라운드면 브라우저 알림도 띄운다. 접속할 때 놓친 알림을 모아 보여 준다.
 */
export function ReminderCenter() {
  const [active, setActive] = useState<Reminder[]>([])
  const [missed, setMissed] = useState<Reminder[]>([])
  const [error, setError] = useState<string | null>(null)
  const [, setTick] = useState(0)

  useEffect(() => {
    // 서버는 한 번 돌려준 놓친 알림을 다시 주지 않는다. 요청이 겹치면(개발 모드의 이중 실행 등)
    // 뒤에 온 빈 응답이 앞의 목록을 지우지 않도록 합친다.
    calendarApi.missedReminders().then(
      (list) => setMissed((previous) => [...previous, ...list.filter((item) => !previous.some((old) => old.id === item.id))]),
      () => {},
    )
  }, [])

  // 이 기기가 Web Push를 구독 중이면 서버에 다시 알리고(서버 DB 초기화 대비), 알림은 서비스 워커가 띄운다.
  const pushing = useRef(false)
  useEffect(() => {
    let cancelled = false
    const sync = () => {
      void syncPushSubscription().then((on) => {
        if (!cancelled) pushing.current = on
      }).catch(() => {
        if (!cancelled) pushing.current = false
      })
    }
    sync()
    window.addEventListener('online', sync)
    return () => {
      cancelled = true
      window.removeEventListener('online', sync)
    }
  }, [])

  // 푸시 알림을 눌러 이미 열린 앱으로 돌아오면 서비스 워커가 보낸 경로로 이동한다.
  useEffect(
    () =>
      onPushOpen((url) => {
        const hash = hashOf(url)
        if (hash) window.location.hash = hash
      }),
    [],
  )

  // Windows WinRT 토스트 등 OS 네이티브 알림을 클릭했을 때 해당 일정으로 이동한다.
  useEffect(
    () =>
      onNativeReminderClick(({ date, instanceId }) => {
        if (date) openReminderTarget(date, instanceId)
      }),
    [],
  )

  useEffect(
    () =>
      subscribeCalendar((notice) => {
        if (notice.type !== 'reminder') return
        const { reminder } = notice
        setActive((list) => [...list.filter((item) => item.id !== reminder.id), reminder])
        // 창이 트레이에 숨어 있거나 다른 앱을 쓰고 있으면(포커스 없음) OS/브라우저 알림도 띄운다.
        // Web Push를 구독한 기기는 서버가 보낸 푸시를 서비스 워커가 띄우므로 겹쳐 띄우지 않는다.
        void isAppFocused().then((focused) => {
          if (focused || pushing.current) return
          const date = toKey(eventStart(reminder))
          void sendReminderNotification(
            {
              id: reminder.id,
              instanceId: reminder.instance_id,
              date,
              title: 'Peter 일정 알림',
              body: reminderText(reminder),
            },
            () => openInCalendar(reminder),
          )
        })
      }),
    [],
  )

  // "30분 뒤"가 흘러가도록 1분마다 다시 그린다.
  useEffect(() => {
    if (active.length === 0) return
    const timer = window.setInterval(() => setTick((value) => value + 1), 60_000)
    return () => window.clearInterval(timer)
  }, [active.length])

  const dismiss = (id: string) => setActive((list) => list.filter((item) => item.id !== id))
  const snooze = async (reminder: Reminder) => {
    try {
      await calendarApi.snooze(reminder.id, SNOOZE_MINUTES)
      dismiss(reminder.id)
      setMissed((list) => list.filter((item) => item.id !== reminder.id))
      setError(null)
    } catch (cause) {
      setError(`다시 알림을 설정하지 못했습니다: ${String(cause)}`)
    }
  }

  if (active.length === 0 && missed.length === 0) return null
  return (
    <div className="reminders" aria-live="polite">
      {missed.length > 0 && (
        <section className="reminder missed" aria-label="놓친 알림">
          <div className="reminder-head">
            <b>놓친 알림 {missed.length}건</b>
            <button type="button" className="tiny" onClick={() => setMissed([])} aria-label="놓친 알림 닫기">
              ✕
            </button>
          </div>
          <ul>
            {missed.map((reminder) => (
              <li key={reminder.id}>
                <button type="button" className="link" onClick={() => openInCalendar(reminder)}>
                  {reminder.title}
                </button>
                <span className="muted"> · {missedWhen(reminder)}</span>
              </li>
            ))}
          </ul>
        </section>
      )}
      {active.map((reminder) => (
        <section key={reminder.id} className="reminder" aria-label="일정 알림">
          <div className="reminder-head">
            <span className="assistant">◎ Peter</span>
            <span className="muted">일정 알림</span>
          </div>
          <p>{reminderText(reminder)}</p>
          <div className="acts">
            <button type="button" onClick={() => openInCalendar(reminder)}>
              일정 보기
            </button>
            <button type="button" onClick={() => void snooze(reminder)}>
              {SNOOZE_MINUTES}분 뒤 다시 알림
            </button>
            <button type="button" onClick={() => dismiss(reminder.id)}>
              닫기
            </button>
          </div>
        </section>
      ))}
      {error && <p className="hint error">{error}</p>}
    </div>
  )
}
