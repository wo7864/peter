import { useEffect, useMemo, useState, type FormEvent } from 'react'
import { openInMain } from '../../shared/platform/widget'
import type { EventView } from '../../shared/types/EventView'
import { Icon } from '../../shared/ui/icons'
import { calendarApi } from '../calendar/api'
import {
  addDays, addMonths, eventEnd, eventStart, formatDay, fromKey, fromLocalInput, monthWeeks, shortTime, startOfMonth, todayKey, WEEKDAYS,
} from '../calendar/dates'
import { itemsByDay, itemsOf } from '../calendar/model'
import { calendarHash } from '../calendar/route'
import { useCalendar } from '../calendar/useCalendar'
import { HeadButton, useSwitch, WidgetHead } from './parts'

/** 접었을 때 다음 일정을 찾는 기간(일). */
const AHEAD_DAYS = 14
const MAX_DOTS = 3

/** 달력과 오늘·내일 일정. 접으면 다음 일정 한 줄만 남는다. */
export function CalendarWidget() {
  const [today, setToday] = useState(todayKey)
  const [now, setNow] = useState(() => Date.now())
  const [month, setMonth] = useState(() => startOfMonth(todayKey()))
  const [picked, setPicked] = useState<string | null>(null)
  const [adding, setAdding] = useState(false)
  const [folded, fold] = useSwitch('calendar.folded', false)
  const [showMonth, toggleMonth] = useSwitch('calendar.month', true)

  useEffect(() => {
    const timer = window.setInterval(() => {
      setNow(Date.now())
      setToday(todayKey())
    }, 30_000)
    return () => window.clearInterval(timer)
  }, [])

  const weeks = useMemo(() => monthWeeks(month), [month])
  const first = weeks[0][0]
  const last = addDays(weeks[weeks.length - 1][6], 1)
  const ahead = addDays(today, AHEAD_DAYS)
  const from = first < today ? first : today
  const to = last > ahead ? last : ahead
  const calendar = useCalendar({ from, to })
  const byDay = useMemo(() => {
    const hidden = new Set<string>(calendar.calendars.filter((item) => !item.visible).map((item) => item.id))
    const days = itemsByDay(itemsOf(calendar.events, [], hidden), from, to)
    return new Map([...days].map(([day, items]) => [day, items.flatMap((item) => (item.kind === 'event' ? [item.event] : []))]))
  }, [calendar.calendars, calendar.events, from, to])
  const eventsOn = (day: string): EventView[] => byDay.get(day) ?? []

  if (folded) {
    const next = [...byDay.keys()]
      .filter((day) => day >= today)
      .sort()
      .flatMap(eventsOn)
      .find((event) => !event.all_day && eventEnd(event).getTime() > now)
    return (
      <header className="wg-head" data-tauri-drag-region>
        {next ? (
          <>
            <i className="wg-dot" style={{ background: next.color }} />
            <time data-tauri-drag-region>{nextTime(next, today)}</time>
            <span className="wg-title" data-tauri-drag-region>
              {next.title || '(제목 없음)'}
            </span>
          </>
        ) : (
          <span className="wg-title wg-note" data-tauri-drag-region>
            2주 안에 일정이 없어요
          </span>
        )}
        <HeadButton icon="caret" label="펼치기" onClick={fold} />
      </header>
    )
  }

  const move = (step: number) => {
    setMonth(addMonths(month, step))
    setPicked(null)
  }
  const tomorrow = addDays(today, 1)
  const date = fromKey(month)
  const year = date.getFullYear() === fromKey(today).getFullYear() ? '' : `${date.getFullYear()}년 `

  return (
    <>
      <WidgetHead
        title={
          <button type="button" className="wg-heading" title={showMonth ? '달력 숨기기' : '달력 보기'} aria-expanded={showMonth} onClick={toggleMonth}>
            {showMonth ? `${year}${date.getMonth() + 1}월` : formatDay(fromKey(today))}
            <Icon name="caret" size={13} />
          </button>
        }
        actions={
          <>
            {showMonth && <HeadButton icon="back" label="이전 달" onClick={() => move(-1)} />}
            {showMonth && <HeadButton icon="chevron" label="다음 달" onClick={() => move(1)} />}
            <HeadButton icon="plus" label="일정 추가" pressed={adding} onClick={() => setAdding(!adding)} />
            <HeadButton icon="minimize" label="접기" onClick={fold} />
          </>
        }
      />
      {showMonth && (
        <div className="wg-month">
          {WEEKDAYS.map((name) => (
            <span key={name} className="wg-weekday">
              {name}
            </span>
          ))}
          {weeks.flat().map((day) => (
            <button
              key={day}
              type="button"
              aria-label={formatDay(fromKey(day))}
              aria-current={day === today ? 'date' : undefined}
              aria-pressed={day === picked}
              data-out={day.slice(0, 7) !== month.slice(0, 7) || undefined}
              onClick={() => setPicked(day === picked || day === today ? null : day)}
            >
              <span>{fromKey(day).getDate()}</span>
              <span className="wg-dots">
                {eventsOn(day)
                  .slice(0, MAX_DOTS)
                  .map((event) => (
                    <i key={event.id} style={{ background: event.color }} />
                  ))}
              </span>
            </button>
          ))}
        </div>
      )}
      {adding && (
        <AddEvent
          key={picked ?? today}
          day={picked ?? today}
          onDone={() => {
            setAdding(false)
            void calendar.reload()
          }}
        />
      )}
      <div className="wg-body wg-agenda">
        {(picked && showMonth ? [picked] : [today, tomorrow]).map((day) => (
          <section key={day}>
            <h2>{day === today ? '오늘' : day === tomorrow ? '내일' : formatDay(fromKey(day))}</h2>
            {eventsOn(day).map((event) => (
              <button key={event.id} type="button" className="wg-event" onClick={() => openInMain(calendarHash({ view: 'month', date: day, event: event.id }))}>
                <time>{timeOn(event, day)}</time>
                <i className="wg-dot" style={{ background: event.color }} />
                <span className="wg-title">{event.title || '(제목 없음)'}</span>
              </button>
            ))}
            {eventsOn(day).length === 0 && <p className="wg-note">일정이 없어요</p>}
          </section>
        ))}
      </div>
      {calendar.error && (
        <p className="wg-error" role="alert">
          {calendar.error}
        </p>
      )}
    </>
  )
}

