import { useEffect, useState, type CSSProperties, type FormEvent, type ReactNode } from 'react'
import type { CalendarSettings } from '../../shared/types/CalendarSettings'
import type { CalendarView } from '../../shared/types/CalendarView'
import type { EditScope } from '../../shared/types/EditScope'
import type { EventDraft } from '../../shared/types/EventDraft'
import type { EventPatch } from '../../shared/types/EventPatch'
import type { EventView } from '../../shared/types/EventView'
import type { SyncStatus } from '../../shared/types/SyncStatus'
import {
  WEEKDAYS,
  addDays,
  eventEnd,
  eventStart,
  formatAgo,
  formatReminder,
  fromLocalInput,
  toKey,
  toLocalInput,
} from './dates'
import {
  ACCESS_LABEL,
  buildRecurrence,
  emptyRepeat,
  parseRecurrence,
  weekOfMonth,
  type RepeatForm,
  type RepeatKind,
} from './model'

export function Modal({ title, onClose, children, wide }: { title: string; onClose: () => void; children: ReactNode; wide?: boolean }) {
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') onClose()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onClose])
  return (
    <div className="cal-modal-backdrop" onMouseDown={(event) => event.target === event.currentTarget && onClose()}>
      <div className={`cal-modal${wide ? ' wide' : ''}`} role="dialog" aria-modal="true" aria-label={title}>
        <div className="cal-modal-head">
          <h2>{title}</h2>
          <button type="button" className="tiny" onClick={onClose} aria-label="닫기">
            ✕
          </button>
        </div>
        {children}
      </div>
    </div>
  )
}

const REMINDER_CHOICES = [0, 5, 10, 30, 60, 1440]

/** 편집 대화상자가 돌려주는 값. 수정이면 바뀐 반복 규칙이 있는지도 알린다. */
export type EditorResult =
  | { mode: 'create'; draft: EventDraft }
  | { mode: 'edit'; patch: EventPatch; recurrenceChanged: boolean }

interface EditorProps {
  /** 고칠 일정. 없으면 새 일정. */
  event: EventView | null
  /** 새 일정의 날짜와 시각(시). */
  day: string
  hour?: number
  calendars: CalendarView[]
  defaultCalendar: string | null
  onSubmit: (result: EditorResult) => Promise<boolean>
  onClose: () => void
}

function initialTimes(event: EventView | null, day: string, hour?: number) {
  if (event) {
    const start = eventStart(event)
    const end = eventEnd(event)
    return event.all_day
      ? { start: toLocalInput(start), end: toLocalInput(end), startDay: event.start, lastDay: addDays(event.end, -1) }
      : { start: toLocalInput(start), end: toLocalInput(end), startDay: toKey(start), lastDay: toKey(end) }
  }
  const startHour = hour ?? Math.min(new Date().getHours() + 1, 23)
  const pad = (value: number) => String(value).padStart(2, '0')
  return {
    start: `${day}T${pad(startHour)}:00`,
    end: startHour === 23 ? `${addDays(day, 1)}T00:00` : `${day}T${pad(startHour + 1)}:00`,
    startDay: day,
    lastDay: day,
  }
}

