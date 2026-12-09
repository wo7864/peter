import type { DragEvent } from 'react'
import { create } from 'zustand'
import { columnKey, useLayout, type Column } from './layout'

/** 끌고 있는 것: 칸 제목(칸 자리 옮기기) 또는 붙은 탭(옆 칸으로 빼기). */
type Dragging = { kind: 'column'; column: Column } | { kind: 'tab'; project: string; tab: string }

type Side = 'before' | 'after'

interface DropState {
  dragging: Dragging | null
  /** 놓으면 들어갈 자리: 이 칸의 앞이나 뒤. */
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

/** 칸 자리를 놓을 곳으로 받는 속성. */
export function columnDropTarget(column: Column) {
  const key = columnKey(column)
  return {
    'data-col-key': key,
    onDragOver: (event: DragEvent) => {
      const { dragging, target } = useColumnDrag.getState()
      if (!dragging) return
      event.preventDefault()
      event.dataTransfer.dropEffect = 'move'
      const side = sideOf(key, event.clientX)
      if (target?.key !== key || target.side !== side) useColumnDrag.setState({ target: { key, side } })
    },
    onDrop: (event: DragEvent) => {
      const { dragging } = useColumnDrag.getState()
      if (!dragging) return
      event.preventDefault()
      const side = sideOf(key, event.clientX)
      const layout = useLayout.getState()
      if (dragging.kind === 'column') {
        layout.place(dragging.column, column, side)
      } else {
        layout.detach(dragging.project, dragging.tab)
        layout.place({ project: dragging.project, tab: dragging.tab }, column, side)
      }
      end()
    },
  }
}
