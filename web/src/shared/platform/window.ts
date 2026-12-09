import { invoke } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { isTauri } from './runtime'

/**
 * 앱 창이 현재 사용자 앞에 보이고 포커스되어 있는지 확인한다.
 * Tauri에서는 트레이 숨김·최소화 상태를 WebView의 `document.hidden`보다 정확하게 판별한다.
 */
export async function isAppFocused(): Promise<boolean> {
  if (!isTauri()) {
    return !document.hidden && document.hasFocus()
  }
  try {
    const win = getCurrentWindow()
    const [visible, minimized, focused] = await Promise.all([
      win.isVisible(),
      win.isMinimized(),
      win.isFocused(),
    ])
    return visible && !minimized && focused
  } catch {
    return !document.hidden && document.hasFocus()
  }
}

/** 트레이에 숨겨져 있거나 뒤에 있는 앱 창을 앞으로 가져온다. */
export async function focusAppWindow(): Promise<void> {
  if (!isTauri()) {
    window.focus()
    return
  }
  try {
    await invoke('show_main_window')
  } catch {
    const win = getCurrentWindow()
    await win.show()
    await win.unminimize()
    await win.setFocus()
  }
}

/** 데스크톱 앱에서 F11로 전체화면(제목 표시줄 없음)을 켜고 끈다. */
export function bindFullscreenKey(): void {
  if (!isTauri()) return
  window.addEventListener('keydown', (event) => {
    if (event.key !== 'F11' || event.repeat) return
    event.preventDefault()
    const win = getCurrentWindow()
    void win.isFullscreen().then((on) => win.setFullscreen(!on))
  })
}