export function EventEditor({ event, day, hour, calendars, defaultCalendar, onSubmit, onClose }: EditorProps) {
  const times = initialTimes(event, day, hour)
  const [title, setTitle] = useState(event?.title ?? '')
  const [allDay, setAllDay] = useState(event?.all_day ?? false)
  const [start, setStart] = useState(times.start)
  const [end, setEnd] = useState(times.end)
  const [startDay, setStartDay] = useState(times.startDay)
  const [lastDay, setLastDay] = useState(times.lastDay)
  const [repeat, setRepeat] = useState<RepeatForm>(() =>
    event ? parseRecurrence(event.recurrence, times.startDay) : emptyRepeat(times.startDay),
  )
  const [reminder, setReminder] = useState<string>(() => {
    if (!event || event.default_reminders) return 'default'
    if (event.reminders.length === 0) return 'none'
    if (event.reminders.length === 1 && REMINDER_CHOICES.includes(event.reminders[0])) return String(event.reminders[0])
    return 'keep'
  })
  const writable = calendars.filter((calendar) => !calendar.read_only && calendar.enabled)
  const [calendarId, setCalendarId] = useState(event?.calendar_id ?? defaultCalendar ?? writable[0]?.id ?? 'local')
  const [location, setLocation] = useState(event?.location ?? '')
  const [notes, setNotes] = useState(event?.notes ?? '')
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const firstDay = allDay ? startDay : start.slice(0, 10)

  const submit = async (form: FormEvent) => {
    form.preventDefault()
    if (!title.trim()) return setError('제목을 입력하세요.')
    const startValue = allDay ? startDay : fromLocalInput(start)
    const endValue = allDay ? addDays(lastDay, 1) : fromLocalInput(end)
    if (allDay ? lastDay < startDay : new Date(end) <= new Date(start)) return setError('끝이 시작보다 뒤여야 합니다.')
    const recurrence = buildRecurrence(repeat, firstDay)
    const reminders = reminder === 'default' || reminder === 'keep' ? undefined : reminder === 'none' ? [] : [Number(reminder)]
    setSaving(true)
    setError(null)
    const result: EditorResult = event
      ? {
          mode: 'edit',
          recurrenceChanged: JSON.stringify(recurrence) !== JSON.stringify(event.recurrence),
          patch: {
            title,
            start: startValue,
            end: endValue,
            all_day: allDay,
            location,
            notes,
            ...(reminder === 'default' ? { use_default_reminders: true } : {}),
            ...(reminders !== undefined ? { reminders } : {}),
            ...(JSON.stringify(recurrence) !== JSON.stringify(event.recurrence) ? { recurrence } : {}),
          },
        }
      : {
          mode: 'create',
          draft: {
            calendar_id: calendarId,
            title,
            start: startValue,
            end: endValue,
            all_day: allDay,
            location,
            notes,
            recurrence,
            ...(reminders !== undefined ? { reminders } : {}),
          },
        }
    const ok = await onSubmit(result)
    setSaving(false)
    if (ok) onClose()
  }

  return (
    <Modal title={event ? '일정 수정' : '일정 추가'} onClose={onClose}>
      <form className="cal-form" onSubmit={(form) => void submit(form)}>
        <input
          className="title-input"
          placeholder="제목"
          value={title}
          onChange={(input) => setTitle(input.target.value)}
          autoFocus
        />
        <label className="inline">
          <input type="checkbox" checked={allDay} onChange={(input) => setAllDay(input.target.checked)} />
          종일
        </label>
        {allDay ? (
          <div className="pair">
            <input type="date" value={startDay} onChange={(input) => setStartDay(input.target.value)} aria-label="시작 날짜" />
            <span>–</span>
            <input type="date" value={lastDay} onChange={(input) => setLastDay(input.target.value)} aria-label="마지막 날짜" />
          </div>
        ) : (
          <div className="pair">
            <input
              type="datetime-local"
              value={start}
              onChange={(input) => {
                // 시작을 옮기면 길이를 지킨다.
                const length = new Date(end).getTime() - new Date(start).getTime()
                setStart(input.target.value)
                const next = new Date(new Date(input.target.value).getTime() + Math.max(length, 0))
                if (!Number.isNaN(next.getTime())) setEnd(toLocalInput(next))
              }}
              aria-label="시작"
            />
            <span>–</span>
            <input type="datetime-local" value={end} onChange={(input) => setEnd(input.target.value)} aria-label="끝" />
          </div>
        )}
        <RepeatEditor form={repeat} day={firstDay} onChange={setRepeat} />
        <Field label="알림">
          <select value={reminder} onChange={(input) => setReminder(input.target.value)}>
            <option value="default">캘린더 기본값</option>
            <option value="none">없음</option>
            {REMINDER_CHOICES.map((minutes) => (
              <option key={minutes} value={minutes}>
                {formatReminder(minutes)}
              </option>
            ))}
            {reminder === 'keep' && event && (
              <option value="keep">{event.reminders.map(formatReminder).join(', ')}</option>
            )}
          </select>
        </Field>
        <Field label="캘린더">
          <select value={calendarId} onChange={(input) => setCalendarId(input.target.value)} disabled={Boolean(event)}>
            {(event ? calendars.filter((calendar) => calendar.id === event.calendar_id) : writable).map((calendar) => (
              <option key={calendar.id} value={calendar.id}>
                {calendar.source === 'google' ? `Google · ${calendar.name}` : calendar.name}
              </option>
            ))}
          </select>
        </Field>
        <Field label="장소">
          <input value={location} onChange={(input) => setLocation(input.target.value)} />
        </Field>
        <Field label="메모">
          <textarea rows={3} value={notes} onChange={(input) => setNotes(input.target.value)} />
        </Field>
        {error && <p className="hint error">{error}</p>}
        <div className="cal-modal-actions">
          <button type="button" onClick={onClose}>
            취소
          </button>
          <button type="submit" className="primary" disabled={saving}>
            {saving ? '저장 중…' : '저장'}
          </button>
        </div>
      </form>
    </Modal>
  )
}

