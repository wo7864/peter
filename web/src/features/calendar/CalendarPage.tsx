import { confirmDialog } from '../../shared/ui/confirmStore'
import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { goBack } from '../../shared/navigation/history'
import { getNotificationPermission, requestNotificationPermission } from '../../shared/platform/notify'
import { pushSupported } from '../../shared/platform/push'
import { isStandalone, useNarrowScreen } from '../../shared/platform/viewport'
import type { EditScope } from '../../shared/types/EditScope'
import type { EventView } from '../../shared/types/EventView'
import type { ScheduleRun } from '../../shared/types/ScheduleRun'
import { TopBar } from '../../shared/ui/TopBar'
import { useEdgeSwipeBack } from '../../shared/ui/useEdgeSwipeBack'
import { calendarApi } from './api'
import { EventEditor, ScopeDialog, SettingsDialog, type EditorResult } from './Dialogs'
import { EventDetail, RunDetail } from './EventDetail'
import { MobileCalendar } from './MobileCalendar'
import { CalendarSidebar } from './Sidebar'
import { CalendarBar, DetailPopover } from './Toolbar'
import { ListView, MonthView, WeekView } from './Views'
import { viewRange, type ViewMode } from './dates'
import { itemsOf, startDay, type CalendarItem } from './model'
import { calendarHash, useCalendarRoute } from './route'
import { useCalendar } from './useCalendar'
import './calendar.css'

type Editor = { event: EventView | null; day: string; hour?: number }
type PendingScope =
  | { action: '삭제'; event: EventView }
  | { action: '수정'; event: EventView; result: Extract<EditorResult, { mode: 'edit' }> }

interface Props {
  onOpenSession: (id: string) => void
}

