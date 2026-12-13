import { useRef, useState, type ReactNode, type RefObject, type TouchEvent } from 'react'
import './ui.css'

/** 이만큼 넘게 당기면 새로고침한다(px). */
const TRIGGER_PX = 64
/** 표시가 따라 내려오는 최대 거리(px). */
const MAX_PULL_PX = 96

/**
 * 맨 위에서 아래로 당기면 새로고침하는 스크롤 영역.
 * 홈 화면 앱은 Safari의 당겨서 새로고침이 없어 직접 만든다.
 */
export function PullToRefresh({
  onRefresh,
  children,
  className,
  scrollRef,
}: {
  onRefresh: () => Promise<unknown>
  children: ReactNode
  className?: string
  /** 바깥에서 스크롤 위치를 다룰 때(탭을 다시 눌러 맨 위로 등). */
  scrollRef?: RefObject<HTMLDivElement | null>
}) {
  const own = useRef<HTMLDivElement>(null)
  const scroller = scrollRef ?? own
  const start = useRef<number | null>(null)
  const [pull, setPull] = useState(0)
  const [busy, setBusy] = useState(false)

  const onTouchStart = (event: TouchEvent) => {
    start.current = !busy && (scroller.current?.scrollTop ?? 0) <= 0 ? event.touches[0].clientY : null
  }
  const onTouchMove = (event: TouchEvent) => {
    if (start.current === null) return
    const dy = event.touches[0].clientY - start.current
    // 당기는 만큼의 절반만 따라오게 해 저항감을 준다.
    setPull(dy > 0 ? Math.min(MAX_PULL_PX, dy / 2) : 0)
  }
  const onTouchEnd = () => {
    const pulled = pull
    start.current = null
    setPull(0)
    if (pulled < TRIGGER_PX / 2 || busy) return
    setBusy(true)
    void onRefresh().finally(() => setBusy(false))
  }

  const shown = busy ? TRIGGER_PX / 2 : pull
  return (
    <div
      ref={scroller}
      className={className ? `m-ptr ${className}` : 'm-ptr'}
      onTouchStart={onTouchStart}
      onTouchMove={onTouchMove}
      onTouchEnd={onTouchEnd}
      onTouchCancel={onTouchEnd}
    >
      <div
        className="m-ptr-indicator"
        style={{ height: shown }}
        data-pulling={pull > 0}
        data-ready={busy || pull >= TRIGGER_PX / 2}
        aria-hidden={!busy}
        role={busy ? 'status' : undefined}
      >
        {(busy || pull > 8) && <span className="m-spinner" data-spinning={busy} aria-label={busy ? '새로고침 중' : undefined} />}
      </div>
      {children}
    </div>
  )
}
