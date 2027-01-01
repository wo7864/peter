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
      <div className="cal-chips" role="group" aria-label="보이는 캘린더">
        {shown.map((calendar) => (
          <button
            key={calendar.id}
            type="button"
            className="cal-chip"
            aria-pressed={calendar.visible}
            style={{ '--c': calendar.color } as CSSProperties}
            title={calendar.read_only ? `${calendar.name} · 읽기 전용` : calendar.name}
            onClick={() => props.onToggleCalendar(calendar)}
          >
            <span className="cal-chip-dot" aria-hidden="true" />
            {calendar.name}
          </button>
        ))}
        <button type="button" className="cal-chip" aria-pressed={props.showSchedules} onClick={props.onToggleSchedules}>
          <Icon name="clock" size={13} />
          예약 실행
        </button>
      </div>
      <span className="cal-bar-space" />
      <SyncButton sync={sync} onSyncNow={props.onSyncNow} />
      <button type="button" className="cal-icon-btn" aria-label="캘린더 설정" onClick={props.onOpenSettings}>
        <Icon name="gear" size={17} />
      </button>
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
      title={sync.message ?? '지금 동기화'}
      disabled={sync.state === 'syncing'}
      onClick={onSyncNow}
    >
      <Icon name="rotate" size={13} />
      {text}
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
