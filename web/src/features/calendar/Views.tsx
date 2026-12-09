import { useEffect, useRef, useState, type CSSProperties } from 'react'
import {
  WEEKDAYS,
  addDays,
  eventDays,
  formatTime,
  fromKey,
  monthWeeks,
  shortTime,
  startOfWeek,
  todayKey,
  viewRange,
} from './dates'
import { hiddenPerDay, layoutDay, layoutWeek } from './layout'
import type { ScheduleRun } from '../../shared/types/ScheduleRun'
import { itemKey, itemSpan, itemsByDay, type CalendarItem } from './model'

/** 월 보기에서 하루 칸에 보이는 최대 줄 수. */
const MAX_LANES = 3
const HOUR_PX = 48
/** 주 보기를 열면 이 시각이 맨 위에 오게 스크롤한다. */
const SCROLL_TO_HOUR = 8

interface ViewProps {
  date: string
  items: CalendarItem[]
  selected: string | null
  onSelect: (item: CalendarItem) => void
  onCreate: (day: string, hour?: number) => void
  onOpenDay: (day: string) => void
}

/** 회차 시각. 여러 번이면 첫·마지막 시각과 횟수. */
function runTimes(runs: ScheduleRun[]): string {
  const first = formatTime(new Date(runs[0].at))
  if (runs.length === 1) return first
  return `${first}–${formatTime(new Date(runs[runs.length - 1].at))} · ${runs.length}번`
}

function itemColor(item: CalendarItem): CSSProperties {
  return item.kind === 'event' ? ({ '--c': item.event.color } as CSSProperties) : {}
}

function ItemLabel({ item, withTime }: { item: CalendarItem; withTime: boolean }) {
  if (item.kind === 'run') {
    return (
      <>
        {withTime && <span className="ev-time">{shortTime(new Date(item.run.at))}</span>}
        {item.runs.length > 1 && <span className="ev-count">×{item.runs.length}</span>}
        {item.run.name}
      </>
    )
  }
  const { event } = item
  return (
    <>
      {event.created_by === 'agent' && (
        <span className="ag" title="에이전트가 추가">
          ✦
        </span>
      )}
      {withTime && !event.all_day && <span className="ev-time">{shortTime(new Date(event.start))}</span>}
      {event.title}
    </>
  )
}

function chipClass(item: CalendarItem, selected: string | null, filled: boolean): string {
  const classes = ['ev']
  if (item.kind === 'run') classes.push('sch')
  if (item.kind === 'run' && item.runs.every((run) => run.past)) classes.push('past')
  if (filled) classes.push('filled')
  if (item.kind === 'event' && item.event.id === selected) classes.push('sel')
  return classes.join(' ')
}

function chipTitle(item: CalendarItem): string {
  if (item.kind === 'run') return `예약 실행 · ${item.run.name} · ${runTimes(item.runs)}`
  return item.event.title
}

export function MonthView({ date, items, selected, onSelect, onCreate, onOpenDay }: ViewProps) {
  const month = date.slice(0, 7)
  const today = todayKey()
  return (
    <div className="month" role="grid" aria-label="월 보기">
      <div className="month-dow">
        {WEEKDAYS.map((day) => (
          <div key={day}>{day}</div>
        ))}
      </div>
      {monthWeeks(date).map((week) => {
        const segments = layoutWeek(items, week[0], itemSpan)
        const hidden = hiddenPerDay(segments, MAX_LANES)
        return (
          <div className="month-week" key={week[0]}>
            {week.map((day, column) => (
              <div
                key={day}
                className={`month-cell${day.slice(0, 7) !== month ? ' out' : ''}${day === today ? ' today' : ''}`}
                style={{ gridColumn: column + 1 }}
                onDoubleClick={() => onCreate(day)}
              >
                <button type="button" className="n" onClick={() => onOpenDay(day)} aria-label={`${day} 보기`}>
                  {fromKey(day).getDate() === 1 ? `${fromKey(day).getMonth() + 1}/1` : fromKey(day).getDate()}
                </button>
                {hidden[column] > 0 && (
                  <button type="button" className="more" onClick={() => onOpenDay(day)}>
                    +{hidden[column]}개
                  </button>
                )}
              </div>
            ))}
            {segments
              .filter((segment) => segment.lane < MAX_LANES)
              .map((segment) => {
                const filled = segment.span > 1 || (segment.item.kind === 'event' && segment.item.event.all_day)
                return (
                  <button
                    type="button"
                    key={`${itemKey(segment.item)}:${week[0]}`}
                    className={chipClass(segment.item, selected, filled)}
                    style={{
                      ...itemColor(segment.item),
                      gridColumn: `${segment.column + 1} / span ${segment.span}`,
                      gridRow: segment.lane + 2,
                    }}
                    title={chipTitle(segment.item)}
                    onClick={() => onSelect(segment.item)}
                  >
                    <ItemLabel item={segment.item} withTime={!filled} />
                  </button>
                )
              })}
          </div>
        )
      })}
    </div>
  )
}

