import { useEffect, useRef, type RefObject } from 'react'

/** 화면 왼쪽 끝에서 이 폭 안에서 시작한 터치만 뒤로 가기로 본다(px). */
const EDGE_PX = 24
/** 이만큼 넘게 밀면 뒤로 간다(px). */
const BACK_PX = 80

/**
 * 왼쪽 가장자리에서 오른쪽으로 밀면 화면이 손가락을 따라 움직이고, 충분히 밀면 뒤로 간다.
 * 홈 화면 앱(standalone)은 Safari의 뒤로 제스처가 없어 직접 만든다. `onBack`이 없으면(루트 화면) 끈다.
 */
export function useEdgeSwipeBack(target: RefObject<HTMLElement | null>, onBack: (() => void) | null): void {
  const latest = useRef(onBack)
  useEffect(() => {
    latest.current = onBack
  }, [onBack])
  const enabled = onBack !== null

  useEffect(() => {
    const element = target.current
    if (!element || !enabled) return
    let start: { x: number; y: number } | null = null
    let dx = 0
    let horizontal: boolean | null = null

    const reset = () => {
      element.style.transition = ''
      element.style.transform = ''
    }
    const onStart = (event: TouchEvent) => {
      const touch = event.touches[0]
      start = touch.clientX <= EDGE_PX ? { x: touch.clientX, y: touch.clientY } : null
      dx = 0
      horizontal = null
    }
    const onMove = (event: TouchEvent) => {
      if (!start) return
      const touch = event.touches[0]
      const moveX = touch.clientX - start.x
      const moveY = touch.clientY - start.y
      if (horizontal === null && Math.abs(moveX) + Math.abs(moveY) > 8) horizontal = Math.abs(moveX) > Math.abs(moveY)
      if (!horizontal) return
      event.preventDefault()
      dx = Math.max(0, moveX)
      element.style.transition = 'none'
      element.style.transform = `translateX(${dx}px)`
    }
    const onEnd = () => {
      if (!start) return
      start = null
      if (horizontal && dx > BACK_PX) {
        // 화면이 바뀌는 순간(`ScreenTransition`) 손을 뗀 자리에서 이어서 넘긴다. 바뀌지 않으면 되돌린다.
        latest.current?.()
        window.setTimeout(reset, 300)
        return
      }
      element.style.transition = 'transform var(--dur-base) var(--ease-out)'
      element.style.transform = ''
      window.setTimeout(reset, 200)
    }

    element.addEventListener('touchstart', onStart, { passive: true })
    element.addEventListener('touchmove', onMove, { passive: false })
    element.addEventListener('touchend', onEnd)
    element.addEventListener('touchcancel', onEnd)
    return () => {
      element.removeEventListener('touchstart', onStart)
      element.removeEventListener('touchmove', onMove)
      element.removeEventListener('touchend', onEnd)
      element.removeEventListener('touchcancel', onEnd)
      reset()
    }
  }, [target, enabled])
}
