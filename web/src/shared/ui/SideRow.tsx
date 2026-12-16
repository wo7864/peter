import { useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import './ui.css'

/** 본문(`panes-main`)을 남겨 두려면 있어야 하는 너비. */
const MAIN_MIN = 360
/** 넓은 칸(브라우저)은 자리가 모자라면 이만큼까지 줄어든다고 보고 계산한다. */
const PANE_SQUEEZED = 560

/**
 * 본문 하나와 오른쪽 칸 여러 개를 나란히 놓는 줄. 본문에는 `panes-main`, 칸에는 `panes-pane`을 붙이고
 * 칸의 너비는 `useSideWidth().style`로 준다. 칸이 하나면 칸 자신의 CSS를 따르고(좁은 창에서는 본문 위에 겹친다),
 * 둘 이상이면 겹치지 않게 늘어놓는다. 다 들어가지 않으면 본문을 잠시 감춘다.
 */
export function SideRow({ className, children }: { className: string; children: ReactNode }) {
  const row = useRef<HTMLDivElement>(null)
  const [layout, setLayout] = useState<'one' | 'many' | 'tight'>('one')

  // 칸이 열리고 닫히거나 너비가 바뀌면 다시 잰다.
  useLayoutEffect(() => {
    const element = row.current
    if (!element) return
    const measure = () => {
      const panes = [...element.querySelectorAll<HTMLElement>(':scope > .panes-pane')]
      if (panes.length < 2) return setLayout('one')
      const wanted = panes.reduce((sum, pane) => sum + Math.min(parseFloat(pane.style.getPropertyValue('--pane-w')) || 0, PANE_SQUEEZED), 0)
      setLayout(element.clientWidth - wanted < MAIN_MIN ? 'tight' : 'many')
    }
    measure()
    const size = new ResizeObserver(measure)
    size.observe(element)
    const panes = new MutationObserver(measure)
    panes.observe(element, { childList: true, subtree: false })
    return () => {
      size.disconnect()
      panes.disconnect()
    }
  }, [])

  return (
    <div ref={row} className={`panes-row ${className}`} data-panes={layout}>
      {children}
    </div>
  )
}