/** 그날 칸에 적을 시각. 전날부터 이어져 그날 끝나면 끝나는 시각이다. */
function timeOn(event: EventView, day: string): string {
  if (event.all_day) return '종일'
  if (eventStart(event) >= fromKey(day)) return shortTime(eventStart(event))
  return eventEnd(event) < fromKey(addDays(day, 1)) ? `~${shortTime(eventEnd(event))}` : '종일'
}

/** 오늘이면 시각만, 아니면 날짜도 붙인다. */
function nextTime(event: EventView, today: string): string {
  const start = eventStart(event)
  const day = start < fromKey(addDays(today, 1)) ? '' : start < fromKey(addDays(today, 2)) ? '내일 ' : `${start.getMonth() + 1}/${start.getDate()} `
  return day + shortTime(start)
}

/** 제목·날짜·시각만 받는 빠른 추가. 시각을 비우면 종일이다. */
function AddEvent({ day, onDone }: { day: string; onDone: () => void }) {
  const [title, setTitle] = useState('')
  const [date, setDate] = useState(day)
  const [time, setTime] = useState('')
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const save = async (event: FormEvent) => {
    event.preventDefault()
    if (!title.trim() || !date || saving) return
    setSaving(true)
    setError(null)
    try {
      await calendarApi.create({
        title: title.trim(),
        start: time ? fromLocalInput(`${date}T${time}`) : date,
        all_day: !time,
        location: '',
        notes: '',
        recurrence: [],
      })
      onDone()
    } catch (cause) {
      setError(`추가하지 못했습니다: ${cause instanceof Error ? cause.message : String(cause)}`)
      setSaving(false)
    }
  }

  return (
    <form className="wg-add" onSubmit={(event) => void save(event)}>
      <input aria-label="일정 제목" placeholder="일정 제목" autoFocus value={title} onChange={(event) => setTitle(event.target.value)} />
      <div>
        <input type="date" aria-label="날짜" value={date} onChange={(event) => setDate(event.target.value)} />
        <input type="time" aria-label="시각(비우면 종일)" title="비우면 종일" value={time} onChange={(event) => setTime(event.target.value)} />
      </div>
      <button type="submit" disabled={!title.trim() || !date || saving}>
        {time ? '추가' : '종일 일정으로 추가'}
      </button>
      {error && (
        <p className="wg-error" role="alert">
          {error}
        </p>
      )}
    </form>
  )
}
