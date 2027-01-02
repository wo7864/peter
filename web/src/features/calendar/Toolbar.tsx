import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import type { CalendarView } from '../../shared/types/CalendarView'
import type { SyncStatus } from '../../shared/types/SyncStatus'
import { Icon } from '../../shared/ui/icons'
import { Layer } from '../../shared/ui/Layer'
import { formatAgo, shiftView, todayKey, viewTitle, type ViewMode } from './dates'

const VIEW_LABEL: Record<Exclude<ViewMode, 'day'>, string> = { month: '월', week: '주', list: '목록' }

interface BarProps {
  view: ViewMode
  date: string
  calendars: CalendarView[]
  sync: SyncStatus | null
  showSchedules: boolean
  onGo: (patch: { date?: string; view?: ViewMode }) => void
  onToggleCalendar: (calendar: CalendarView) => void
  onToggleSchedules: () => void
  onSyncNow: () => void
  onOpenSettings: () => void
  onAdd: () => void
}

/** PC 캘린더 머리줄: 기간 이동, 캘린더 거르기, 동기화, 보기, 일정 추가. */
export function CalendarBar(props: BarProps) {
  const { view, date, calendars, sync } = props
  const shown = calendars.filter((calendar) => calendar.source === 'local' || calendar.enabled)
  return (
    <div className="bar">
      <h1 className="t">{viewTitle(view, date)}</h1>
      <button type="button" className="cal-icon-btn" aria-label="이전" onClick={() => props.onGo({ date: shiftView(view, date, -1) })}>
        <Icon name="back" size={18} />
      </button>
      <button type="button" className="cal-icon-btn" aria-label="다음" onClick={() => props.onGo({ date: shiftView(view, date, 1) })}>
        <Icon name="chevron" size={18} />
      </button>
      <button type="button" className="btn-sm" onClick={() => props.onGo({ date: todayKey() })}>
        오늘
      </button>
      <span className="cal-bar-space" />
      <CalendarMenu
        calendars={shown}
        showSchedules={props.showSchedules}
        onToggleCalendar={props.onToggleCalendar}
        onToggleSchedules={props.onToggleSchedules}
        onOpenSettings={props.onOpenSettings}
      />
      <SyncButton sync={sync} onSyncNow={props.onSyncNow} />
      <div className="seg" role="tablist" aria-label="보기">
        {(Object.keys(VIEW_LABEL) as (keyof typeof VIEW_LABEL)[]).map((option) => (
          <button type="button" key={option} role="tab" aria-selected={view === option} onClick={() => props.onGo({ view: option })}>
            {VIEW_LABEL[option]}
          </button>
        ))}
      </div>
      <button type="button" className="btn-sm btn-pri cal-add-btn" onClick={props.onAdd}>
        <Icon name="plus" size={15} />
        일정
      </button>
    </div>
  )
}

/**
 * 보이는 캘린더 고르기. 캘린더가 늘어도 머리줄은 한 줄이 되도록 단추 하나로 접는다.
 * 단추에는 켜진 캘린더 색 점만 보이고, 누르면 캘린더별 스위치·예약 실행·캘린더 설정이 뜬다.
 */
