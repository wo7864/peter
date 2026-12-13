import { useEffect, useRef, useState } from 'react'
import { scrollBehavior } from '../../shared/ui/motion'
import { sessionTime } from '../sessions/model'
import { Icon, type IconName } from './icons'
import { filterTimeline, type TimelineFilter, type TimelineItem, type TimelineKind } from './model'
import { ReasonBars } from './SelfHealCallout'
import type { IncidentHistoryView } from './selfHeal'

const FILTERS: { id: TimelineFilter; label: string }[] = [
  { id: 'all', label: '전체' },
  { id: 'play', label: '플레이' },
  { id: 'heal', label: '자기개선' },
  { id: 'boss', label: '보스' },
]

const TYPE: Record<TimelineKind, { icon: IconName; label: string }> = {
  play: { icon: 'session', label: '플레이' },
  heal: { icon: 'wrench', label: '자기개선' },
  boss: { icon: 'flag', label: '보스' },
}

const PAGE = 20

/** 진행 기록·플레이 세션·자기개선을 시간순 한 줄기로. 곡선에서 고른 판은 강조한다. */
export function GameRecords({
  items,
  history,
  filter,
  onFilter,
  selectedRun,
  onSelectRun,
  onOpenSession,
  loading,
  error,
}: {
  items: TimelineItem[]
  history: IncidentHistoryView[]
  filter: TimelineFilter
  onFilter: (filter: TimelineFilter) => void
  selectedRun: number | null
  onSelectRun: (run: number | null) => void
  onOpenSession: (id: string) => void
  loading: boolean
  error: string | null
}) {
  const [limit, setLimit] = useState(PAGE)
  const listRef = useRef<HTMLOListElement | null>(null)
  const shown = filterTimeline(items, filter)
  const targetIndex = selectedRun === null ? -1 : shown.findIndex((item) => item.run === selectedRun)
  const visible = Math.max(limit, targetIndex + 1)

  useEffect(() => {
    if (selectedRun === null) return
    listRef.current?.querySelector('[data-hl="true"]')?.scrollIntoView({ block: 'center', behavior: scrollBehavior() })
  }, [selectedRun, filter])

  return (
    <section className="gz-card" id="gz-records">
      <div className="gz-card-head">
        <h3>기록</h3>
        <div className="gz-chips" role="group" aria-label="기록 종류">
          {FILTERS.map((entry) => (
            <button
              key={entry.id}
              type="button"
              className="gz-chip"
              aria-pressed={filter === entry.id}
              onClick={() => onFilter(entry.id)}
            >
              {entry.label}
              <span className="gz-chip-count">{filterTimeline(items, entry.id).length}</span>
            </button>
          ))}
        </div>
      </div>
      {filter === 'heal' && <ReasonBars history={history} />}
      {error && <p className="gz-error">{error}</p>}
      {!error && loading && items.length === 0 && <p className="gz-empty">불러오는 중…</p>}
      {!loading && shown.length === 0 && <p className="gz-empty">아직 기록이 없습니다.</p>}
      <ol className="gz-timeline" ref={listRef}>
        {shown.slice(0, visible).map((item) => {
          const clickable = item.sessionId !== undefined || item.run !== null
          const highlighted = selectedRun !== null && item.run === selectedRun
          const activate = () => {
            if (item.sessionId) onOpenSession(item.sessionId)
            else if (item.run !== null) onSelectRun(highlighted ? null : item.run)
          }
          return (
            <li
              key={item.id}
              className="gz-event"
              data-kind={item.kind}
              data-hl={highlighted}
              data-clickable={clickable}
              tabIndex={clickable ? 0 : undefined}
              onClick={clickable ? activate : undefined}
              onKeyDown={(event) => {
                if (clickable && event.target === event.currentTarget && (event.key === 'Enter' || event.key === ' ')) {
                  event.preventDefault()
                  activate()
                }
              }}
            >
              <span className="gz-time">{item.at === null ? '—' : `${item.approx ? '~' : ''}${sessionTime(item.at)}`}</span>
              <span className="gz-type" title={TYPE[item.kind].label}>
                <Icon name={TYPE[item.kind].icon} />
              </span>
              <div className="gz-event-body">
                <div className="gz-event-title">{item.title}</div>
                {item.subtitle && <div className="gz-event-sub">{item.subtitle}</div>}
                {item.detail && (
                  <details onClick={(event) => event.stopPropagation()}>
                    <summary>자세히</summary>
                    <p>{item.detail}</p>
                  </details>
                )}
              </div>
              <div className="gz-event-out">
                <span className="gz-badge" data-tone={item.badge.tone}>
                  {item.badge.text}
                </span>
                {item.delta && <div className="gz-event-sub">{item.delta}</div>}
              </div>
            </li>
          )
        })}
      </ol>
      {shown.length > visible && (
        <button type="button" className="gz-btn ghost gz-more" onClick={() => setLimit(visible + PAGE)}>
          {shown.length - visible}개 더 보기
        </button>
      )}
      {items.some((item) => item.approx) && (
        <p className="gz-foot">~ 표시는 진행 기록에 시각이 없어 자기개선·세션 시각으로 추정한 값입니다.</p>
      )}
    </section>
  )
}
