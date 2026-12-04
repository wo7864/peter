import { useState, type CSSProperties } from 'react'
import { postJson } from '../../shared/api/http'
import type { EventView } from '../../shared/types/EventView'

/** `calendar_*` 도구 결과(JSON 글). 목록 조회는 `count`, 추가·수정·삭제는 `event`와 `undo_id`. */
interface CalendarResult {
  result?: 'created' | 'updated' | 'deleted' | 'duplicate'
  event?: EventView | null
  undo_id?: string | null
  count?: number
  from?: string
  to?: string
  calendar?: string
  existing?: unknown[]
}

function parseCalendarResult(summary: string | null): CalendarResult | null {
  if (!summary) return null
  try {
    const value: unknown = JSON.parse(summary)
    return typeof value === 'object' && value !== null ? (value as CalendarResult) : null
  } catch {
    return null
  }
}

const WEEKDAYS = ['일', '월', '화', '수', '목', '금', '토']
const RESULT_LABEL = { created: '추가됨', updated: '수정됨', deleted: '삭제됨', duplicate: '중복이라 추가하지 않음' }

function dayOf(event: EventView): Date {
  if (!event.all_day) return new Date(event.start)
  const [year, month, day] = event.start.split('-').map(Number)
  return new Date(year, month - 1, day)
}

function clock(date: Date): string {
  const hours = date.getHours()
  const hour = hours % 12 === 0 ? 12 : hours % 12
  return `${hours < 12 ? '오전' : '오후'} ${hour}:${String(date.getMinutes()).padStart(2, '0')}`
}

function reminderText(minutes: number): string {
  if (minutes % 1440 === 0 && minutes > 0) return `${minutes / 1440}일 전 알림`
  if (minutes % 60 === 0 && minutes > 0) return `${minutes / 60}시간 전 알림`
  return `${minutes}분 전 알림`
}

function detailLine(event: EventView): string {
  const time = event.all_day ? '종일' : `${clock(new Date(event.start))} – ${clock(new Date(event.end))}`
  return [time, event.location, event.reminders.length ? reminderText(event.reminders[0]) : null]
    .filter(Boolean)
    .join(' · ')
}

function calendarLink(event: EventView): string {
  const day = dayOf(event)
  const key = `${day.getFullYear()}-${String(day.getMonth() + 1).padStart(2, '0')}-${String(day.getDate()).padStart(2, '0')}`
  return `#calendar/week/${key}/${encodeURIComponent(event.id)}`
}

/** 대화 안의 캘린더 도구 결과 카드: 일정 요약, "캘린더에서 보기", "되돌리기". */
export function CalendarToolCard({ name, summary, token }: { name: string; summary: string | null; token: string }) {
  const result = parseCalendarResult(summary)
  const [undo, setUndo] = useState<'idle' | 'busy' | 'done' | string>('idle')
  const event = result?.event ?? null

  const header = (() => {
    if (!result) return summary ?? ''
    if (typeof result.count === 'number') {
      return `${result.from ?? ''} – ${result.to ?? ''} · ${result.calendar === 'all' ? '전체 캘린더' : result.calendar ?? ''}`
    }
    if (event) return `→ ${event.source === 'google' ? `Google · ${event.calendar_name}` : event.calendar_name}`
    return ''
  })()
  const status = result?.result ? RESULT_LABEL[result.result] : typeof result?.count === 'number' ? `${result.count}건` : '완료'

  const revert = async () => {
    if (!result?.undo_id) return
    setUndo('busy')
    try {
      await postJson(`/api/calendar/undo/${encodeURIComponent(result.undo_id)}`, token)
      setUndo('done')
    } catch (cause) {
      setUndo(cause instanceof Error ? cause.message : String(cause))
    }
  }

  return (
    <div className="item tool calendar-tool" data-status="done">
      <div className="calendar-tool-head">
        <span aria-hidden="true">⚙</span>
        <code>{name}</code>
        <span className="calendar-tool-sub">{header}</span>
        <span className={`tag${result?.result === 'duplicate' ? ' warn' : ''}`}>✓ {status}</span>
      </div>
      {event && (
        <div className="evcard" style={{ '--c': event.color } as CSSProperties}>
          <div className="date">
            {dayOf(event).getMonth() + 1}월<b>{dayOf(event).getDate()}</b>
            {WEEKDAYS[dayOf(event).getDay()]}
          </div>
          <div className="evcard-body">
            <div className={`nm${result?.result === 'deleted' ? ' gone' : ''}`}>
              {event.created_by === 'agent' && <span className="ag">✦ </span>}
              {event.title}
            </div>
            <div className="muted">{detailLine(event)}</div>
            <div className="acts">
              {result?.result !== 'deleted' && (
                <button type="button" onClick={() => (window.location.hash = calendarLink(event))}>
                  캘린더에서 보기
                </button>
              )}
              {result?.undo_id && (
                <button type="button" onClick={() => void revert()} disabled={undo !== 'idle'}>
                  {undo === 'done' ? '되돌렸습니다' : undo === 'busy' ? '되돌리는 중…' : '되돌리기'}
                </button>
              )}
            </div>
            {undo !== 'idle' && undo !== 'busy' && undo !== 'done' && <p className="hint error">되돌리지 못했습니다: {undo}</p>}
          </div>
        </div>
      )}
    </div>
  )
}
