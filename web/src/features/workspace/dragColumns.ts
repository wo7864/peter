import type { DragEvent } from 'react'
import { create } from 'zustand'
import { columnKey, useLayout, type Column, type DropZone } from './layout'

/** 끌고 있는 것: 칸 제목(칸 자리 옮기기) 또는 붙은 패널의 탭(분할/합치기/꺼내기). */
export type Dragging =
  | { kind: 'column'; column: Column }
  | { kind: 'tab'; project: string; tab: string; leafId: string }

export type ColumnDropSide = 'before' | 'after' | 'below'

export type DropTarget =
  | { kind: 'column'; key: string; side: ColumnDropSide }
  | { kind: 'pane'; project: string; leafId: string; zone: DropZone }

interface DropState {
  dragging: Dragging | null
  /** 놓으면 들어갈 자리: 칸 앞/뒤/아래 또는 붙은 패널 내부 분할 영역. */
  target: DropTarget | null
}

export const useColumnDrag = create<DropState>()(() => ({ dragging: null, target: null }))

const PANE_EDGE_RATIO = 0.28

function start(event: DragEvent, dragging: Dragging) {
  event.stopPropagation()
  event.dataTransfer.effectAllowed = 'move'
  event.dataTransfer.setData('text/plain', dragging.kind === 'tab' ? `tab:${dragging.project}/${dragging.tab}` : `col:${columnKey(dragging.column)}`)
  useColumnDrag.setState({ dragging, target: null })
}

function end() {
  useColumnDrag.setState({ dragging: null, target: null })
}

function sameTarget(a: DropTarget | null, b: DropTarget | null): boolean {
  if (a === b) return true
  if (!a || !b || a.kind !== b.kind) return false
  if (a.kind === 'column' && b.kind === 'column') return a.key === b.key && a.side === b.side
  if (a.kind === 'pane' && b.kind === 'pane') return a.project === b.project && a.leafId === b.leafId && a.zone === b.zone
  return false
}

/** 칸 제목을 끌 수 있게 하는 속성. */
export function columnDragSource(column: Column) {
  return {
    draggable: true,
    onDragStart: (event: DragEvent) => start(event, { kind: 'column', column }),
    onDragEnd: end,
  }
}

