import { useLayoutEffect, useRef, type RefObject } from 'react'
import { enter } from '../../shared/ui/motion'

/** 한 번에 이보다 많이 늘면(다시 연결해 밀린 내용을 받은 때) 움직이지 않는다. */
const MAX_NEW = 3

/** 대화 끝에 새로 붙은 항목만 살짝 올라오게 한다. 지난 기록과 위에 더 불러온 항목은 그대로 보인다. */
export function useItemMotion(scroller: RefObject<HTMLElement | null>, ready: boolean): void {
  const known = useRef(new WeakSet<Element>())
  const started = useRef(false)
  useLayoutEffect(() => {
    const items = [...(scroller.current?.querySelectorAll<HTMLElement>(':scope > .item') ?? [])]
    const last = items.findLastIndex((item) => known.current.has(item))
    const added = items.slice(last + 1)
    if (started.current && added.length <= MAX_NEW) {
      for (const item of added) enter(item, { opacity: 0, transform: 'translateY(6px)' })
    }
    for (const item of items) known.current.add(item)
    started.current = ready
  })
}
