import { confirmDialog } from '../../shared/ui/confirmStore'
import { useEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import { goBack } from '../../shared/navigation/history'
import { getNotificationPermission, requestNotificationPermission } from '../../shared/platform/notify'
import { pushSupported } from '../../shared/platform/push'
import { isStandalone, useNarrowScreen } from '../../shared/platform/viewport'
import type { EditScope } from '../../shared/types/EditScope'
import type { EventView } from '../../shared/types/EventView'
import type { ScheduleRun } from '../../shared/types/ScheduleRun'
import { SideGrip } from '../../shared/ui/SideGrip'
import { useSideWidth } from '../../shared/ui/sideWidth'
import { TopBar } from '../../shared/ui/TopBar'
import { useEdgeSwipeBack } from '../../shared/ui/useEdgeSwipeBack'
import { calendarApi } from './api'
import { EventEditor, ScopeDialog, SettingsDialog, type EditorResult } from './Dialogs'
import { EventDetail, RunDetail } from './EventDetail'
import { MobileCalendar } from './MobileCalendar'
import { CalendarSidebar } from './Sidebar'
import { ListView, MonthView, WeekView } from './Views'
import { shiftView, todayKey, viewRange, viewTitle, type ViewMode } from './dates'
import { itemsOf, startDay, type CalendarItem } from './model'
import { calendarHash, useCalendarRoute } from './route'
import { useCalendar } from './useCalendar'
import './calendar.css'

/** 넓은 화면의 보기 선택. 하루 시간표(`day`)는 휴대폰에서만 고른다. */
const VIEW_LABEL: Record<Exclude<ViewMode, 'day'>, string> = { month: '월', week: '주', list: '목록' }

type Editor = { event: EventView | null; day: string; hour?: number }
type PendingScope =
  | { action: '삭제'; event: EventView }
  | { action: '수정'; event: EventView; result: Extract<EditorResult, { mode: 'edit' }> }

interface Props {
  onOpenSession: (id: string) => void
}

/** 캘린더 페이지: 왼쪽 목록·작은 달력, 가운데 월·주·목록 보기, 오른쪽 상세. */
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
        <>
      {sidebar}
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
            {(Object.keys(VIEW_LABEL) as (keyof typeof VIEW_LABEL)[]).map((view) => (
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
        </>
      )}
      <DetailSide narrow={narrow}>
        {selected ? (
          <DetailScreen narrow={narrow} title="일정" onClose={closeDetail}>
            <EventDetail
              event={selected}
              onEdit={() => setEditor({ event: selected, day: startDay(selected) })}
              onDelete={() => askDelete(selected)}
              onOpenSession={onOpenSession}
              onClose={closeDetail}
            />
          </DetailScreen>
        ) : selectedRun ? (
          <DetailScreen narrow={narrow} title="예약 실행" onClose={() => setSelectedRun(null)}>
            <RunDetail runs={selectedRun} onClose={() => setSelectedRun(null)} />
          </DetailScreen>
        ) : (
          <aside className="cal-det empty">
            <p className="cal-note">일정을 누르면 여기에 자세한 내용이 보입니다. 빈 칸을 두 번 누르면 일정을 추가합니다.</p>
          </aside>
        )}
      </DetailSide>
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

/** 넓은 화면의 오른쪽 상세 칸. 너비를 끌어 바꾼다. */
function DetailSide({ narrow, children }: { narrow: boolean; children: ReactNode }) {
  const resize = useSideWidth('peter.calendar.detail.width', { initial: 280, min: 240, max: 640, rest: 580 })
  if (narrow) return children
  return (
    <div className="cal-det-side" style={{ '--cal-det-w': `${resize.width}px` } as CSSProperties}>
      <SideGrip side={resize} label="상세" />
      {children}
    </div>
  )
}

/** 휴대폰에서 상세를 전체 화면으로 띄운다: 상단 바의 ‹ 캘린더, 가장자리 스와이프로 닫힌다. */
function DetailScreen({ narrow, title, onClose, children }: { narrow: boolean; title: string; onClose: () => void; children: ReactNode }) {
  const screen = useRef<HTMLDivElement>(null)
  useEdgeSwipeBack(screen, narrow && isStandalone() ? onClose : null)
  if (!narrow) return children
  return (
    <div className="cal-m-detail" ref={screen}>
      <TopBar title={title} back={{ label: '캘린더', onBack: onClose }} />
      {children}
    </div>
  )
}
