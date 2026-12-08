import { setDarkMode, useDarkMode } from '../platform/theme'
import './ui.css'

/** 다크 모드 켜고 끄기. */
export function ThemePicker() {
  const dark = useDarkMode()
  return (
    <label className="theme-switch">
      <span>다크 모드</span>
      <button type="button" role="switch" aria-checked={dark} aria-label="다크 모드" onClick={() => setDarkMode(!dark)}>
        <span aria-hidden="true" />
      </button>
    </label>
  )
}