function Field({ label, children }: { label: string; children: ReactNode }) {
  return (
    <label className="field">
      <span>{label}</span>
      {children}
    </label>
  )
}

function RepeatEditor({ form, day, onChange }: { form: RepeatForm; day: string; onChange: (form: RepeatForm) => void }) {
  const weekday = WEEKDAYS[new Date(`${day}T00:00:00`).getDay()]
  const kinds: [RepeatKind, string][] = [
    ['none', '반복 안 함'],
    ['daily', '매일'],
    ['weekly', '매주'],
    ['monthly-date', `매월 ${Number(day.slice(8))}일`],
    ['monthly-weekday', `매월 ${weekOfMonth(day)}번째 ${weekday}요일`],
    ['yearly', `매년 ${Number(day.slice(5, 7))}월 ${Number(day.slice(8))}일`],
    ['custom', '사용자 지정(RRULE)'],
  ]
  return (
    <div className="repeat">
      <Field label="반복">
        <select value={form.kind} onChange={(input) => onChange({ ...form, kind: input.target.value as RepeatKind })}>
          {kinds.map(([kind, label]) => (
            <option key={kind} value={kind}>
              {label}
            </option>
          ))}
        </select>
      </Field>
      {form.kind === 'weekly' && (
        <div className="weekdays" role="group" aria-label="요일">
          {WEEKDAYS.map((name, index) => (
            <button
              type="button"
              key={name}
              aria-pressed={form.weekdays.includes(index)}
              onClick={() =>
                onChange({
                  ...form,
                  weekdays: form.weekdays.includes(index)
                    ? form.weekdays.filter((day) => day !== index)
                    : [...form.weekdays, index],
                })
              }
            >
              {name}
            </button>
          ))}
        </div>
      )}
      {form.kind === 'custom' && (
        <Field label="RRULE">
          <input
            placeholder="FREQ=MONTHLY;BYMONTHDAY=-1"
            value={form.custom}
            onChange={(input) => onChange({ ...form, custom: input.target.value })}
          />
        </Field>
      )}
      {form.kind !== 'none' && form.kind !== 'custom' && (
        <div className="repeat-end">
          <label>
            간격
            <input
              type="number"
              min={1}
              max={99}
              value={form.interval}
              onChange={(input) => onChange({ ...form, interval: Math.max(1, Number(input.target.value) || 1) })}
            />
          </label>
          <select
            value={form.end.kind}
            onChange={(input) => {
              const kind = input.target.value
              onChange({
                ...form,
                end:
                  kind === 'until'
                    ? { kind: 'until', date: addDays(day, 30) }
                    : kind === 'count'
                      ? { kind: 'count', count: 10 }
                      : { kind: 'never' },
              })
            }}
            aria-label="종료 조건"
          >
            <option value="never">계속</option>
            <option value="until">날짜까지</option>
            <option value="count">횟수</option>
          </select>
          {form.end.kind === 'until' && (
            <input
              type="date"
              value={form.end.date}
              onChange={(input) => onChange({ ...form, end: { kind: 'until', date: input.target.value } })}
              aria-label="종료 날짜"
            />
          )}
          {form.end.kind === 'count' && (
            <input
              type="number"
              min={1}
              value={form.end.count}
              onChange={(input) => onChange({ ...form, end: { kind: 'count', count: Math.max(1, Number(input.target.value) || 1) } })}
              aria-label="반복 횟수"
            />
          )}
        </div>
      )}
    </div>
  )
}

