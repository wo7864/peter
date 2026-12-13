import { Component, type ReactNode, type RefObject } from 'react'
import { dismiss, enter, markGhost } from '../../shared/ui/motion'
import type { PaneNode } from './layout'

/**
 * 칸이 늘고 줄고 자리를 바꿀 때의 움직임. 바뀌기 전 자리를 재 두었다가 새 자리로 미끄러지게 한다.
 * 크기는 늘이지 않고 자리만 옮겨, 긴 대화의 줄바꿈은 처음 한 번만 다시 계산된다.
 */
interface Box {
  element: HTMLElement
  rect: DOMRect
  /** 대화에서 지금 보이는 항목들과 첫 항목의 위치. 닫힌 칸을 사라지게 할 때 이것만 다시 그린다. */
  seen: { items: Element[]; top: number } | null
}

const moving = new WeakMap<HTMLElement, Animation>()

/** 칸·뒤 칸 카드·분할 영역의 지금 자리. */
export function readBoxes(root: HTMLElement): Map<string, Box> {
  const boxes = new Map<string, Box>()
  for (const element of root.querySelectorAll<HTMLElement>('[data-col-key], [data-back-key], [data-leaf-key]')) {
    const { colKey, backKey, leafKey, attached } = element.dataset
    const key = colKey ? `col:${colKey}${attached ? '#pane' : ''}` : backKey ? `back:${backKey}` : `leaf:${leafKey}`
    boxes.set(key, { element, rect: element.getBoundingClientRect(), seen: colKey ? seenItems(element) : null })
  }
  return boxes
}

function seenItems(column: HTMLElement): Box['seen'] {
  const messages = column.querySelector('.messages')
  if (!messages) return null
  const view = messages.getBoundingClientRect()
  const items = [...messages.children].filter((item) => {
    const rect = item.getBoundingClientRect()
    return rect.bottom > view.top && rect.top < view.bottom
  })
  return { items, top: items.length > 0 ? items[0].getBoundingClientRect().top - view.top : 0 }
}

/** 옮기면 안 되는 칸: 네이티브 웹뷰가 따로 따라다니거나, 안에서 연 대화상자·메뉴의 기준점이 바뀐다. */
function pinned(element: HTMLElement): boolean {
  return element.querySelector('.browser-stage, .modal-backdrop:not(.motion-ghost), .ctx-menu:not(.motion-ghost)') !== null
}

function slide(element: HTMLElement, dx: number, dy: number): void {
  if (Math.abs(dx) < 1 && Math.abs(dy) < 1) return
  const animation = enter(element, { transform: `translate(${dx}px, ${dy}px)` }, 'base', 'move')
  if (animation) moving.set(element, animation)
}

/** `before` 자리에서 지금 자리로 움직인다. 새 칸은 나타나고, 닫힌 칸은 있던 자리에서 흐려진다. */
export function playBoxes(root: HTMLElement, before: Map<string, Box>): void {
  for (const { element } of before.values()) moving.get(element)?.cancel()
  const after = readBoxes(root)
  for (const [key, { element, rect }] of after) {
    if (pinned(element)) continue
    const old = before.get(key)
    if (key.startsWith('leaf:')) {
      // 분할 영역은 칸과 함께 움직이므로 칸이 움직인 만큼을 뺀다.
      const column = element.closest<HTMLElement>('[data-col-key]')
      const parent = [...after].find(([, box]) => box.element === column)
      const parentOld = parent && before.get(parent[0])
      if (!parent || !parentOld) continue
      if (!old) enter(element, { opacity: 0 })
      else slide(element, old.rect.left - rect.left - (parentOld.rect.left - parent[1].rect.left), old.rect.top - rect.top - (parentOld.rect.top - parent[1].rect.top))
    } else if (old) {
      slide(element, old.rect.left - rect.left, old.rect.top - rect.top)
    } else if (before.size > 0) {
      enter(element, { opacity: 0, transform: 'translateX(-16px)' })
    }
  }
  const base = root.getBoundingClientRect()
  for (const [key, box] of before) {
    if (!after.has(key) && !key.startsWith('leaf:') && !box.element.isConnected && !document.hidden) fadeOut(root, box, base)
  }
}

/** React가 뗀 칸을 있던 자리에 잠깐 다시 놓고 흐린다. */
function fadeOut(root: HTMLElement, { element, rect, seen }: Box, base: DOMRect): void {
  for (const frame of element.querySelectorAll('iframe, video, .modal-backdrop, .menu-backdrop, .ctx-menu, .menu')) frame.remove()
  markGhost(element)
  Object.assign(element.style, {
    position: 'absolute',
    boxSizing: 'border-box',
    left: `${rect.left - base.left}px`,
    top: `${rect.top - base.top}px`,
    width: `${rect.width}px`,
    height: `${rect.height}px`,
    margin: '0',
  })
  // 긴 대화를 통째로 다시 배치하면 첫 프레임이 늦어지므로 보이던 항목만 남긴다.
  const messages = element.querySelector<HTMLElement>('.messages')
  if (messages && seen) {
    messages.replaceChildren(...seen.items)
    messages.style.overflow = 'hidden'
    messages.style.paddingTop = '0'
    const first = seen.items[0] as HTMLElement | undefined
    if (first) first.style.marginTop = `${seen.top}px`
  }
  root.append(element)
  dismiss(element, { opacity: '1', transform: 'none' }, { opacity: 0, transform: 'translateX(12px)' })
}

/** 분할 모양(크기는 빼고). 경계선을 끌 때는 값이 그대로라 움직임이 끼어들지 않는다. */
export function paneShape(node: PaneNode | null): unknown {
  if (!node) return null
  return node.type === 'leaf' ? node.id : [node.direction, ...node.children.map(paneShape)]
}

interface Props {
  root: RefObject<HTMLElement | null>
  /** 칸 배치를 나타내는 값. 이 값이 바뀐 그리기에서만 움직인다. */
  structure: string
  children: ReactNode
}

/** 배치가 바뀌기 직전 자리를 재려면 `getSnapshotBeforeUpdate`가 필요해 클래스로 둔다. */
export class ColumnMotion extends Component<Props> {
  getSnapshotBeforeUpdate(previous: Props): Map<string, Box> | null {
    const root = this.props.root.current
    return root && previous.structure !== this.props.structure ? readBoxes(root) : null
  }

  componentDidUpdate(_props: Props, _state: unknown, before: Map<string, Box> | null): void {
    const root = this.props.root.current
    if (root && before) playBoxes(root, before)
  }

  render(): ReactNode {
    return this.props.children
  }
}
