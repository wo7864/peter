import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { isTauri } from './runtime'

/** 항상 위에 뜨는 위젯 창(`tauri/src/widget.rs`)이 그릴 화면. */
export type WidgetName = 'peter' | 'calendar' | 'voice'

/** 이 창이 위젯이면 그 이름. 앱이 위젯 창을 `?widget=<이름>`으로 연다. */
export function widgetName(): WidgetName | null {
  const name = new URLSearchParams(window.location.search).get('widget')
  return name === 'peter' || name === 'calendar' || name === 'voice' ? name : null
}

export function closeWidget(): void {
  if (isTauri()) void getCurrentWindow().close()
}

/** 창 높이를 내용에 맞춘다. 화면보다 길어지면 안에서 스크롤한다. 돌려주는 함수로 그만 맞춘다. */
export function fitWidget(content: HTMLElement): () => void {
  if (!isTauri()) return () => {}
  content.style.maxHeight = `${window.screen.availHeight}px`
  const observer = new ResizeObserver(() => {
    void invoke('widget_fit', { height: Math.ceil(content.getBoundingClientRect().height) })
  })
  observer.observe(content)
  return () => observer.disconnect()
}

/** 큰 창에서 화면을 연다. `target`은 주소 해시(`#ledger`)나 `session:<id>`, 빈 글이면 창만 앞으로 가져온다. */
export function openInMain(target: string): void {
  if (isTauri()) void invoke('open_page', { target })
}

/** 위젯이 큰 창에 열어 달라고 한 화면을 받는다. */
export function onOpenPage(open: (target: string) => void): () => void {
  if (!isTauri()) return () => {}
  const stop = listen<string>('peter://open-page', (event) => open(event.payload))
  return () => void stop.then((unlisten) => unlisten())
}
