import { Component, type ReactNode, type RefObject } from 'react'
import { takeOwnNavigation } from '../../shared/navigation/history'
import { isStandalone } from '../../shared/platform/viewport'
import { enter, leave } from '../../shared/ui/motion'
import type { MobileTab } from './TabBar'

interface Props {
  screen: RefObject<HTMLElement | null>
  /** 지금 화면을 가리키는 값. 바뀌면 화면이 넘어간다. */
  id: string
  tab: MobileTab
  /** 화면 단계. 커지면 들어가기, 작아지면 뒤로 가기다. */
  depth: number
  children: ReactNode
}

/** 휴대폰 화면 자리. 들어가면 오른쪽에서, 뒤로 가면 왼쪽에서 새 화면이 나오고 탭을 바꾸면 흐려지며 바뀐다. */
export class ScreenTransition extends Component<Props> {
  /** 화면이 바뀌기 직전에 옛 화면의 복사본을 남긴다. 밀어서 돌아가는 중이면 손을 뗀 자리에서 이어진다. */
  getSnapshotBeforeUpdate(previous: Props): boolean {
    const element = this.props.screen.current
    if (!element || previous.id === this.props.id) return false
    const own = takeOwnNavigation()
    const swiped = element.style.transform !== ''
    if (!own && !isStandalone()) return false
    if (previous.tab === this.props.tab) {
      const to = swiped ? 'translateX(100%)' : `translateX(${this.props.depth >= previous.depth ? -24 : 24}px)`
      const ghost = leave(element, { opacity: swiped ? 1 : 0, transform: to }, { pin: true, duration: swiped ? 'base' : 'fast', ease: swiped ? 'out' : 'in' })
      if (ghost) ghost.style.zIndex = swiped ? '2' : '-1'
    }
    element.style.transition = ''
    element.style.transform = ''
    return true
  }

  componentDidUpdate(previous: Props, _state: unknown, moved: boolean): void {
    const element = this.props.screen.current
    if (!element || !moved) return
    if (previous.tab !== this.props.tab) enter(element, { opacity: 0 }, 'fast')
    else enter(element, { opacity: 0, transform: `translateX(${this.props.depth >= previous.depth ? 40 : -40}px)` }, 'screen')
  }

  render(): ReactNode {
    return (
      <main className="m-screen" ref={this.props.screen}>
        {this.props.children}
      </main>
    )
  }
}