function CalendarMenu(props: {
  calendars: CalendarView[]
  showSchedules: boolean
  onToggleCalendar: (calendar: CalendarView) => void
  onToggleSchedules: () => void
  onOpenSettings: () => void
}) {
  const [open, setOpen] = useState(false)
  const root = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!open) return
    const onDown = (event: PointerEvent) => {
      if (!root.current?.contains(event.target as Node)) setOpen(false)
    }
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setOpen(false)
    }
    window.addEventListener('pointerdown', onDown, true)
    window.addEventListener('keydown', onKey)
    return () => {
      window.removeEventListener('pointerdown', onDown, true)
      window.removeEventListener('keydown', onKey)
    }
  }, [open])
  const visible = props.calendars.filter((calendar) => calendar.visible)
  const hidden = props.calendars.length - visible.length
  return (
    <div className="cal-menu" ref={root}>
      <button
        type="button"
        className="cal-menu-btn"
        aria-haspopup="true"
        aria-expanded={open}
        title={hidden ? `캘린더 ${hidden}개 숨김` : '보이는 캘린더'}
        onClick={() => setOpen((value) => !value)}
      >
        <span className="cal-menu-dots" aria-hidden="true">
          {visible.slice(0, 4).map((calendar) => (
            <span key={calendar.id} style={{ '--c': calendar.color } as CSSProperties} />
          ))}
        </span>
        캘린더
        {hidden > 0 && <span className="cal-menu-hidden">{hidden}개 숨김</span>}
        <Icon name="chevron" size={14} />
      </button>
      {open && (
        <div className="cal-menu-pop" role="group" aria-label="보이는 캘린더">
          <ul className="set-group">
            {props.calendars.map((calendar) => (
              <li key={calendar.id}>
                <label className="set-row">
                  <span className="cal-chip-dot" style={{ '--c': calendar.color } as CSSProperties} aria-hidden="true" />
                  <span className="set-row-main">
                    <b title={calendar.name}>{calendar.name}</b>
                    {calendar.read_only && <small>읽기 전용</small>}
                  </span>
                  <input type="checkbox" className="switch" checked={calendar.visible} onChange={() => props.onToggleCalendar(calendar)} />
                </label>
              </li>
            ))}
          </ul>
          <ul className="set-group">
            <li>
              <label className="set-row">
                <Icon name="clock" size={15} />
                <span className="set-row-main"><b>예약 실행 겹쳐 보기</b></span>
                <input type="checkbox" className="switch" checked={props.showSchedules} onChange={props.onToggleSchedules} />
              </label>
            </li>
          </ul>
          <button
            type="button"
            className="cal-menu-settings"
            onClick={() => {
              setOpen(false)
              props.onOpenSettings()
            }}
          >
            <Icon name="gear" size={15} />
            캘린더 설정
          </button>
        </div>
      )}
    </div>
  )
}

/** Google 동기화 상태. 누르면 지금 동기화한다. */
function SyncButton({ sync, onSyncNow }: { sync: SyncStatus | null; onSyncNow: () => void }) {
  if (!sync || sync.state === 'not_configured') return null
  const text = {
    idle: sync.last_synced_at ? `Google ${formatAgo(sync.last_synced_at)}` : 'Google 동기화 대기',
    syncing: 'Google 동기화 중…',
    error: 'Google 동기화 실패',
    needs_reconnect: 'Google 다시 연결 필요',
  }[sync.state]
  return (
    <button
      type="button"
      className="cal-sync"
      data-state={sync.state}
      title={sync.message ?? `${text} · 지금 동기화`}
      aria-label={text}
      disabled={sync.state === 'syncing'}
      onClick={onSyncNow}
    >
      <Icon name="rotate" size={13} />
      <span className="cal-sync-text">{text}</span>
    </button>
  )
}

const POP_W = 320
const GAP = 8

/**
 * 누른 일정 옆에 뜨는 상세. 자리를 모르면(대화 카드에서 연 경우) 오른쪽 위에 띄운다.
 * 바깥을 누르거나 Esc로 닫는다.
 */
export function DetailPopover({ anchor, onClose, children }: { anchor: DOMRect | null; onClose: () => void; children: ReactNode }) {
  const box = useRef<HTMLDivElement>(null)
  const [style, setStyle] = useState<CSSProperties>({ visibility: 'hidden' })
  const close = useRef(onClose)
  useEffect(() => {
    close.current = onClose
  }, [onClose])

  useLayoutEffect(() => {
    const height = box.current?.offsetHeight ?? 300
    const maxTop = window.innerHeight - height - 12
    if (!anchor) {
      setStyle({ top: 76, right: 28 })
      return
    }
    const right = anchor.right + GAP + POP_W <= window.innerWidth - 12
    const left = right ? anchor.right + GAP : Math.max(12, anchor.left - GAP - POP_W)
    setStyle({ left, top: Math.max(12, Math.min(anchor.top - 8, maxTop)) })
  }, [anchor, children])

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape' && !event.defaultPrevented && !document.querySelector('.modal-backdrop')) close.current()
    }
    const onDown = (event: PointerEvent) => {
      const target = event.target as Element | null
      if (!target || box.current?.contains(target) || target.closest('.modal-backdrop, .ctx-menu')) return
      // 다른 일정을 누르면 그 일정이 새로 열리므로 여기서는 닫기만 한다.
      close.current()
    }
    window.addEventListener('keydown', onKey)
    window.addEventListener('pointerdown', onDown, true)
    return () => {
      window.removeEventListener('keydown', onKey)
      window.removeEventListener('pointerdown', onDown, true)
    }
  }, [])

  return (
    <Layer>
      <div ref={box} className="cal-pop" style={{ ...style, width: POP_W }}>
        {children}
      </div>
    </Layer>
  )
}
