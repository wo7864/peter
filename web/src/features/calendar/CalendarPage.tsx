import { useEffect, useMemo, useState } from 'react'
import { getNotificationPermission, requestNotificationPermission } from '../../shared/platform/notify'
import { pushSupported } from '../../shared/platform/push'
import type { EditScope } from '../../shared/types/EditScope'
import type { EventView } from '../../shared/types/EventView'
import type { ScheduleRun } from '../../shared/types/ScheduleRun'
import { calendarApi } from './api'
import { EventEditor, ScopeDialog, SettingsDialog, type EditorResult } from './Dialogs'
import { EventDetail, RunDetail } from './EventDetail'
import { CalendarSidebar } from './Sidebar'
import { ListView, MonthView, WeekView } from './Views'
import { shiftView, todayKey, viewRange, viewTitle, type ViewMode } from './dates'
import { itemsOf, startDay, type CalendarItem } from './model'
import { useCalendarRoute } from './route'
import { useCalendar } from './useCalendar'
import './calendar.css'

const VIEW_LABEL: Record<ViewMode, string> = { month: '월', week: '주', list: '목록' }

type Editor = { event: EventView | null; day: string; hour?: number }
type PendingScope =
  | { action: '삭제'; event: EventView }
  | { action: '수정'; event: EventView; result: Extract<EditorResult, { mode: 'edit' }> }

interface Props {
  token: string
  onOpenSession: (id: string) => void
}

