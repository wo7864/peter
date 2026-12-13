import { useLayoutEffect, useRef } from 'react'

/**
 * 화면 움직임의 공통 도구. 시간과 곡선은 `motion.css`의 토큰과 같고, 닫기용 두 값만 더 짧다.
 * 나타날 때는 CSS 애니메이션을 쓰고, 사라질 때는 React가 요소를 지우기 직전에 만든 복사본이 대신 사라진다.
 * 그래서 닫는 쪽 코드(초점·Esc·상태)는 기다리지 않고 바로 끝난다.
 */
const DURATION = { menuClose: 100, fast: 140, sheetClose: 180, base: 200, screen: 280 }
const EASE = {
  out: 'cubic-bezier(0.2, 0.8, 0.2, 1)',
  in: 'cubic-bezier(0.4, 0, 1, 1)',
  move: 'cubic-bezier(0.3, 0.7, 0.1, 1)',
}
/** 움직임을 줄인 기기에서 쓰는 흐려짐 시간(ms). */
const REDUCED_MS = 80

const reduced = window.matchMedia('(prefers-reduced-motion: reduce)')

/** 스크립트로 스크롤할 때의 방식. 움직임을 줄인 기기에서는 바로 옮긴다. */
export function scrollBehavior(): ScrollBehavior {
  return reduced.matches ? 'auto' : 'smooth'
}

/** 요소를 `from`에서 원래 모습으로 움직인다. 움직임을 줄인 기기에서는 투명도만 짧게 바꾼다. */
export function enter(
  element: HTMLElement,
  from: { opacity?: number; transform?: string },
  duration: keyof typeof DURATION = 'base',
  ease: keyof typeof EASE = 'out',
): Animation | null {
  if (reduced.matches) {
    return from.opacity === undefined ? null : element.animate([{ opacity: from.opacity }, {}], { duration: REDUCED_MS })
  }
  return element.animate([{ ...from }, {}], { duration: DURATION[duration], easing: EASE[ease] })
}

/** `from`(px) 아래쪽만 흐리게 시작해 나타나게 한다. 위쪽은 그대로 보인다. */
export function revealBelow(element: HTMLElement, from: number): void {
  element.style.maskImage = `linear-gradient(#000 ${from}px, rgb(0 0 0 / var(--reveal)) ${from}px)`
  const animation = element.animate([{ '--reveal': 0 }, { '--reveal': 1 }] as Keyframe[], { duration: reduced.matches ? REDUCED_MS : DURATION.fast, easing: EASE.out })
  animation.onfinish = animation.oncancel = () => {
    element.style.maskImage = ''
  }
}

interface LeaveOptions {
  duration?: keyof typeof DURATION
  ease?: keyof typeof EASE
  /** 안쪽의 이 요소를 따로 움직인다(배경은 흐려지고 시트는 내려가는 식). */
  part?: { selector: string; to: { opacity?: number; transform?: string } }
  /** 지금 자리에 고정한다. 흐름 안에 있던 요소가 다른 요소를 밀지 않게 한다. */
  pin?: boolean
  /** 안에서 돌던 애니메이션을 이어서 돌린다. */
  keepRunning?: boolean
}

/** 요소의 복사본을 그 자리에 두고 `to`로 사라지게 한다. 요소 자체는 부른 쪽이 바로 지워도 된다. */
export function leave(element: HTMLElement, to: { opacity?: number; transform?: string }, options: LeaveOptions = {}): HTMLElement | null {
  if (document.hidden || !element.isConnected) return null
  const ghost = element.cloneNode(true) as HTMLElement
  keepLooks(element, ghost)
  if (options.pin) {
    // 움직이던 중이면 그만큼을 뺀 제자리에 둔다. 움직인 거리는 복사본의 `transform`에 그대로 있다.
    const moved = new DOMMatrix(getComputedStyle(element).transform)
    const rect = element.getBoundingClientRect()
    const { width, height } = rect
    const left = rect.left - moved.e
    const top = rect.top - moved.f
    Object.assign(ghost.style, { position: 'fixed', inset: 'auto', left: `${left}px`, top: `${top}px`, width: `${width}px`, height: `${height}px`, margin: '0' })
  }
  const scrolled = [element, ...element.querySelectorAll<HTMLElement>('*')].map((node) => node.scrollTop)
  const running = options.keepRunning ? element.getAnimations({ subtree: true }).map((animation) => animation.currentTime) : null
  const { opacity, transform } = getComputedStyle(element)
  const part = options.part && element.querySelector<HTMLElement>(options.part.selector)
  const partFrom = part ? getComputedStyle(part) : null
  const partStart = partFrom && { opacity: partFrom.opacity, transform: partFrom.transform }

  markGhost(ghost, running !== null)
  element.after(ghost)
  ;[ghost, ...ghost.querySelectorAll<HTMLElement>('*')].forEach((node, index) => {
    if (scrolled[index]) node.scrollTop = scrolled[index]
  })
  running?.forEach((time, index) => {
    const animation = ghost.getAnimations({ subtree: true })[index]
    if (animation) animation.currentTime = time
  })
  const target = options.part && ghost.querySelector<HTMLElement>(options.part.selector)
  if (target && options.part && partStart) fadeTo(target, partStart, options.part.to, options)
  dismiss(ghost, { opacity, transform }, to, options)
  return ghost
}