/** 주 시간표. `dayCount={1}`이면 그날 하루 시간표(휴대폰 일 보기). */
export function WeekView({ date, items, selected, onSelect, onCreate, onOpenDay, dayCount = 7 }: ViewProps & { dayCount?: number }) {
  const first = dayCount === 7 ? startOfWeek(date) : date
  const days = Array.from({ length: dayCount }, (_, index) => addDays(first, index))
  const today = todayKey()
  const allDay = items.filter((item) => {
    const span = itemSpan(item)
    return span.allDay || (item.kind === 'event' && eventDays(item.event).length > 1)
  })
  const timed = items.filter((item) => !allDay.includes(item))
  const banner = layoutWeek(allDay, days[0], itemSpan)
  const lanes = Math.max(1, ...banner.map((segment) => segment.lane + 1))
  const scroller = useRef<HTMLDivElement>(null)
  const now = useNowMinutes()

  useEffect(() => {
    scroller.current?.scrollTo({ top: SCROLL_TO_HOUR * HOUR_PX })
  }, [])

  return (
    <div className="week" style={{ '--days': dayCount } as CSSProperties}>
      <div className="week-head">
        <div />
        {days.map((day) => (
          <button
            type="button"
            key={day}
            className={day === today ? 'today' : ''}
            onClick={() => onOpenDay(day)}
          >
            <span>{WEEKDAYS[fromKey(day).getDay()]}</span>
            <b>{fromKey(day).getDate()}</b>
          </button>
        ))}
      </div>
      <div className="week-allday" style={{ gridTemplateRows: `repeat(${lanes}, 24px)` }}>
        <div className="week-gutter" style={{ gridRow: `1 / span ${lanes}` }}>
          종일
        </div>
        {banner.map((segment) => (
          <button
            type="button"
            key={itemKey(segment.item)}
            className={chipClass(segment.item, selected, true)}
            style={{
              ...itemColor(segment.item),
              gridColumn: `${segment.column + 2} / span ${segment.span}`,
              gridRow: segment.lane + 1,
            }}
            title={chipTitle(segment.item)}
            onClick={() => onSelect(segment.item)}
          >
            <ItemLabel item={segment.item} withTime={false} />
          </button>
        ))}
      </div>
      <div className="week-body" ref={scroller}>
        <div className="week-grid" style={{ height: 24 * HOUR_PX }}>
          <div className="week-hours">
            {Array.from({ length: 24 }, (_, hour) => (
              <span key={hour} style={{ top: hour * HOUR_PX }}>
                {hour === 0 ? '' : `${hour}시`}
              </span>
            ))}
          </div>
          {days.map((day) => (
            <div
              key={day}
              className="week-day"
              onDoubleClick={(event) => {
                const offset = event.clientY - event.currentTarget.getBoundingClientRect().top
                onCreate(day, Math.floor(offset / HOUR_PX))
              }}
            >
              {layoutDay(timed, day, itemSpan).map((block) => (
                <button
                  type="button"
                  key={itemKey(block.item)}
                  className={`${chipClass(block.item, selected, block.item.kind === 'event')} block`}
                  style={{
                    ...itemColor(block.item),
                    top: (block.top / 60) * HOUR_PX,
                    height: (block.height / 60) * HOUR_PX - 2,
                    left: `${(block.column / block.columns) * 100}%`,
                    width: `${100 / block.columns}%`,
                  }}
                  title={chipTitle(block.item)}
                  onClick={() => onSelect(block.item)}
                >
                  <ItemLabel item={block.item} withTime />
                </button>
              ))}
              {day === today && <div className="now-line" style={{ top: (now / 60) * HOUR_PX }} />}
            </div>
          ))}
        </div>
      </div>
    </div>
  )
}

const minutesNow = () => {
  const now = new Date()
  return now.getHours() * 60 + now.getMinutes()
}

/** 0시부터 지금까지 분. 1분마다 갱신한다. */
function useNowMinutes(): number {
  const [now, setNow] = useState(minutesNow)
  useEffect(() => {
    const timer = window.setInterval(() => setNow(minutesNow()), 60_000)
    return () => window.clearInterval(timer)
  }, [])
  return now
}

export function ListView({ date, items, selected, onSelect }: ViewProps) {
  const { from, to } = viewRange('list', date)
  const byDay = itemsByDay(items, from, to)
  const days = [...byDay.keys()].sort()
  if (days.length === 0) return <p className="cal-empty">이 기간에 일정이 없습니다.</p>
  return (
    <div className="cal-list">
      {days.map((day) => (
        <section key={day}>
          <h3 className={day === todayKey() ? 'today' : ''}>
            {fromKey(day).getMonth() + 1}월 {fromKey(day).getDate()}일 ({WEEKDAYS[fromKey(day).getDay()]})
          </h3>
          {(byDay.get(day) ?? []).map((item) => (
            <ListRow key={itemKey(item)} item={item} selected={selected} onSelect={onSelect} />
          ))}
        </section>
      ))}
    </div>
  )
}

/** 목록 한 줄: 시각, 색 표시, 제목, 장소·캘린더. 휴대폰 선택일 목록도 쓴다. */
export function ListRow({ item, selected, onSelect }: { item: CalendarItem; selected: string | null; onSelect: (item: CalendarItem) => void }) {
  return (
    <button
      type="button"
      className={`cal-list-row${item.kind === 'event' && item.event.id === selected ? ' sel' : ''}${item.kind === 'run' ? ' sch' : ''}`}
      style={itemColor(item)}
      onClick={() => onSelect(item)}
    >
      <span className="when">{listTime(item)}</span>
      <span className="chk" />
      <span className="what">
        <ItemLabel item={item} withTime={false} />
      </span>
      <span className="where">
        {item.kind === 'event' ? [item.event.location, item.event.calendar_name].filter(Boolean).join(' · ') : '예약 실행'}
      </span>
    </button>
  )
}

function listTime(item: CalendarItem): string {
  if (item.kind === 'run') return runTimes(item.runs)
  if (item.event.all_day) return '종일'
  return formatTime(new Date(item.event.start))
}
