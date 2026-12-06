import { useSyncExternalStore } from 'react'

/**
 * 휴대폰 화면 보정. iOS는 키보드가 올라와도 레이아웃 높이(`100dvh`)를 줄이지 않아
 * 하단 입력창이 키보드에 가려진다. 보이는 영역(`visualViewport`) 높이를 `--app-height`로 알려 주고,
 * 키보드가 열려 있으면 `<html class="keyboard-open">`으로 하단 탭 바를 숨긴다.
 */

/**
 * 좁은 화면(휴대폰) 기준. 가로로 돌린 큰 휴대폰(폭 932px 등)도 포함한다.
 * CSS의 `@media (max-width: 899px), (max-height: 500px) and (pointer: coarse)`와 같다.
 */
export const NARROW_QUERY = '(max-width: 899px), (max-height: 500px) and (pointer: coarse)'

/** 키보드로 보는 높이 차이(주소창·도구 막대 높이보다 크다). */
const KEYBOARD_MIN_PX = 150

export function isNarrowScreen(): boolean {
  return typeof window !== 'undefined' && window.matchMedia?.(NARROW_QUERY).matches === true
}

/** 좁은 화면 여부. 창 크기·회전이 바뀌면 다시 그린다. */
export function useNarrowScreen(): boolean {
  return useSyncExternalStore(subscribeNarrow, isNarrowScreen, () => false)
}

function subscribeNarrow(onChange: () => void): () => void {
  const query = window.matchMedia?.(NARROW_QUERY)
  if (!query) return () => {}
  query.addEventListener('change', onChange)
  return () => query.removeEventListener('change', onChange)
}

/** 홈 화면에 추가해 연 앱(standalone)인지. Safari 탭에서는 브라우저의 뒤로 제스처가 있다. */
export function isStandalone(): boolean {
  if (typeof window === 'undefined') return false
  const nav = navigator as Navigator & { standalone?: boolean }
  return nav.standalone === true || window.matchMedia?.('(display-mode: standalone)').matches === true
}

export function trackVisualViewport(): void {
  if (typeof window === 'undefined' || !window.visualViewport) return
  const viewport = window.visualViewport
  const root = document.documentElement
  const update = () => {
    root.style.setProperty('--app-height', `${Math.round(viewport.height)}px`)
    root.classList.toggle('keyboard-open', window.innerHeight - viewport.height > KEYBOARD_MIN_PX)
    // iOS가 입력창을 보이게 하려고 문서를 밀어 올린 것을 되돌린다(앱 높이를 이미 줄였다).
    if (window.scrollY !== 0) window.scrollTo(0, 0)
  }
  viewport.addEventListener('resize', update)
  update()
}