/** 캘린더 페이지: 왼쪽 목록·작은 달력, 가운데 월·주·목록 보기, 오른쪽 상세. */
export function CalendarPage({ token, onOpenSession }: Props) {
  const [route, navigate] = useCalendarRoute()
  const range = useMemo(() => viewRange(route.view, route.date), [route.view, route.date])
  const data = useCalendar(token, range)
  const [editor, setEditor] = useState<Editor | null>(null)
  const [pending, setPending] = useState<PendingScope | null>(null)
  const [settingsOpen, setSettingsOpen] = useState(false)
  const [selectedRun, setSelectedRun] = useState<ScheduleRun | null>(null)
  const [fetched, setFetched] = useState<EventView | null>(null)

  // 처음 열 때 알림 권한이 미결정이면 요청한다(백그라운드/트레이 비서 알림용).
  // Web Push 기기(아이폰 PWA)는 사용자 탭에서만 권한을 물을 수 있어 사이드바의 "알림 켜기"로 켠다.
  useEffect(() => {
    if (pushSupported()) return
    void getNotificationPermission().then((permission) => {
      if (permission === 'default') void requestNotificationPermission()
    })
  }, [])

  const hidden = useMemo(
    () => new Set(data.calendars.filter((calendar) => !calendar.visible).map((calendar) => calendar.id)),
    [data.calendars],
  )
  const items = useMemo(() => itemsOf(data.events, data.runs, hidden), [data.events, data.runs, hidden])
  const inRange = data.events.find((event) => event.id === route.event) ?? null

  // 보고 있는 기간 밖의 일정(대화 카드에서 연 경우 등)은 따로 읽는다.
  useEffect(() => {
    if (!route.event || inRange) return
    let cancelled = false
    calendarApi.event(token, route.event).then(
      (event) => !cancelled && setFetched(event),
      () => !cancelled && setFetched(null),
    )
    return () => {
      cancelled = true
    }
  }, [token, route.event, inRange, data.events])
  const selected = inRange ?? (fetched && fetched.id === route.event ? fetched : null)

  const go = (patch: Partial<typeof route>) => navigate({ ...route, ...patch })
  const select = (item: CalendarItem) => {
    if (item.kind === 'run') {
      setSelectedRun(item.run)
      go({ event: null })
    } else {
      setSelectedRun(null)
      go({ event: item.event.id })
    }
  }

  const submitEditor = async (result: EditorResult): Promise<boolean> => {
    if (result.mode === 'create') {
      return data.attempt('일정을 추가하지 못했습니다', async () => {
        const change = await calendarApi.create(token, result.draft)
        const created = change?.events[0]
        if (created) go({ event: created.id, date: startDay(created) })
      })
    }
    const event = editor?.event
    if (!event) return false
    if (event.recurrence.length > 0) {
      setPending({ action: '수정', event, result })
      return true
    }
    return applyUpdate(event, result, null)
  }

  const applyUpdate = (event: EventView, result: Extract<EditorResult, { mode: 'edit' }>, scope: EditScope | null) =>
    data.attempt('일정을 고치지 못했습니다', async () => {
      const change = await calendarApi.update(token, event.id, { ...result.patch, ...(scope ? { scope } : {}) })
      const shown = change.events[0]
      if (shown) go({ event: shown.id })
    })

  const remove = (event: EventView, scope: EditScope | null) =>
    data.attempt('일정을 지우지 못했습니다', async () => {
      await calendarApi.remove(token, event.id, scope)
      go({ event: null })
    })

  const askDelete = (event: EventView) => {
    if (event.recurrence.length > 0) setPending({ action: '삭제', event })
    else if (window.confirm(`“${event.title}” 일정을 지울까요?`)) void remove(event, null)
  }

  const defaultCalendar = data.calendars.find((calendar) => calendar.agent_default)?.id ?? null

  return (
    <div className="calendar-page">
      <CalendarSidebar
        token={token}
        date={route.date}
        calendars={data.calendars}
        sync={data.sync}
        showSchedules={data.showSchedules}
        onAdd={() => setEditor({ event: null, day: route.date })}
        onPickDate={(day) => go({ date: day })}
        onToggleCalendar={(calendar) => void data.updateCalendar(calendar.id, { visible: !calendar.visible })}
        onToggleSchedules={data.toggleSchedules}
        onSyncNow={() => void data.syncNow()}
        onOpenSettings={() => setSettingsOpen(true)}
      />
      <section className="cal-main">
        <div className="bar">
          <button type="button" onClick={() => go({ date: todayKey() })}>
            오늘
          </button>
          <button type="button" aria-label="이전" onClick={() => go({ date: shiftView(route.view, route.date, -1) })}>
            ‹
          </button>
          <button type="button" aria-label="다음" onClick={() => go({ date: shiftView(route.view, route.date, 1) })}>
            ›
          </button>
          <span className="t">{viewTitle(route.view, route.date)}</span>
          <div className="seg" role="tablist" aria-label="보기">
            {(Object.keys(VIEW_LABEL) as ViewMode[]).map((view) => (
              <button
                type="button"
                key={view}
                role="tab"
                aria-selected={route.view === view}
                onClick={() => go({ view })}
              >
                {VIEW_LABEL[view]}
              </button>
            ))}
          </div>
        </div>
        {data.error && (
          <p className="hint error cal-error">
            {data.error}{' '}
            <button type="button" className="tiny" onClick={() => data.setError(null)}>
              닫기
            </button>
          </p>
        )}
        {(() => {
          const props = {
            date: route.date,
            items,
            selected: route.event,
            onSelect: select,
            onCreate: (day: string, hour?: number) => setEditor({ event: null, day, hour }),
            onOpenDay: (day: string) => go({ date: day, view: route.view === 'month' ? 'week' : 'list' }),
          }
          if (route.view === 'week') return <WeekView {...props} />
          if (route.view === 'list') return <ListView {...props} />
          return <MonthView {...props} />
        })()}
      </section>
      {selected ? (
        <EventDetail
          event={selected}
          onEdit={() => setEditor({ event: selected, day: startDay(selected) })}
          onDelete={() => askDelete(selected)}
          onOpenSession={onOpenSession}
          onClose={() => go({ event: null })}
        />
      ) : selectedRun ? (
        <RunDetail run={selectedRun} onClose={() => setSelectedRun(null)} />
      ) : (
        <aside className="cal-det empty">
          <p className="cal-note">일정을 누르면 여기에 자세한 내용이 보입니다. 빈 칸을 두 번 누르면 일정을 추가합니다.</p>
        </aside>
      )}
      {editor && (
        <EventEditor
          event={editor.event}
          day={editor.day}
          hour={editor.hour}
          calendars={data.calendars}
          defaultCalendar={defaultCalendar}
          onSubmit={submitEditor}
          onClose={() => setEditor(null)}
        />
      )}
      {pending && (
        <ScopeDialog
          action={pending.action}
          allowThis={pending.action === '삭제' || !pending.result.recurrenceChanged}
          onClose={() => setPending(null)}
          onPick={(scope) => {
            const job = pending
            setPending(null)
            if (job.action === '삭제') void remove(job.event, scope)
            else void applyUpdate(job.event, job.result, scope)
          }}
        />
      )}
      {settingsOpen && data.settings && (
        <SettingsDialog
          calendars={data.calendars}
          settings={data.settings}
          sync={data.sync}
          onSave={data.saveSettings}
          onToggleImport={(calendar, enabled) => void data.updateCalendar(calendar.id, { enabled })}
          onSyncNow={() => void data.syncNow()}
          onClose={() => setSettingsOpen(false)}
        />
      )}
    </div>
  )
}
