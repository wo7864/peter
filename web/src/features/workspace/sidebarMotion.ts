import { flushSync } from 'react-dom'
import { enter, leave } from '../../shared/ui/motion'
import { playBoxes, readBoxes } from './columnMotion'

/** 사이드바를 접고 펼 때 사이드바와 상단바의 사이드바 색 띠, 본문을 함께 민다. */
const SIDE = '.sidebar:not(.motion-ghost), .titlebar-side:not(.motion-ghost)'

export function withSidebarMotion(change: () => void): void {
  for (const ghost of document.querySelectorAll('.sidebar.motion-ghost, .titlebar-side.motion-ghost')) ghost.remove()
  const columns = document.querySelector<HTMLElement>('.project-view')
  const page = document.querySelector<HTMLElement>('.shell > .page')
  const boxes = columns && readBoxes(columns)
  const left = page?.getBoundingClientRect().left
  const closing = document.querySelectorAll<HTMLElement>(SIDE)
  for (const element of closing) leave(element, { transform: 'translateX(-100%)' }, { pin: true, duration: 'base', ease: 'move' })
  flushSync(change)
  if (closing.length === 0) {
    for (const element of document.querySelectorAll<HTMLElement>(SIDE)) enter(element, { transform: 'translateX(-100%)' }, 'base', 'move')
  }
  if (columns && boxes) playBoxes(columns, boxes)
  if (page && left !== undefined) enter(page, { transform: `translateX(${left - page.getBoundingClientRect().left}px)` }, 'base', 'move')
}
