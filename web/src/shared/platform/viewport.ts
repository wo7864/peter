/**
 * 휴대폰 화면 보정. iOS는 키보드가 올라와도 레이아웃 높이(`100dvh`)를 줄이지 않아
 * 하단 입력창이 키보드에 가려진다. 보이는 영역(`visualViewport`) 높이를 `--app-height`로 알려 주고,
 * 키보드가 열려 있으면 `<html class="keyboard-open">`으로 하단 탭 바를 숨긴다.
 */

/** 좁은 화면(휴대폰 세로) 기준. CSS의 `max-width: 899px`와 같다. */
export const NARROW_QUERY = '(max-width: 899px)'

/** 키보드로 보는 높이 차이(주소창·도구 막대 높이보다 크다). */
const KEYBOARD_MIN_PX = 150

export function isNarrowScreen(): boolean {
  return typeof window !== 'undefined' && window.matchMedia?.(NARROW_QUERY).matches === true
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
