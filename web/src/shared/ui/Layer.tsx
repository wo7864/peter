import type { ReactNode } from 'react'
import { createPortal } from 'react-dom'

/**
 * 겹쳐 뜨는 것(대화상자·메뉴·토스트)은 모두 이것으로 body 바로 아래에 그린다.
 * 유리 패널(backdrop-filter)·고정 머리줄 같은 쌓임 맥락 안에 갇혀 잘리거나 가려지는 것을 구조로 막는다.
 * 겹치는 순서는 index.css의 `--z-*`만 쓴다.
 */
export function Layer({ children }: { children: ReactNode }) {
  return createPortal(children, document.body)
}
