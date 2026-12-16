import { useState, type ReactNode } from 'react'
import { getPersistentItem, setPersistentItem } from '../../shared/platform/storage'
import { closeWidget } from '../../shared/platform/widget'
import { Icon, type IconName } from '../../shared/ui/icons'

/** 창을 끌어 옮기는 머리. 오른쪽에 단추와 닫기가 온다. */
export function WidgetHead({ title, children, actions }: { title: ReactNode; children?: ReactNode; actions?: ReactNode }) {
  return (
    <header className="wg-head" data-tauri-drag-region>
      <strong data-tauri-drag-region>{title}</strong>
      {children}
      <span className="wg-space" data-tauri-drag-region />
      {actions}
      <HeadButton icon="close" label="닫기" onClick={closeWidget} />
    </header>
  )
}

export function HeadButton({ icon, label, onClick, pressed }: { icon: IconName; label: string; onClick: () => void; pressed?: boolean }) {
  return (
    <button type="button" className="wg-icon" aria-label={label} title={label} aria-pressed={pressed} onClick={onClick}>
      <Icon name={icon} size={15} />
    </button>
  )
}

/** 이 PC에 남기는 켜고 끄기(접기, 줄 숨기기). */
// eslint-disable-next-line react-refresh/only-export-components
export function useSwitch(key: string, initial: boolean): [boolean, () => void] {
  const [on, setOn] = useState(() => {
    const saved = getPersistentItem(`peter.widget.${key}`)
    return saved === null ? initial : saved === 'true'
  })
  const toggle = () => {
    setPersistentItem(`peter.widget.${key}`, String(!on))
    setOn(!on)
  }
  return [on, toggle]
}