/** 복사본이 원래와 같아 보이게 입력값을 옮기고, 다시 불러오는 요소는 빈 상자로 바꾼다. */
function keepLooks(element: HTMLElement, ghost: HTMLElement): void {
  const fields = element.querySelectorAll<HTMLTextAreaElement | HTMLSelectElement>('textarea, select')
  ghost.querySelectorAll<HTMLTextAreaElement | HTMLSelectElement>('textarea, select').forEach((field, index) => {
    field.value = fields[index].value
  })
  for (const frame of ghost.querySelectorAll<HTMLElement>('iframe, video')) {
    const box = document.createElement('div')
    box.className = frame.className
    box.style.cssText = frame.style.cssText
    frame.replaceWith(box)
  }
}

/** 누를 수도 읽을 수도 없는 복사본으로 표시한다. */
export function markGhost(ghost: HTMLElement, running = false): void {
  ghost.classList.add('motion-ghost')
  if (running) ghost.dataset.running = 'true'
  ghost.inert = true
  ghost.setAttribute('aria-hidden', 'true')
  for (const node of [ghost, ...ghost.querySelectorAll<HTMLElement>('[id], [data-col-key], [data-back-key], [data-leaf-key]')]) {
    for (const name of ['id', 'data-col-key', 'data-back-key', 'data-leaf-key']) node.removeAttribute(name)
  }
}

function fadeTo(
  element: HTMLElement,
  from: { opacity: string; transform: string },
  to: { opacity?: number; transform?: string },
  { duration = 'fast', ease = 'in' }: LeaveOptions,
): Animation {
  if (reduced.matches) return element.animate([{ opacity: from.opacity }, { opacity: 0 }], { duration: REDUCED_MS, fill: 'forwards' })
  return element.animate([from, { ...from, ...to }], { duration: DURATION[duration], easing: EASE[ease], fill: 'forwards' })
}

/** 움직인 뒤 지운다. 화면이 가려져 애니메이션이 멈춰도 남지 않게 시간으로도 지운다. */
export function dismiss(
  ghost: HTMLElement,
  from: { opacity: string; transform: string },
  to: { opacity?: number; transform?: string },
  options: LeaveOptions = {},
): void {
  const remove = () => ghost.remove()
  fadeTo(ghost, from, to, options).onfinish = remove
  window.setTimeout(remove, DURATION.screen * 2)
}

const FADE = { opacity: 0 }

/** 사라지는 모습. 나타나는 모습은 `motion.css`에 있다. */
const LEAVE = {
  menu: (element: HTMLElement) => leave(element, { opacity: 0, transform: 'scale(0.98)' }, { duration: 'menuClose' }),
  fade: (element: HTMLElement) => leave(element, FADE),
  toast: (element: HTMLElement) => leave(element, { opacity: 0, transform: 'translateY(-8px)' }, { pin: true }),
  drawer: (element: HTMLElement) => leave(element, { opacity: 0, transform: 'translateX(24px)' }),
  boot: (element: HTMLElement) => leave(element, FADE, { pin: true, keepRunning: true }),
  sheet: (element: HTMLElement) =>
    leave(element, FADE, { duration: 'sheetClose', part: { selector: '.m-sheet', to: { transform: 'translateY(100%)' } } }),
  // 휴대폰에서 화면을 다 덮는 대화상자는 시트처럼 내려간다.
  dialog: (element: HTMLElement) => {
    const full = (element.querySelector<HTMLElement>('.modal')?.offsetHeight ?? 0) >= element.offsetHeight
    return leave(element, FADE, {
      duration: full ? 'sheetClose' : 'fast',
      part: { selector: '.modal', to: { transform: full ? 'translateY(100%)' : 'scale(0.985)' } },
    })
  },
}

export type LeaveKind = keyof typeof LEAVE

/** `ref`의 요소가 화면에서 빠질 때 `kind` 모습으로 사라지게 한다. */
export function useLeave(ref: { readonly current: HTMLElement | null }, kind: LeaveKind): void {
  const ghost = useRef<HTMLElement | null>(null)
  useLayoutEffect(() => {
    // 개발 모드(StrictMode)는 효과를 한 번 풀었다 다시 건다. 그때 생긴 복사본은 치운다.
    ghost.current?.remove()
    const element = ref.current
    return () => {
      if (element) ghost.current = LEAVE[kind](element)
    }
  }, [ref, kind])
}
