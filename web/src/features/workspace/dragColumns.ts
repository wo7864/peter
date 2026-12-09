import type { DragEvent } from 'react'
import { create } from 'zustand'
import { columnKey, useLayout, type Column } from './layout'

/** 끌고 있는 것: 칸 제목(칸 자리 옮기기) 또는 붙은 탭(옆 칸으로 빼기). */
type Dragging = { kind: 'column'; column: Column } | { kind: 'tab'; project: string; tab: string }

type Side = 'before' | 'after' | 'below'

interface DropState {
  dragging: Dragging | null
  /** 놓으면 들어갈 자리: 이 칸의 앞이나 뒤, 또는 `key` 칸 아래(위아래로 나누기). */
  target: { key: string; side: Side } | null
}

export const useColumnDrag = create<DropState>()(() => ({ dragging: null, target: null }))

function start(event: DragEvent, dragging: Dragging) {
  event.stopPropagation()
  event.dataTransfer.effectAllowed = 'move'
  event.dataTransfer.setData('text/plain', '')
  useColumnDrag.setState({ dragging, target: null })
}

function end() {
  useColumnDrag.setState({ dragging: null, target: null })
}

/** 칸 제목을 끌 수 있게 하는 속성. */
export function columnDragSource(column: Column) {
  return {
    draggable: true,
    onDragStart: (event: DragEvent) => start(event, { kind: 'column', column }),
    onDragEnd: end,
  }
}

/** 붙은 탭을 끌어 옆 칸으로 뺄 수 있게 하는 속성. */
export function tabDragSource(project: string, tab: string) {
  return {
    draggable: true,
    onDragStart: (event: DragEvent) => start(event, { kind: 'tab', project, tab }),
    onDragEnd: end,
  }
}

/** 칸(프로젝트 대화와 붙은 탭은 한 칸으로 친다)의 왼쪽 절반이면 앞, 오른쪽 절반이면 뒤. */
function sideOf(key: string, x: number): Side {
  const rects = [...document.querySelectorAll<HTMLElement>('[data-col-key]')]
    .filter((element) => element.dataset.colKey === key)
    .map((element) => element.getBoundingClientRect())
  const left = Math.min(...rects.map((rect) => rect.left))
  const right = Math.max(...rects.map((rect) => rect.right))
  return x < (left + right) / 2 ? 'before' : 'after'
}

/** 꺼낸 탭(또는 끌고 있는 탭)만 다른 칸 아래에 붙일 수 있다. */
function stackable(dragging: Dragging): boolean {
  return dragging.kind === 'tab' || dragging.column.tab !== undefined
}

/** 칸 아래쪽 1/3에 놓으면 그 칸 아래에 붙이고, 아니면 왼쪽·오른쪽 절반으로 앞뒤를 정한다. */
function dropAt(event: DragEvent, key: string, host: string, dragging: Dragging): { key: string; side: Side } {
  const rect = (event.currentTarget as HTMLElement).getBoundingClientRect()
  if (stackable(dragging) && event.clientY > rect.bottom - rect.height / 3) return { key: host, side: 'below' }
  return { key, side: sideOf(key, event.clientX) }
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
      if (target?.key !== next.key || target.side !== next.side) useColumnDrag.setState({ target: next })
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
