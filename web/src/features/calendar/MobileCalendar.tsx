import { useRef, useState, type CSSProperties, type ReactNode, type TouchEvent } from 'react'
import { goBack } from '../../shared/navigation/history'
import { BottomSheet } from '../../shared/ui/BottomSheet'
import { Icon } from '../../shared/ui/icons'
import { PullToRefresh } from '../../shared/ui/PullToRefresh'
import { IconButton, TopBar } from '../../shared/ui/TopBar'
import { WEEKDAYS, addDays, addMonths, formatDay, formatTime, fromKey, monthWeeks, shiftView, todayKey, viewTitle, type ViewMode } from './dates'
import { itemKey, itemsByDay, type CalendarItem } from './model'
import type { CalendarRoute } from './route'
import { ListView, WeekView } from './Views'

/** 휴대폰에서 고르는 보기. 주 7열 시간표는 좁아서 뺀다(주 주소는 월로 보여 준다). */
const MOBILE_VIEWS: { id: ViewMode; label: string }[] = [
  { id: 'month', label: '월' },
  { id: 'list', label: '목록' },
  { id: 'day', label: '일' },
]
/** 하루 칸에 찍는 일정 점 최대 수. */
const MAX_DOTS = 3
/** 이만큼 넘게 가로로 밀면 이전·다음 기간으로 간다(px). */
const SWIPE_PX = 50

interface Props {
  route: CalendarRoute
  items: CalendarItem[]
  error: ReactNode
  /** 캘린더 목록·동기화·알림 설정(데스크톱 사이드바). ⚙ 시트에 넣는다. */
  sidebar: ReactNode
  onGo: (patch: Partial<CalendarRoute>) => void
  onSelect: (item: CalendarItem) => void
  onAdd: (day: string, hour?: number) => void
  onRefresh: () => Promise<unknown>
}

/** 휴대폰 캘린더: 상단 바, 보기 선택(월·목록·일), 월 + 선택한 날의 일정. */
export function MobileCalendar({ route, items, error, sidebar, onGo, onSelect, onAdd, onRefresh }: Props) {
  const [settings, setSettings] = useState(false)
  const view: ViewMode = route.view === 'week' ? 'month' : route.view
  const full = viewTitle(view === 'list' ? 'month' : view, route.date)
  // 올해 달은 '12월'처럼 짧게 쓴다.
  const title = view !== 'day' && route.date.slice(0, 4) === todayKey().slice(0, 4) ? `${Number(route.date.slice(5, 7))}월` : full
  const swipe = useHorizontalSwipe((step) => onGo({ date: view === 'day' ? shiftView('day', route.date, step) : addMonths(route.date, step) }))

  return (
    <>
      <TopBar
        title={title}
        back={{ label: '더보기', onBack: () => goBack('#more') }}
        actions={
          <>
            {route.date !== todayKey() && (
              <button type="button" className="m-text-btn" onClick={() => onGo({ date: todayKey() })}>
                오늘
              </button>
            )}
            <IconButton label="캘린더 설정" onClick={() => setSettings(true)}>
              <Icon name="gear" size={20} />
            </IconButton>
          </>
        }
      />
      <div className="cal-m-seg" role="tablist" aria-label="보기">
        {MOBILE_VIEWS.map((option) => (
          <button
            key={option.id}
            type="button"
            role="tab"
            aria-selected={view === option.id}
            onClick={() => onGo({ view: option.id })}
          >
            {option.label}
          </button>
        ))}
      </div>
      {error}
      {view === 'month' && (
        <MonthAgenda route={route} items={items} swipe={swipe} onGo={onGo} onSelect={onSelect} onAdd={onAdd} onRefresh={onRefresh} />
      )}
      {view === 'list' && (
        <PullToRefresh className="m-scroll cal-m-list" onRefresh={onRefresh}>
          <ListView
            date={route.date}
            items={items}
            selected={route.event}
            onSelect={onSelect}
            onCreate={onAdd}
            onOpenDay={(day) => onGo({ date: day, view: 'day' })}
          />
        </PullToRefresh>
      )}
      {view === 'day' && (
        <div className="cal-m-day" {...swipe}>
          <WeekView
            date={route.date}
            items={items}
            selected={route.event}
            onSelect={onSelect}
            onCreate={onAdd}
            onOpenDay={() => {}}
            dayCount={1}
          />
        </div>
      )}
      <button type="button" className="cal-m-fab" aria-label="일정 추가" onClick={() => onAdd(route.date)}>
        <Icon name="plus" size={24} />
      </button>
      {settings && (
        <BottomSheet title="캘린더" onClose={() => setSettings(false)}>
          <div className="cal-m-settings">{sidebar}</div>
        </BottomSheet>
      )}
    </>
  )
}

