import { useEffect, useRef, type ReactNode, type TouchEvent } from 'react'
import { createPortal } from 'react-dom'
import { useLeave } from './motion'
import './ui.css'

/** 손잡이를 이만큼 넘게 내리면 닫는다(px). */
const CLOSE_DRAG_PX = 90

interface Props {
  title: string
  onClose: () => void
  children: ReactNode
  /** 제목 줄 오른쪽 동작. */
  action?: ReactNode
}

/**
 * 화면 아래에서 올라오는 시트. 배경을 누르거나, 손잡이를 아래로 밀거나, Esc로 닫는다.
 * 열려 있는 동안 본문 스크롤 위치를 지키고 시트에 초점을 둔다.
 */
export function BottomSheet({ title, onClose, children, action }: Props) {
  const sheet = useRef<HTMLDivElement>(null)
  const backdrop = useRef<HTMLDivElement>(null)
  useLeave(backdrop, 'sheet')
  const drag = useRef<{ startY: number; dy: number } | null>(null)
  // 부모가 매번 새 함수를 넘겨도 초점을 다시 옮기지 않도록 최신 값만 기억한다.
  const close = useRef(onClose)
  useEffect(() => {
    close.current = onClose
  }, [onClose])

  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null
    sheet.current?.focus()
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') close.current()
    }
    window.addEventListener('keydown', onKey)
    return () => {
      window.removeEventListener('keydown', onKey)
      previous?.focus?.()
    }
  }, [])

  const onTouchStart = (event: TouchEvent) => {
    drag.current = { startY: event.touches[0].clientY, dy: 0 }
  }
  const onTouchMove = (event: TouchEvent) => {
    if (!drag.current || !sheet.current) return
    const dy = Math.max(0, event.touches[0].clientY - drag.current.startY)
    drag.current.dy = dy
    // 손가락을 바로 따라가게 되돌아가는 전환을 끈다.
    sheet.current.style.transition = 'none'
    sheet.current.style.transform = `translateY(${dy}px)`
  }
  const onTouchEnd = () => {
    const dy = drag.current?.dy ?? 0
    drag.current = null
    // 닫을 때는 놓은 자리에서 이어서 내려간다.
    if (dy > CLOSE_DRAG_PX) {
      onClose()
      return
    }
    if (!sheet.current) return
    sheet.current.style.transition = ''
    sheet.current.style.transform = ''
  }

  return createPortal(
    <div ref={backdrop} className="m-sheet-backdrop" onClick={(event) => event.target === event.currentTarget && onClose()}>
      <div ref={sheet} className="m-sheet" role="dialog" aria-modal="true" aria-label={title} tabIndex={-1}>
        <div className="m-sheet-grip" onTouchStart={onTouchStart} onTouchMove={onTouchMove} onTouchEnd={onTouchEnd}>
          <span aria-hidden="true" />
          <div className="m-sheet-head">
            <h2>{title}</h2>
            {action}
            <button type="button" className="m-sheet-close" onClick={onClose}>
              닫기
            </button>
          </div>
        </div>
        <div className="m-sheet-body">{children}</div>
      </div>
    </div>,
    document.body,
  )
}
