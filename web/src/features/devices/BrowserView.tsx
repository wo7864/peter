import { useEffect, useRef, useState, type FormEvent } from 'react'
import type { BrowserNavigation } from '../../shared/types/BrowserNavigation'
import type { DeviceInfo } from '../../shared/types/DeviceInfo'
import { isTauri } from '../../shared/platform/runtime'
import { Icon } from '../../shared/ui/icons'
import { EmbeddedBrowser } from './EmbeddedBrowser'
import { ScreenView } from './ScreenView'
import { useBrowser } from './useBrowser'

/** 내장 브라우저 화면. 꺼져 있으면 실행 버튼을, 켜져 있으면 이동 막대와 스크린캐스트를 보여준다. */
export function BrowserView({
  device,
  initialUrl,
}: {
  device: DeviceInfo
  initialUrl?: string
}) {
  const { status, starting, error, start, navigate, resize, focus } = useBrowser()
  const appliedUrl = useRef<string | null>(null)
  const autoStarted = useRef(false)
  const stageRef = useRef<HTMLDivElement>(null)
  const lastSize = useRef<{ width: number; height: number } | null>(null)

  // 탭이 열렸을 때 브라우저가 꺼져 있으면 자동으로 한 번 켠다.
  useEffect(() => {
    if (status && !status.running && !starting && !autoStarted.current) {
      autoStarted.current = true
      start()
    }
  }, [status, starting, start])

  // 에이전트나 사용자가 지정한 초기 URL이 있으면 브라우저가 켜진 뒤 한 번 이동한다.
  useEffect(() => {
    if (!initialUrl || !status?.running || appliedUrl.current === initialUrl) return
    appliedUrl.current = initialUrl
    navigate({ type: 'url', url: initialUrl })
  }, [initialUrl, status?.running, navigate])

  // 헤드리스 스트림 모드일 때만 패널 크기에 맞춰 CDP 뷰포트를 조절한다.
  useEffect(() => {
    if (!status?.running || status.windowed || status.embedded) return
    const element = stageRef.current
    if (!element) return

    let timer: number | undefined
    const sync = () => {
      const rect = element.getBoundingClientRect()
      const width = Math.round(rect.width)
      // 상태 줄(약 24px)을 제외한 실제 프레임 높이를 맞춘다.
      const height = Math.round(Math.max(240, rect.height - 28))
      if (width < 200 || height < 200) return
      const prev = lastSize.current
      if (prev && Math.abs(prev.width - width) < 6 && Math.abs(prev.height - height) < 6) return
      lastSize.current = { width, height }
      resize(width, height)
    }

    sync()
    const observer = new ResizeObserver(() => {
      window.clearTimeout(timer)
      timer = window.setTimeout(sync, 150)
    })
    observer.observe(element)
    return () => {
      window.clearTimeout(timer)
      observer.disconnect()
    }
  }, [status?.running, status?.windowed, status?.embedded, resize])

  if (status === null) {
    return (
      <>
        {error && <p className="hint error">{error}</p>}
        {!error && <p className="hint">브라우저 상태를 확인하는 중…</p>}
      </>
    )
  }
  if (!status.running) {
    return (
      <div className="launcher">
        <p className="hint">
          브라우저가 꺼져 있습니다. 에이전트가 브라우저 도구를 처음 쓸 때 켜지고, 여기서 직접 켤 수도
          있습니다.
        </p>
        {error && <p className="hint error">{error}</p>}
        <button type="button" disabled={starting} onClick={start}>
          {starting ? '실행 중…' : '브라우저 실행'}
        </button>
      </div>
    )
  }
  // 데스크톱 앱에서는 앱 안의 웹뷰를 패널 자리에 그대로 놓는다. 다른 기기에서는 화면을 비춘다.
  if (status.embedded && isTauri()) {
    return (
      <>
        <BrowserBar url={status.url ?? ''} navigate={navigate} />
        {error && <p className="hint error">{error}</p>}
        <EmbeddedBrowser />
      </>
    )
  }
  if (status.windowed) {
    return (
      <>
        <BrowserBar url={status.url ?? ''} navigate={navigate} />
        {error && <p className="hint error">{error}</p>}
        <div className="browser-window-card">
          <div className="browser-window-badge">실제 Chrome 창 실행 중</div>
          {status.title && <h3 className="browser-window-title">{status.title}</h3>}
          {status.url && <p className="browser-window-url">{readable(status.url)}</p>}
          <p className="hint">
            스트림 대신 별도의 실제 Chrome 창이 열려 있습니다. Chrome 창에서 직접 스크롤·클릭·로그인할 수 있고, Peter도 같은 창을 제어합니다.
          </p>
          <div className="browser-window-actions">
            <button type="button" onClick={focus}>
              Chrome 창 앞으로 가져오기
            </button>
          </div>
        </div>
      </>
    )
  }
  return (
    <>
      <BrowserBar url={status.url ?? ''} navigate={navigate} />
      {error && <p className="hint error">{error}</p>}
      <div className="browser-stage" ref={stageRef}>
        <ScreenView device={device} />
      </div>
    </>
  )
}

function BrowserBar({ url, navigate }: { url: string; navigate: (to: BrowserNavigation) => void }) {
  /** 입력 중인 주소. 입력하지 않을 때는 현재 탭 주소를 보여준다. */
  const [draft, setDraft] = useState<string | null>(null)

  const submit = (event: FormEvent) => {
    event.preventDefault()
    const target = (draft ?? url).trim()
    if (target) navigate({ type: 'url', url: target })
    setDraft(null)
  }

  return (
    <form className="browser-bar" onSubmit={submit}>
      <button type="button" className="browser-nav" aria-label="뒤로" title="뒤로" onClick={() => navigate({ type: 'back' })}>
        <Icon name="back" size={16} strokeWidth={2} />
      </button>
      <button type="button" className="browser-nav" aria-label="앞으로" title="앞으로" onClick={() => navigate({ type: 'forward' })}>
        <Icon name="chevron" size={16} strokeWidth={2} />
      </button>
      <button type="button" className="browser-nav" aria-label="새로고침" title="새로고침" onClick={() => navigate({ type: 'reload' })}>
        <Icon name="rotate" size={15} strokeWidth={2} />
      </button>
      <label className="browser-address">
        <Icon name="globe" size={14} strokeWidth={1.8} />
        <input
          aria-label="주소"
          value={draft ?? readable(url)}
          placeholder="주소 입력"
          spellCheck={false}
          onChange={(event) => setDraft(event.target.value)}
          onFocus={(event) => event.target.select()}
          onBlur={() => setDraft(null)}
          onKeyDown={(event) => {
            if (event.key === 'Escape') setDraft(null)
          }}
        />
      </label>
    </form>
  )
}

/** `%ED%95%9C`처럼 인코딩된 주소를 사람이 읽을 수 있게 푼다. 풀 수 없으면 그대로 둔다. */
function readable(url: string): string {
  try {
    return decodeURI(url)
  } catch {
    return url
  }
}
