import { useEffect, useState } from 'react'
import { AuthGate } from '../features/auth/AuthGate'
import { CalendarPage } from '../features/calendar/CalendarPage'
import { ReminderCenter } from '../features/calendar/ReminderCenter'
import { ChatView } from '../features/chat/ChatView'
import { useChatStore } from '../features/chat/store'
import { GameZone } from '../features/games/GameZone'
import { useRoute } from '../features/games/route'
import { RightPanel } from '../features/panels/RightPanel'
import { usePanelStore } from '../features/panels/store'
import { createBrowserTab, createEmulatorTab } from '../features/panels/tabs'
import { SchedulePanel } from '../features/schedules/SchedulePanel'
import { useSchedules } from '../features/schedules/useSchedules'
import { SessionList } from '../features/sessions/SessionList'
import { useSessions } from '../features/sessions/useSessions'
import { UsageBadge } from '../features/usage/UsageBadge'
import { useAccountUsage } from '../features/usage/useAccountUsage'
import { loadToken } from '../shared/api/token'
import './App.css'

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
        <h1>Peter</h1>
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
  const tabsCount = usePanelStore((state) => state.tabs.length)
  const openTab = usePanelStore((state) => state.openTab)
  const usage = useAccountUsage(token, running)
  const { refresh } = sessions
  const { refresh: refreshSchedules } = schedules
  const [route, navigate] = useRoute()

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
          <h1>Peter</h1>
          <nav className="page-nav" aria-label="페이지">
            <button
              type="button"
              aria-current={route.page === 'work' ? 'page' : undefined}
              onClick={() => navigate({ page: 'work' })}
            >
              작업 공간
            </button>
            <button
              type="button"
              aria-current={route.page === 'games' ? 'page' : undefined}
              onClick={() => navigate({ page: 'games', game: null, tab: 'overview', doc: null })}
            >
              게임존
            </button>
            <button
              type="button"
              aria-current={route.page === 'calendar' ? 'page' : undefined}
              onClick={() => navigate({ page: 'calendar' })}
            >
              캘린더
            </button>
          </nav>
        </div>
        <div className="header-right">
          {route.page === 'work' && (
            <div className="panel-launchers" aria-label="패널 열기">
              <button type="button" onClick={() => openTab(createEmulatorTab())}>
                + 에뮬레이터
              </button>
              <button type="button" onClick={() => openTab(createBrowserTab())}>
                + 브라우저
              </button>
            </div>
          )}
          <UsageBadge usage={usage} />
        </div>
      </header>
      {route.page === 'calendar' ? (
        <CalendarPage
          token={token}
          onOpenSession={(id) => {
            navigate({ page: 'work' })
            openScheduledSession(id)
          }}
        />
      ) : route.page === 'games' ? (
        <GameZone
          token={token}
          route={route}
          onNavigate={navigate}
          schedules={schedules}
          onOpenSession={(id) => {
            navigate({ page: 'work' })
            openScheduledSession(id)
          }}
        />
      ) : (
        <>
          {sessions.error && <p className="hint error">{sessions.error}</p>}
          <div className={tabsCount > 0 ? 'workspace with-panel' : 'workspace'}>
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
            <RightPanel token={token} />
          </div>
        </>
      )}
      <ReminderCenter token={token} />
    </main>
  )
}
