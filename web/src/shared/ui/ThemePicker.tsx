import { setDarkMode, useDarkMode } from '../platform/theme'
import { Icon } from './icons'
import './ui.css'

/** 다크 모드 켜고 끄기. */
export function ThemePicker() {
  const dark = useDarkMode()
  return (
    <label className="theme-switch set-row">
      <span className="set-lead"><Icon name="moon" size={16} /></span>
      <span className="set-row-main"><b>다크 모드</b></span>
      <button type="button" role="switch" aria-checked={dark} aria-label="다크 모드" onClick={() => setDarkMode(!dark)}>
        <span aria-hidden="true" />
      </button>
    </label>
  )
}
