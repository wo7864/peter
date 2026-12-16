import { useState, type CSSProperties, type KeyboardEvent, type PointerEvent as ReactPointerEvent } from 'react'

interface Limits {
  initial?: number
  min?: number
  max?: number
  /** 칸이 아닌 쪽(본문)에 남겨 둘 최소 너비. */
  rest?: number
}

export interface SideWidth {
  width: number
  min: number
  max: number
  /** 칸에 붙이는 너비. CSS에서는 `--pane-w`로 읽는다. */
  style: CSSProperties
  startDrag: (event: ReactPointerEvent<HTMLDivElement>) => void
  onKey: (event: KeyboardEvent<HTMLDivElement>) => void
  reset: () => void
}

/**
 * 오른쪽 칸의 너비. `SideGrip`으로 왼쪽 가장자리를 끌어 바꾸고 `key`로 localStorage에 남긴다.
 * 같은 자리에 번갈아 뜨는 칸은 같은 `key`를 쓴다. 칸의 CSS는 `width`를 변수로 받아 쓴다.
 */
export function useSideWidth(key: string, { initial = 430, min = 340, max = 760, rest = 360 }: Limits = {}): SideWidth {
  const [width, setWidth] = useState(() => {
    const value = Number(localStorage.getItem(key))
    return Number.isFinite(value) && value >= min ? Math.min(value, max) : initial
  })
  const clamp = (value: number, page: number) => Math.round(Math.min(Math.max(min, Math.min(max, page - rest)), Math.max(min, value)))
  const save = (value: number) => localStorage.setItem(key, String(value))

  const startDrag = (event: ReactPointerEvent<HTMLDivElement>) => {
    const { panel, page } = around(event.currentTarget)
    if (!panel) return
    event.preventDefault()
    const startX = event.clientX
    const startW = panel.getBoundingClientRect().width
    const handle = event.currentTarget
    handle.setPointerCapture(event.pointerId)
    document.body.classList.add('side-resizing')
    let last = startW
    const move = (e: PointerEvent) => {
      last = clamp(startW + startX - e.clientX, page)
      setWidth(last)
    }
    const end = () => {
      handle.removeEventListener('pointermove', move)
      handle.removeEventListener('pointerup', end)
      handle.removeEventListener('pointercancel', end)
      document.body.classList.remove('side-resizing')
      // 누르기만 했으면 지금 너비를 남기지 않는다.
      if (last !== startW) save(last)
    }
    handle.addEventListener('pointermove', move)
    handle.addEventListener('pointerup', end)
    handle.addEventListener('pointercancel', end)
  }

  const onKey = (event: KeyboardEvent<HTMLDivElement>) => {
    const step = event.shiftKey ? 48 : 16
    const delta = event.key === 'ArrowLeft' ? step : event.key === 'ArrowRight' ? -step : 0
    const { panel, page } = around(event.currentTarget)
    if (!delta || !panel) return
    event.preventDefault()
    const next = clamp(panel.getBoundingClientRect().width + delta, page)
    setWidth(next)
    save(next)
  }

  const reset = () => {
    setWidth(initial)
    localStorage.removeItem(key)
  }

  return { width, style: { '--pane-w': `${width}px` } as CSSProperties, min, max, startDrag, onKey, reset }
}

/** 손잡이가 든 칸과 그 칸이 놓인 페이지의 너비. */
function around(handle: HTMLElement): { panel: HTMLElement | null; page: number } {
  const panel = handle.parentElement
  return { panel, page: panel?.parentElement?.clientWidth ?? 0 }
}
