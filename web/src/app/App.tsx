import { useEffect, useRef, useState, type CSSProperties, type KeyboardEvent, type PointerEvent } from 'react'
import { AuthGate } from '../features/auth/AuthGate'
import { ChatView } from '../features/chat/ChatView'
import { useChatStore } from '../features/chat/store'
import { DevicePanel } from '../features/devices/DevicePanel'
import { SchedulePanel } from '../features/schedules/SchedulePanel'
import { useSchedules } from '../features/schedules/useSchedules'
import { SessionList } from '../features/sessions/SessionList'
import { useSessions } from '../features/sessions/useSessions'
import { UsageBadge } from '../features/usage/UsageBadge'
import { useAccountUsage } from '../features/usage/useAccountUsage'
import { loadToken } from '../shared/api/token'
import './App.css'

/** 화면 패널 너비(px). 저장된 값은 이 범위로 맞춘다. 실제로는 CSS가 창 너비에 맞춰 한 번 더 줄인다. */
const PANEL = { min: 280, max: 1200, initial: 420, step: 20 }
/** 화면 패널 외 영역(목록, 채팅 최소 너비, 간격)이 차지하는 너비. App.css와 같은 값이다. */
const PANEL_RESERVED = 540
const PANEL_KEY = 'agent.panelWidth'

function loadPanelWidth(): number {
  try {
    const saved = Number(localStorage.getItem(PANEL_KEY))
    if (saved) return clampPanel(saved)
  } catch {
    // 저장소를 못 쓰면 기본값을 쓴다.
  }
  return PANEL.initial
}

function savePanelWidth(width: number) {
  try {
    localStorage.setItem(PANEL_KEY, String(width))
  } catch {
    // 저장하지 못해도 이번 화면에서는 그대로 쓴다.
  }
}

function clampPanel(width: number): number {
  return Math.min(Math.max(Math.round(width), PANEL.min), PANEL.max)
}

export function App() {
  const [token, setToken] = useState(loadToken)

  // 이미 열린 탭에 `#token=...` 주소를 붙여 넣으면 새로고침 없이 해시만 바뀐다.
  useEffect(() => {
    const onHashChange = () => setToken(loadToken())
    window.addEventListener('hashchange', onHashChange)
    return () => window.removeEventListener('hashchange', onHashChange)
  }, [])

  if (!token) {
    return (
      <main className="app">
        <h1>Agent</h1>
        <p className="hint">
          토큰이 없습니다. 서버 콘솔에 출력된 <code>web UI: …/#token=…</code> 주소로 접속하세요.
        </p>
      </main>
    )
  }

  return (
    // 토큰이 바뀌면 이전 연결 상태를 버리고 새로 시작한다.
    <AuthGate key={token} token={token}>
      <Workspace token={token} />
    </AuthGate>
  )
}

function Workspace({ token }: { token: string }) {
  const sessions = useSessions(token)
  const schedules = useSchedules(token)
  const running = useChatStore((state) => state.running)
  const usage = useAccountUsage(token, running)
  const { refresh } = sessions
  const [panelWidth, setPanelWidth] = useState(loadPanelWidth)
  const { refresh: refreshSchedules } = schedules

  // 턴이 시작·끝날 때 목록(제목, 진행 상태)을 다시 읽는다.
  useEffect(() => {
    void refresh()
    void refreshSchedules()
  }, [running, refresh, refreshSchedules])

  /** 예약이 만든 세션은 목록에 아직 없을 수 있어 다시 읽고 연다. */
  const openScheduledSession = (id: string) => {
    void refresh()
    sessions.open(id)
  }

  return (
    <main className="app wide">
      <header className="app-header">
        <div className="brand">
          <span className="brand-mark" aria-hidden="true">
            {/* 탭 링: 에이전트가 화면을 누를 때 뜨는 터치 표시와 같은 모양. */}
            <svg width="26" height="26" viewBox="0 0 32 32">
              <circle cx="16" cy="16" r="8" fill="none" stroke="var(--accent)" strokeWidth="2" />
              <circle cx="16" cy="16" r="3.5" fill="#ffffff" />
            </svg>
          </span>
          <h1>Agent</h1>
        </div>
        <UsageBadge usage={usage} />
      </header>
      {sessions.error && <p className="hint error">{sessions.error}</p>}
      <div className="workspace" style={{ '--panel-width': `${panelWidth}px` } as CSSProperties}>
        <div className="sidebar">
          <SessionList
            list={sessions.list}
            current={sessions.current}
            onOpen={sessions.open}
            onCreate={() => void sessions.create()}
            onDelete={(id) => void sessions.remove(id)}
          />
          <SchedulePanel schedules={schedules} onOpenSession={openScheduledSession} />
        </div>
        {sessions.current ? (
          <ChatView
            key={sessions.current}
            token={token}
            sessionId={sessions.current}
            onSessionLost={() => void sessions.recover()}
          />
        ) : (
          <div />
        )}
        <PanelResizer width={panelWidth} onChange={setPanelWidth} />
        <DevicePanel token={token} />
      </div>
    </main>
  )
}

/** 채팅과 화면 패널 사이의 손잡이. 왼쪽으로 끌면 패널이 넓어진다. 끝나면 너비를 저장한다. */
function PanelResizer({ width, onChange }: { width: number; onChange: (width: number) => void }) {
  const drag = useRef<{ x: number; width: number; limit: number; last: number } | null>(null)

  /** CSS가 창 너비에 맞춰 줄였을 수 있으므로 실제로 그려진 너비와 지금 넓힐 수 있는 한도를 잰다. */
  const measure = (handle: HTMLDivElement) => ({
    width: handle.nextElementSibling?.getBoundingClientRect().width ?? width,
    limit: (handle.parentElement?.clientWidth ?? Infinity) - PANEL_RESERVED,
  })

  const onPointerDown = (event: PointerEvent<HTMLDivElement>) => {
    event.preventDefault()
    event.currentTarget.setPointerCapture(event.pointerId)
    const start = measure(event.currentTarget)
    drag.current = { x: event.clientX, ...start, last: start.width }
  }

  const onPointerMove = (event: PointerEvent<HTMLDivElement>) => {
    const start = drag.current
    if (!start) return
    start.last = clampPanel(Math.min(start.width + start.x - event.clientX, start.limit))
    onChange(start.last)
  }

  const finish = () => {
    if (!drag.current) return
    savePanelWidth(drag.current.last)
    drag.current = null
  }

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    const delta = { ArrowLeft: PANEL.step, ArrowRight: -PANEL.step }[event.key]
    if (!delta) return
    event.preventDefault()
    const { width: shown, limit } = measure(event.currentTarget)
    const next = clampPanel(Math.min(shown + delta, limit))
    onChange(next)
    savePanelWidth(next)
  }

  return (
    <div
      className="panel-resizer"
      role="separator"
      aria-orientation="vertical"
      aria-label="화면 패널 너비"
      aria-valuemin={PANEL.min}
      aria-valuemax={PANEL.max}
      aria-valuenow={width}
      tabIndex={0}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={finish}
      onPointerCancel={finish}
      onKeyDown={onKeyDown}
    />
  )
}