const SCOPES: [EditScope, string][] = [
  ['this', '이 일정만'],
  ['following', '이 일정과 이후 모든 일정'],
  ['all', '모든 일정'],
]

/** 반복 일정을 고치거나 지울 범위를 묻는다. */
export function ScopeDialog({
  action,
  allowThis,
  onPick,
  onClose,
}: {
  action: '수정' | '삭제'
  allowThis: boolean
  onPick: (scope: EditScope) => void
  onClose: () => void
}) {
  const options = SCOPES.filter(([scope]) => allowThis || scope !== 'this')
  const [scope, setScope] = useState<EditScope>(options[0][0])
  return (
    <Modal title={`반복 일정 ${action}`} onClose={onClose}>
      <div className="cal-form">
        {options.map(([value, label]) => (
          <label key={value} className="inline">
            <input type="radio" name="scope" checked={scope === value} onChange={() => setScope(value)} />
            {label}
          </label>
        ))}
        {!allowThis && <p className="cal-note">반복 규칙을 바꾸면 한 회차만 고칠 수는 없습니다.</p>}
        <div className="cal-modal-actions">
          <button type="button" onClick={onClose}>
            취소
          </button>
          <button type="button" className={action === '삭제' ? 'danger' : 'primary'} onClick={() => onPick(scope)}>
            {action}
          </button>
        </div>
      </div>
    </Modal>
  )
}

interface SettingsProps {
  calendars: CalendarView[]
  settings: CalendarSettings
  sync: SyncStatus | null
  onSave: (settings: CalendarSettings) => Promise<boolean>
  onToggleImport: (calendar: CalendarView, enabled: boolean) => void
  onSyncNow: () => void
  onClose: () => void
}

/** 캘린더 설정: Google 연결 상태, 동작, 가져올 캘린더. */
export function SettingsDialog({ calendars, settings, sync, onSave, onToggleImport, onSyncNow, onClose }: SettingsProps) {
  const writable = calendars.filter((calendar) => !calendar.read_only && calendar.enabled)
  const google = calendars.filter((calendar) => calendar.source === 'google')
  const defaultId = calendars.find((calendar) => calendar.agent_default)?.id ?? ''
  const save = (patch: Partial<CalendarSettings>) => void onSave({ ...settings, ...patch })
  return (
    <Modal title="캘린더 설정" onClose={onClose} wide>
      <div className="cal-settings">
        <section className="card">
          <h3>계정</h3>
          <Account sync={sync} onSyncNow={onSyncNow} />
        </section>
        <section className="card">
          <h3>동작</h3>
          <div className="opt">
            에이전트가 새 일정을 넣을 캘린더
            <select
              className="r"
              value={settings.default_calendar ?? defaultId}
              onChange={(input) => save({ default_calendar: input.target.value })}
            >
              {writable.map((calendar) => (
                <option key={calendar.id} value={calendar.id}>
                  {calendar.source === 'google' ? `Google · ${calendar.name}` : calendar.name}
                </option>
              ))}
            </select>
          </div>
          <div className="opt">
            동기화 주기
            <select
              className="r"
              value={settings.sync_minutes}
              onChange={(input) => save({ sync_minutes: Number(input.target.value) })}
            >
              <option value={5}>5분</option>
              <option value={15}>15분</option>
              <option value={0}>수동</option>
            </select>
          </div>
          <div className="opt">
            에이전트의 일정 수정·삭제
            <select
              className="r"
              value={settings.agent_edit}
              onChange={(input) => save({ agent_edit: input.target.value as CalendarSettings['agent_edit'] })}
            >
              <option value="own_only">에이전트가 만든 일정만</option>
              <option value="all">모두 허용</option>
            </select>
          </div>
        </section>
        <section className="card span">
          <h3>가져올 캘린더</h3>
          {google.length === 0 && <p className="cal-note">Google 캘린더를 연결하면 여기서 가져올 캘린더를 고릅니다.</p>}
          {google.map((calendar) => (
            <label key={calendar.id} className="opt" style={{ '--c': calendar.color } as CSSProperties}>
              <input
                type="checkbox"
                checked={calendar.enabled}
                onChange={(input) => onToggleImport(calendar, input.target.checked)}
              />
              <span className="chk" />
              {calendar.name}
              {calendar.primary && <span className="pill">기본</span>}
              <span className="pill">{ACCESS_LABEL[calendar.access]}</span>
              <span className="r muted">{calendar.read_only ? '읽기 전용' : '읽기·쓰기'}</span>
            </label>
          ))}
        </section>
      </div>
    </Modal>
  )
}

