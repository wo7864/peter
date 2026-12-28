import { useEffect, useState } from 'react'
import { controlWindow, hasTitleBar, watchWindow } from '../../shared/platform/window'
import { Icon } from '../../shared/ui/icons'

/** 데스크톱 앱의 창 조절. 따로 줄을 차지하지 않고 화면 맨 위에 떠서, 빈 곳을 끌면 창이 움직인다. */
export function TitleBar() {
  const [view, setView] = useState({ maximized: false, fullscreen: false })
  const shown = hasTitleBar() && !view.fullscreen

  useEffect(() => (hasTitleBar() ? watchWindow(setView) : undefined), [])
  useEffect(() => {
    document.documentElement.classList.toggle('has-titlebar', shown)
  }, [shown])

  if (!shown) return null
  return (
    <header className="titlebar" data-tauri-drag-region>
      <div className="titlebar-drag" data-tauri-drag-region />
      <button type="button" className="titlebar-win" aria-label="최소화" onClick={() => controlWindow('minimize')}>
        <Icon name="minimize" size={15} />
      </button>
      <button type="button" className="titlebar-win" aria-label={view.maximized ? '이전 크기로' : '최대화'} onClick={() => controlWindow('toggleMaximize')}>
        <Icon name={view.maximized ? 'restore' : 'maximize'} size={13} />
      </button>
      <button type="button" className="titlebar-win titlebar-close" aria-label="닫기" onClick={() => controlWindow('close')}>
        <Icon name="close" size={16} />
      </button>
    </header>
  )
}
