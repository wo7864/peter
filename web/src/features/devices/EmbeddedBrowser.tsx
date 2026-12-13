import { invoke } from '@tauri-apps/api/core'
import { useEffect, useRef } from 'react'

const SYNC_MS = 100

/** 웹뷰는 하나라서 가장 최근에 열린 패널만 자리를 정한다. */
let owner: symbol | null = null

/**
 * 데스크톱 앱 안의 브라우저가 놓일 자리. 웹뷰는 앱 UI 위에 겹쳐 그려지므로,
 * 이 자리를 대화상자·메뉴가 덮거나 패널이 사라지면 웹뷰를 치운다.
 */
export function EmbeddedBrowser() {
  const slotRef = useRef<HTMLDivElement>(null)

  useEffect(() => {
    const me = Symbol('browser')
    owner = me
    let last: string | undefined
    const send = (bounds: { x: number; y: number; width: number; height: number } | null) => {
      const key = JSON.stringify(bounds)
      if (key === last) return
      last = key
      invoke('browser_bounds', { bounds }).catch(() => {
        last = undefined
      })
    }
    const sync = () => {
      const slot = slotRef.current
      if (owner !== me || !slot) return
      const { x, y, width, height } = slot.getBoundingClientRect()
      const visible = width > 1 && height > 1 && !covered(slot)
      send(visible ? { x, y, width, height } : null)
    }
    sync()
    const timer = window.setInterval(sync, SYNC_MS)
    return () => {
      window.clearInterval(timer)
      if (owner === me) {
        owner = null
        send(null)
      }
    }
  }, [])

  return <div className="browser-stage" ref={slotRef} />
}

/** 자리의 가운데나 모서리 위에 다른 요소가 올라와 있는지. */
function covered(slot: HTMLElement): boolean {
  const { left, top, right, bottom } = slot.getBoundingClientRect()
  const inset = 4
  const points = [
    [(left + right) / 2, (top + bottom) / 2],
    [left + inset, top + inset],
    [right - inset, top + inset],
    [left + inset, bottom - inset],
    [right - inset, bottom - inset],
  ]
  // 닫히는 중인 대화상자·메뉴는 누를 수 없어 `elementFromPoint`에 잡히지 않는다. 다 사라진 뒤에 웹뷰를 올린다.
  const closing = [...document.querySelectorAll('.motion-ghost')].map((ghost) => ghost.getBoundingClientRect())
  return points.some(([x, y]) => {
    if (closing.some((rect) => x >= rect.left && x <= rect.right && y >= rect.top && y <= rect.bottom)) return true
    const hit = document.elementFromPoint(x, y)
    return hit === null || !slot.contains(hit)
  })
}