function Account({ sync, onSyncNow }: { sync: SyncStatus | null; onSyncNow: () => void }) {
  if (!sync || sync.state === 'not_configured') {
    return (
      <div className="acct-guide">
        <p>
          <b>미설정</b> · 지금은 Peter 로컬 캘린더만 씁니다.
        </p>
        <ol>
          <li>Google Cloud 콘솔에서 Gmail과 같은 OAuth 클라이언트에 Google Calendar API를 켭니다.</li>
          <li>
            OAuth 2.0 Playground에서 <code>gmail.modify</code>와 <code>https://www.googleapis.com/auth/calendar</code> 범위를
            함께 승인해 새로고침 토큰을 받습니다.
          </li>
          <li>
            <code>.env</code>에 <code>GOOGLE_CLIENT_ID</code>, <code>GOOGLE_CLIENT_SECRET</code>, <code>GOOGLE_REFRESH_TOKEN</code>을
            넣고 서버를 다시 시작합니다(Gmail도 이 값을 씁니다).
          </li>
          <li>OAuth 앱이 “테스트” 상태면 토큰이 7일 뒤 만료됩니다. 앱을 “프로덕션”으로 바꿔 두세요.</li>
        </ol>
      </div>
    )
  }
  if (sync.state === 'needs_reconnect') {
    return (
      <div className="acct">
        <div className="av">G</div>
        <div>
          <div>다시 연결 필요</div>
          <div className="err-t">● 새로고침 토큰이 만료되었거나 취소되었습니다</div>
          <p className="cal-note">
            새 <code>GOOGLE_REFRESH_TOKEN</code>을 받아 넣고 서버를 다시 시작하세요. OAuth 앱을 “프로덕션”으로 바꾸면 7일 만료가
            없어집니다.
          </p>
        </div>
      </div>
    )
  }
  return (
    <div className="acct">
      <div className="av">G</div>
      <div>
        <div>Google 계정 연결됨</div>
        <div className={sync.state === 'error' ? 'err-t' : 'ok-t'}>
          ● {sync.state === 'error' ? `동기화 실패: ${sync.message ?? ''}` : 'Calendar 권한 허용됨'}
        </div>
        <div className="muted small">
          {sync.last_synced_at ? `마지막 동기화 ${formatAgo(sync.last_synced_at)}` : '아직 동기화하지 않음'}
        </div>
      </div>
      <button type="button" className="r" onClick={onSyncNow} disabled={sync.state === 'syncing'}>
        지금 동기화
      </button>
    </div>
  )
}