/** 붙은 패널의 탭을 끌어 분할하거나 옆 칸으로 뺄 수 있게 하는 속성. */
export function tabDragSource(project: string, tab: string, leafId: string) {
  return {
    draggable: true,
    onDragStart: (event: DragEvent) => start(event, { kind: 'tab', project, tab, leafId }),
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

/** 같은 프로젝트의 탭(붙은 탭 또는 꺼낸 탭 칸)만 해당 프로젝트 패널 내부로 분할/병합할 수 있다. */
function paneTabFromDragging(dragging: Dragging, project: string): string | null {
  if (dragging.kind === 'tab' && dragging.project === project) return dragging.tab
  if (dragging.kind === 'column' && dragging.column.project === project && dragging.column.tab !== undefined) {
    return dragging.column.tab
  }
  return null
}

/** 붙은 패널의 각 분할 영역(잎)에 대한 드롭 대상 속성. */
export function paneDropTarget(project: string, leafId: string, tabCount: number) {
  return {
    onDragOver: (event: DragEvent) => {
      const { dragging, target } = useColumnDrag.getState()
      if (!dragging) return
      const tab = paneTabFromDragging(dragging, project)
      // 프로젝트 칸 이동이나 다른 프로젝트 탭은 바깥 columnDropTarget으로 넘긴다.
      if (!tab) return

      event.preventDefault()
      event.stopPropagation()
      event.dataTransfer.dropEffect = 'move'

      const isSameLeaf = dragging.kind === 'tab' && dragging.leafId === leafId
      if (isSameLeaf && tabCount <= 1) {
        if (target !== null) useColumnDrag.setState({ target: null })
        return
      }

      const rect = (event.currentTarget as HTMLElement).getBoundingClientRect()
      const zone = detectPaneZone(rect, event.clientX, event.clientY, !isSameLeaf)
      const next: DropTarget | null = zone ? { kind: 'pane', project, leafId, zone } : null
      if (!sameTarget(target, next)) useColumnDrag.setState({ target: next })
    },
    onDragLeave: (event: DragEvent) => {
      if (event.currentTarget.contains(event.relatedTarget as Node | null)) return
      const { target } = useColumnDrag.getState()
      if (target?.kind === 'pane' && target.project === project && target.leafId === leafId) {
        useColumnDrag.setState({ target: null })
      }
    },
    onDrop: (event: DragEvent) => {
      const { dragging } = useColumnDrag.getState()
      if (!dragging) return
      const tab = paneTabFromDragging(dragging, project)
      if (!tab) return

      event.preventDefault()
      event.stopPropagation()

      const isSameLeaf = dragging.kind === 'tab' && dragging.leafId === leafId
      if (isSameLeaf && tabCount <= 1) {
        end()
        return
      }

      const rect = (event.currentTarget as HTMLElement).getBoundingClientRect()
      const zone = detectPaneZone(rect, event.clientX, event.clientY, !isSameLeaf)
      if (zone) {
        useLayout.getState().splitPane(project, tab, leafId, zone)
      }
      end()
    },
  }
}

/** 칸(프로젝트 대화와 붙은 탭은 한 칸으로 친다)의 왼쪽 절반이면 앞, 오른쪽 절반이면 뒤. */
function sideOf(key: string, x: number): ColumnDropSide {
  const rects = [...document.querySelectorAll<HTMLElement>('[data-col-key]')]
    .filter((element) => element.dataset.colKey === key)
    .map((element) => element.getBoundingClientRect())
  if (rects.length === 0) return 'after'
  const left = Math.min(...rects.map((rect) => rect.left))
  const right = Math.max(...rects.map((rect) => rect.right))
  return x < (left + right) / 2 ? 'before' : 'after'
}

/** 꺼낸 탭(또는 끌고 있는 탭)만 다른 칸 아래에 붙일 수 있다. */
function stackable(dragging: Dragging): boolean {
  return dragging.kind === 'tab' || dragging.column.tab !== undefined
}

/** 칸 아래쪽 1/3에 놓으면 그 칸 아래에 붙이고, 아니면 왼쪽·오른쪽 절반으로 앞뒤를 정한다. */
function dropAt(event: DragEvent, key: string, host: string, dragging: Dragging): { kind: 'column'; key: string; side: ColumnDropSide } {
  const rect = (event.currentTarget as HTMLElement).getBoundingClientRect()
  if (stackable(dragging) && event.clientY > rect.bottom - rect.height / 3) return { kind: 'column', key: host, side: 'below' }
  return { kind: 'column', key, side: sideOf(key, event.clientX) }
}

/**
 * 칸 자리를 놓을 곳으로 받는 속성. `host`는 이 칸 아래에 붙일 때 쓰는 값이다
 * (보통 칸 키, 프로젝트에 붙은 탭 칸이면 `프로젝트#pane`).
 */
export function columnDropTarget(column: Column, host = columnKey(column)) {
  const key = columnKey(column)
  return {
    'data-col-key': key,
    onDragOver: (event: DragEvent) => {
      const { dragging, target } = useColumnDrag.getState()
      if (!dragging) return
      event.preventDefault()
      event.stopPropagation()
      event.dataTransfer.dropEffect = 'move'
      const next = dropAt(event, key, host, dragging)
      if (!sameTarget(target, next)) useColumnDrag.setState({ target: next })
    },
    onDragLeave: (event: DragEvent) => {
      if (event.currentTarget.contains(event.relatedTarget as Node | null)) return
      const { target } = useColumnDrag.getState()
      if (target?.kind === 'column' && (target.key === key || target.key === host)) {
        useColumnDrag.setState({ target: null })
      }
    },
    onDrop: (event: DragEvent) => {
      const { dragging } = useColumnDrag.getState()
      if (!dragging) return
      event.preventDefault()
      event.stopPropagation()
      const at = dropAt(event, key, host, dragging)
      const layout = useLayout.getState()
      const moved = dragging.kind === 'column' ? dragging.column : { project: dragging.project, tab: dragging.tab }
      if (dragging.kind === 'tab') layout.detach(dragging.project, dragging.tab)
      if (at.side === 'below') layout.stack(moved, host)
      else layout.place(moved, column, at.side)
      end()
    },
  }
}
