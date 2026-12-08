import { useSyncExternalStore } from 'react'
import { getPersistentItem, setPersistentItem } from './storage'

type ThemeChoice = 'system' | 'light' | 'dark'

const KEY = 'peter.theme'
/** 상태 표시줄(PWA) 색. `index.css`의 `--bg`와 맞춘다. */
const BAR_COLOR = { light: '#f7f6f3', dark: '#1b1b1a' }
const darkQuery = window.matchMedia('(prefers-color-scheme: dark)')
const listeners = new Set<() => void>()

function stored(): ThemeChoice {
  const value = getPersistentItem(KEY)
  return value === 'light' || value === 'dark' ? value : 'system'
}

let choice: ThemeChoice = stored()

/** `<html data-theme>`를 고른 값(시스템이면 기기 설정)에 맞춘다. CSS는 이 값만 본다. */
let dark = false

function apply(): void {
  dark = choice === 'dark' || (choice === 'system' && darkQuery.matches)
  document.documentElement.dataset.theme = dark ? 'dark' : 'light'
  for (const meta of document.querySelectorAll<HTMLMetaElement>('meta[name="theme-color"]')) {
    meta.content = dark ? BAR_COLOR.dark : BAR_COLOR.light
  }
  for (const listener of listeners) listener()
}

/** 앱을 그리기 전에 한 번 부른다. 고른 적이 없으면 기기 설정을 따르고, 기기 설정이 바뀌면 바로 따라간다. */
export function initTheme(): void {
  apply()
  darkQuery.addEventListener('change', () => {
    if (choice === 'system') apply()
  })
}

/** 다크 모드를 켜거나 끈다. 한 번 고르면 기기 설정과 상관없이 그대로 둔다. */
export function setDarkMode(on: boolean): void {
  choice = on ? 'dark' : 'light'
  setPersistentItem(KEY, choice)
  apply()
}

/** 지금 다크 모드인지(고른 값, 없으면 기기 설정). */
export function useDarkMode(): boolean {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    () => dark,
  )
}
