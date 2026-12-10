import { useEffect, useState } from 'react'
import { controlWindow, hasTitleBar, watchWindow } from '../../shared/platform/window'
import { Icon } from '../../shared/ui/icons'
import { useSidebar } from './useSidebar'

/** 데스크톱 앱의 상단바. OS 제목 표시줄 대신 창을 끌고(두 번 누르면 최대화) 최소화·최대화·닫기를 한다. */
export function TitleBar() {
  const [view, setView] = useState({ maximized: false, fullscreen: false })
  const mounted = useSidebar((state) => state.mounted)
  const hidden = useSidebar((state) => state.hidden)
  const toggle = useSidebar((state) => state.toggle)
  const shown = hasTitleBar() && !view.fullscreen

  useEffect(() => (hasTitleBar() ? watchWindow(setView) : undefined), [])
  // 상단바 높이만큼 화면을 줄인다(`workspace.css`의 `--titlebar`).
  useEffect(() => {
    document.documentElement.classList.toggle('has-titlebar', shown)
  }, [shown])

  if (!shown) return null
  const label = hidden ? '사이드바 펼치기' : '사이드바 접기'
  return (
    <header className="titlebar" data-tauri-drag-region>
      {mounted && !hidden && <span className="titlebar-side" aria-hidden="true" />}
      {mounted && (
        <button type="button" className="titlebar-btn" aria-label={label} title={label} onClick={toggle}>
          <Icon name="sidebar" size={18} />
        </button>
      )}
      {mounted && (
        <>
          <button type="button" className="titlebar-btn" aria-label="뒤로" title="뒤로" onClick={() => window.history.back()}>
            <Icon name="back" size={19} />
          </button>
          <button type="button" className="titlebar-btn" aria-label="앞으로" title="앞으로" onClick={() => window.history.forward()}>
            <Icon name="chevron" size={19} />
          </button>
        </>
      )}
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
