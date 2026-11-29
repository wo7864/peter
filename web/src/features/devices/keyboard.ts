import type { DeviceInput } from '../../shared/types/DeviceInput'
import type { Platform } from '../../shared/types/Platform'

/** PC 키 이름(`KeyboardEvent.key`)과 Android 키 이름. 글자 키는 텍스트로 보낸다. */
const ANDROID_KEYS: Record<string, string> = {
  Backspace: 'delete',
  Delete: 'forward_delete',
  Enter: 'enter',
  Tab: 'tab',
  Escape: 'back',
  ArrowUp: 'up',
  ArrowDown: 'down',
  ArrowLeft: 'left',
  ArrowRight: 'right',
}

/** PC 키 이름과 브라우저(CDP) 키 이름. */
const BROWSER_KEYS: Record<string, string> = {
  Backspace: 'backspace',
  Delete: 'delete',
  Enter: 'enter',
  Tab: 'tab',
  Escape: 'escape',
  ArrowUp: 'up',
  ArrowDown: 'down',
  ArrowLeft: 'left',
  ArrowRight: 'right',
  PageUp: 'page_up',
  PageDown: 'page_down',
  Home: 'home',
  End: 'end',
}

export interface Modifiers {
  ctrl: boolean
  alt: boolean
  meta: boolean
  shift: boolean
}

const NO_MODIFIERS: Modifiers = { ctrl: false, alt: false, meta: false, shift: false }

/**
 * 디바이스로 보낼 키 이름. 글자 키는 텍스트로 보내므로 `null`이다.
 * 브라우저는 `ctrl+a`처럼 단축키 조합도 보낸다(붙여넣기는 PC 클립보드를 쓰려고 텍스트로 보낸다).
 */
export function deviceKey(
  key: string,
  platform: Platform = 'android',
  modifiers: Modifiers = NO_MODIFIERS,
): string | null {
  const shortcut = modifiers.ctrl || modifiers.alt || modifiers.meta
  if (platform !== 'browser') return shortcut ? null : (ANDROID_KEYS[key] ?? null)
  const lower = key.toLowerCase()
  const name = BROWSER_KEYS[key] ?? (shortcut && /^[a-z0-9]$/.test(lower) ? lower : null)
  if (!name) return null
  if (shortcut && lower === 'v') return null
  const parts = [
    modifiers.ctrl && 'ctrl',
    modifiers.alt && 'alt',
    modifiers.meta && 'meta',
    modifiers.shift && 'shift',
  ].filter((part): part is string => Boolean(part))
  return [...parts, name].join('+')
}

/** 짧은 시간 안에 친 글자를 모아 보내는 간격. adb 호출 수를 줄인다. */
const TEXT_BATCH_MS = 60

/**
 * 디바이스 입력을 순서대로 보낸다. 앞 요청이 끝나야 다음 요청을 보내고,
 * 연달아 친 글자는 한 번의 `text` 입력으로 묶는다.
 */
export class InputQueue {
  private chain: Promise<void> = Promise.resolve()
  private text = ''
  private timer: ReturnType<typeof setTimeout> | undefined
  private readonly post: (input: DeviceInput) => Promise<unknown>
  private readonly onError: (cause: unknown) => void

  constructor(post: (input: DeviceInput) => Promise<unknown>, onError: (cause: unknown) => void) {
    this.post = post
    this.onError = onError
  }

  typeText(text: string): void {
    if (!text) return
    this.text += text
    if (this.timer === undefined) {
      this.timer = setTimeout(() => this.flush(), TEXT_BATCH_MS)
    }
  }

  /** 키 입력 등은 모아 둔 글자를 먼저 보낸 뒤에 보낸다. */
  send(input: DeviceInput): void {
    this.flush()
    this.enqueue(input)
  }

  dispose(): void {
    clearTimeout(this.timer)
  }

  private flush(): void {
    clearTimeout(this.timer)
    this.timer = undefined
    if (!this.text) return
    const text = this.text
    this.text = ''
    this.enqueue({ type: 'text', text })
  }

  private enqueue(input: DeviceInput): void {
    this.chain = this.chain.then(() => this.post(input).then(() => undefined, this.onError))
  }
}