/** 캘린더 페이지: 위 머리줄(이동·거르기·보기), 아래 넓은 월·주·목록 보기. 상세는 누른 일정 옆에 뜬다. */
export function CalendarPage({ onOpenSession }: Props) {
  const narrow = useNarrowScreen()
  const [route, navigate] = useCalendarRoute()
  // 휴대폰은 주 보기 주소(비서 알림·대화 카드가 연다)를 월로 보여 주므로 월 기간을 읽는다.
  const shownView: ViewMode = narrow && route.view === 'week' ? 'month' : route.view
  const range = useMemo(() => viewRange(shownView, route.date), [shownView, route.date])
  const data = useCalendar(range)
  const [editor, setEditor] = useState<Editor | null>(null)
  const [pending, setPending] = useState<PendingScope | null>(null)
  const [settingsOpen, setSettingsOpen] = useState(false)
  const [selectedRun, setSelectedRun] = useState<ScheduleRun[] | null>(null)
  const [fetched, setFetched] = useState<EventView | null>(null)
  // 마지막으로 누른 일정의 자리. 상세를 그 옆에 띄운다.
  const [anchor, setAnchor] = useState<DOMRect | null>(null)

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
    calendarApi.event(route.event).then(
      (event) => !cancelled && setFetched(event),
      () => !cancelled && setFetched(null),
    )
    return () => {
      cancelled = true
    }
  }, [route.event, inRange, data.events])
  const selected = inRange ?? (fetched && fetched.id === route.event ? fetched : null)

  const go = (patch: Partial<typeof route>) => navigate({ ...route, ...patch })
  const select = (item: CalendarItem) => {
    if (item.kind === 'run') {
      setSelectedRun(item.runs)
      go({ event: null })
    } else {
      setSelectedRun(null)
      go({ event: item.event.id })
    }
  }

  const submitEditor = async (result: EditorResult): Promise<boolean> => {
    if (result.mode === 'create') {
      return data.attempt('일정을 추가하지 못했습니다', async () => {
        const change = await calendarApi.create(result.draft)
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
      const change = await calendarApi.update(event.id, { ...result.patch, ...(scope ? { scope } : {}) })
      const shown = change.events[0]
      if (shown) go({ event: shown.id })
    })

  const remove = (event: EventView, scope: EditScope | null) =>
    data.attempt('일정을 지우지 못했습니다', async () => {
      await calendarApi.remove(event.id, scope)
      go({ event: null })
    })

  const askDelete = async (event: EventView) => {
    if (event.recurrence.length > 0) setPending({ action: '삭제', event })
    else if (await confirmDialog(`“${event.title}” 일정을 지울까요?`, '지우기')) void remove(event, null)
  }

  const defaultCalendar = data.calendars.find((calendar) => calendar.agent_default)?.id ?? null

  const errorLine = data.error && (
    <p className="hint error cal-error">
      {data.error}{' '}
      <button type="button" className="tiny" onClick={() => data.setError(null)}>
        닫기
      </button>
    </p>
  )

  const sidebar = (
    <CalendarSidebar
        calendars={data.calendars}
        sync={data.sync}
        showSchedules={data.showSchedules}
        onToggleCalendar={(calendar) => void data.updateCalendar(calendar.id, { visible: !calendar.visible })}
        onToggleSchedules={data.toggleSchedules}
        onSyncNow={() => void data.syncNow()}
        onOpenSettings={() => setSettingsOpen(true)}
      />
  )

  // 휴대폰: 상세는 하위 화면이라 닫으면 들어오기 전 화면으로 돌아간다.
  const closeDetail = () => {
    if (narrow && route.event) goBack(calendarHash({ ...route, event: null }))
    else go({ event: null })
  }

  return (
    <div className={narrow ? 'calendar-page mobile' : 'calendar-page'}>
      {narrow ? (
        <MobileCalendar
          route={route}
          items={items}
          error={errorLine}
          sidebar={sidebar}
          onGo={go}
          onSelect={select}
          onAdd={(day, hour) => setEditor({ event: null, day, hour })}
          onRefresh={data.reload}
        />
      ) : (
        <section
          className="cal-main"
          onClickCapture={(event) => setAnchor((event.target as Element).closest('button')?.getBoundingClientRect() ?? null)}
        >
          <CalendarBar
            view={route.view}
            date={route.date}
            calendars={data.calendars}
            sync={data.sync}
            showSchedules={data.showSchedules}
            onGo={go}
            onToggleCalendar={(calendar) => void data.updateCalendar(calendar.id, { visible: !calendar.visible })}
            onToggleSchedules={data.toggleSchedules}
            onSyncNow={() => void data.syncNow()}
            onOpenSettings={() => setSettingsOpen(true)}
            onAdd={() => setEditor({ event: null, day: route.date })}
          />
          {errorLine}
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
            if (route.view === 'day') return <WeekView {...props} dayCount={1} />
            if (route.view === 'list') return <ListView {...props} />
            return <MonthView {...props} />
          })()}
        </section>
      )}
      {(() => {
        const detail = selected ? (
          <EventDetail
            event={selected}
            onEdit={() => setEditor({ event: selected, day: startDay(selected) })}
            onDelete={() => askDelete(selected)}
            onOpenSession={onOpenSession}
            onClose={closeDetail}
          />
        ) : selectedRun ? (
          <RunDetail runs={selectedRun} onClose={() => setSelectedRun(null)} />
        ) : null
        if (!detail) return null
        const onClose = selected ? closeDetail : () => setSelectedRun(null)
        if (narrow)
          return (
            <DetailScreen title={selected ? '일정' : '예약 실행'} onClose={onClose}>
              {detail}
            </DetailScreen>
          )
        return (
          <DetailPopover anchor={anchor} onClose={onClose}>
            {detail}
          </DetailPopover>
        )
      })()}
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

/** 휴대폰에서 상세를 전체 화면으로 띄운다: 상단 바의 ‹ 캘린더, 가장자리 스와이프로 닫힌다. */
function DetailScreen({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  const screen = useRef<HTMLDivElement>(null)
  useEdgeSwipeBack(screen, isStandalone() ? onClose : null)
  return (
    <div className="cal-m-detail" ref={screen}>
      <TopBar title={title} back={{ label: '캘린더', onBack: onClose }} />
      {children}
    </div>
  )
}