function MonthAgenda({
  route,
  items,
  swipe,
  onGo,
  onSelect,
  onAdd,
  onRefresh,
}: {
  route: CalendarRoute
  items: CalendarItem[]
  swipe: SwipeHandlers
  onGo: (patch: Partial<CalendarRoute>) => void
  onSelect: (item: CalendarItem) => void
  onAdd: (day: string) => void
  onRefresh: () => Promise<unknown>
}) {
  const [collapsed, setCollapsed] = useState(false)
  const weeks = monthWeeks(route.date)
  const byDay = itemsByDay(items, weeks[0][0], addDays(weeks[weeks.length - 1][6], 1))
  const month = route.date.slice(0, 7)
  const today = todayKey()
  const shown = collapsed ? weeks.filter((week) => week.includes(route.date)) : weeks
  const dayItems = byDay.get(route.date) ?? []
  // 고른 날 뒤의 일정 몇 개(읽어 둔 기간 안에서).
  const upcoming = [...byDay.entries()]
    .filter(([day]) => day > route.date)
    .sort(([a], [b]) => (a < b ? -1 : 1))
    .flatMap(([day, list]) => list.map((item) => ({ day, item })))
    .filter(({ item }, index, all) => all.findIndex((other) => itemKey(other.item) === itemKey(item)) === index)
    .slice(0, 5)

  return (
    <>
      <div className="cal-m-month" {...swipe}>
        <div className="cal-m-weekdays" aria-hidden="true">
          {WEEKDAYS.map((name) => (
            <span key={name}>{name}</span>
          ))}
        </div>
        <div className="cal-m-grid" role="grid" aria-label={viewTitle('month', route.date)}>
          {shown.map((week) => (
            <div key={week[0]} className="cal-m-week" role="row">
              {week.map((day) => {
                const list = byDay.get(day) ?? []
                const date = fromKey(day)
                return (
                  <button
                    key={day}
                    type="button"
                    role="gridcell"
                    className="cal-m-day-cell"
                    data-other={day.slice(0, 7) !== month}
                    data-today={day === today}
                    aria-selected={day === route.date}
                    aria-label={`${formatDay(date)}${list.length ? `, 일정 ${list.length}개` : ''}`}
                    onClick={() => onGo({ date: day })}
                  >
                    <span className="num">{date.getDate()}</span>
                    <span className="dots" aria-hidden="true">
                      {list.slice(0, MAX_DOTS).map((item, index) => (
                        <span
                          key={index}
                          className={item.kind === 'run' ? 'dot run' : 'dot'}
                          style={item.kind === 'event' ? ({ '--c': item.event.color } as CSSProperties) : undefined}
                        />
                      ))}
                    </span>
                  </button>
                )
              })}
            </div>
          ))}
        </div>
        <button
          type="button"
          className="cal-m-collapse"
          aria-expanded={!collapsed}
          aria-label={collapsed ? '달력 펼치기' : '달력 접기'}
          onClick={() => setCollapsed((value) => !value)}
        >
          <span aria-hidden="true" />
        </button>
      </div>
      <PullToRefresh className="m-scroll cal-m-agenda" onRefresh={onRefresh}>
        <h3 className="set-title">
          {route.date === today ? '오늘 · ' : ''}
          {formatDay(fromKey(route.date))}
        </h3>
        {dayItems.length === 0 ? (
          <div className="set-group">
            <button type="button" className="set-row cal-m-empty" onClick={() => onAdd(route.date)}>
              <span className="set-row-main">
                <small>일정이 없어요. 눌러서 추가</small>
              </span>
            </button>
          </div>
        ) : (
          <div className="set-group">
            {dayItems.map((item) => (
              <AgendaRow key={itemKey(item)} item={item} onSelect={onSelect} />
            ))}
          </div>
        )}
        {upcoming.length > 0 && (
          <>
            <h3 className="set-title">다가오는 일정</h3>
            <div className="set-group">
              {upcoming.map(({ day, item }) => (
                <AgendaRow key={itemKey(item)} item={item} day={day} onSelect={onSelect} />
              ))}
            </div>
          </>
        )}
      </PullToRefresh>
    </>
  )
}

/** 아래 목록의 한 줄: 색 점, 제목, 시각·장소. 다가오는 일정은 날짜도 붙인다. */
function AgendaRow({ item, day, onSelect }: { item: CalendarItem; day?: string; onSelect: (item: CalendarItem) => void }) {
  const time =
    item.kind === 'run' ? formatTime(new Date(item.run.at)) : item.event.all_day ? '종일' : formatTime(new Date(item.event.start))
  const when = day ? `${formatDay(fromKey(day))} ${time}` : time
  const where = item.kind === 'event' ? [item.event.location, item.event.calendar_name].filter(Boolean).join(' · ') : '예약 실행'
  return (
    <button type="button" className="set-row cal-m-row" onClick={() => onSelect(item)}>
      <span
        className={item.kind === 'run' ? 'set-dot cal-m-rowdot run' : 'set-dot cal-m-rowdot'}
        style={item.kind === 'event' ? ({ '--c': item.event.color } as CSSProperties) : undefined}
      />
      <span className="set-row-main">
        <b>{item.kind === 'run' ? item.run.name : item.event.title}</b>
        <small>{[when, where].filter(Boolean).join(' · ')}</small>
      </span>
    </button>
  )
}

type SwipeHandlers = {
  onTouchStart: (event: TouchEvent) => void
  onTouchEnd: (event: TouchEvent) => void
}

/** 가로로 밀면 `onStep(-1 | 1)`. 세로 스크롤과 섞이지 않게 가로 이동이 더 클 때만 본다. */
function useHorizontalSwipe(onStep: (step: number) => void): SwipeHandlers {
  const start = useRef<{ x: number; y: number } | null>(null)
  return {
    onTouchStart: (event) => {
      const touch = event.touches[0]
      // 화면 왼쪽 끝은 뒤로 가기 제스처에 양보한다.
      start.current = touch.clientX > 24 ? { x: touch.clientX, y: touch.clientY } : null
    },
    onTouchEnd: (event) => {
      if (!start.current) return
      const touch = event.changedTouches[0]
      const dx = touch.clientX - start.current.x
      const dy = touch.clientY - start.current.y
      start.current = null
      if (Math.abs(dx) > SWIPE_PX && Math.abs(dx) > Math.abs(dy) * 1.5) onStep(dx < 0 ? 1 : -1)
    },
  }
}
