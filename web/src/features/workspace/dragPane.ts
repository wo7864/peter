import type { DragEvent } from 'react'
import { create } from 'zustand'
import { useLayout, type DropZone } from './layout'

/** 끌고 있는 탭(분할/합치기). */
export interface Dragging {
  project: string
  tab: string
  leafId: string
}

/** 놓으면 들어갈 분할 영역. */
export interface DropTarget {
  project: string
  leafId: string
  zone: DropZone
}

interface DropState {
  dragging: Dragging | null
  target: DropTarget | null
}

export const usePaneDrag = create<DropState>()(() => ({ dragging: null, target: null }))

const PANE_EDGE_RATIO = 0.28

function end() {
  usePaneDrag.setState({ dragging: null, target: null })
}

function sameTarget(a: DropTarget | null, b: DropTarget | null): boolean {
  if (a === b) return true
  if (!a || !b) return false
  return a.project === b.project && a.leafId === b.leafId && a.zone === b.zone
}

/** 탭을 끌어 화면을 분할하거나 다른 탭 칸에 합칠 수 있게 하는 속성. */
export function tabDragSource(project: string, tab: string, leafId: string) {
  return {
    draggable: true,
    onDragStart: (event: DragEvent) => {
      event.stopPropagation()
      event.dataTransfer.effectAllowed = 'move'
      event.dataTransfer.setData('text/plain', `tab:${project}/${tab}`)
      usePaneDrag.setState({ dragging: { project, tab, leafId }, target: null })
    },
    onDragEnd: end,
  }
}

/** 커서 좌표를 바탕으로 패널 내부의 분할 위치(상/하/좌/우/중앙)를 계산한다. */
export function detectPaneZone(
  rect: Pick<DOMRect, 'left' | 'top' | 'width' | 'height'>,
  clientX: number,
  clientY: number,
  allowCenter: boolean,
): DropZone | null {
  if (rect.width <= 0 || rect.height <= 0) return null
  const rx = Math.max(0, Math.min(1, (clientX - rect.left) / rect.width))
  const ry = Math.max(0, Math.min(1, (clientY - rect.top) / rect.height))

  if (rx >= PANE_EDGE_RATIO && rx <= 1 - PANE_EDGE_RATIO && ry >= PANE_EDGE_RATIO && ry <= 1 - PANE_EDGE_RATIO) {
    return allowCenter ? 'center' : null
  }

  const distances: Array<[DropZone, number]> = [
    ['top', ry],
    ['bottom', 1 - ry],
    ['left', rx],
    ['right', 1 - rx],
  ]
  distances.sort((a, b) => a[1] - b[1])
  return distances[0][0]
}

/** 붙은 패널의 각 분할 영역(잎)에 대한 드롭 대상 속성. */
export function paneDropTarget(project: string, leafId: string, tabCount: number) {
  return {
    onDragOver: (event: DragEvent) => {
      const { dragging, target } = usePaneDrag.getState()
      if (!dragging) return
      // 다른 프로젝트의 탭은 받지 않는다.
      if (dragging.project !== project) return

      event.preventDefault()
      event.stopPropagation()
      event.dataTransfer.dropEffect = 'move'

      const isSameLeaf = dragging.leafId === leafId
      if (isSameLeaf && tabCount <= 1) {
        if (target !== null) usePaneDrag.setState({ target: null })
        return
      }

      const rect = (event.currentTarget as HTMLElement).getBoundingClientRect()
      const zone = detectPaneZone(rect, event.clientX, event.clientY, !isSameLeaf)
      const next: DropTarget | null = zone ? { project, leafId, zone } : null
      if (!sameTarget(target, next)) usePaneDrag.setState({ target: next })
    },
    onDragLeave: (event: DragEvent) => {
      if (event.currentTarget.contains(event.relatedTarget as Node | null)) return
      const { target } = usePaneDrag.getState()
      if (target?.project === project && target.leafId === leafId) {
        usePaneDrag.setState({ target: null })
      }
    },
    onDrop: (event: DragEvent) => {
      const { dragging } = usePaneDrag.getState()
      if (!dragging) return
      if (dragging.project !== project) return

      event.preventDefault()
      event.stopPropagation()

      const isSameLeaf = dragging.leafId === leafId
      if (isSameLeaf && tabCount <= 1) {
        end()
        return
      }

      const rect = (event.currentTarget as HTMLElement).getBoundingClientRect()
      const zone = detectPaneZone(rect, event.clientX, event.clientY, !isSameLeaf)
      if (zone) {
        useLayout.getState().splitPane(project, dragging.tab, leafId, zone)
      }
      end()
    },
  }
}
