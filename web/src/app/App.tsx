import { useCallback, useEffect, useState } from 'react'
import { AuthGate } from '../features/auth/AuthGate'
import { CalendarPage } from '../features/calendar/CalendarPage'
import { ReminderCenter } from '../features/calendar/ReminderCenter'
import { ChatView } from '../features/chat/ChatView'
import { useChatStore } from '../features/chat/store'
import { GameZone } from '../features/games/GameZone'
import { useRoute } from '../features/games/route'
import { RightPanel } from '../features/panels/RightPanel'
import { usePanelStore } from '../features/panels/store'
import { createArtifactTab, createBrowserTab, createDiffTab, createEmulatorTab } from '../features/panels/tabs'
import { ProjectSection } from '../features/projects/ProjectSection'
import { SchedulePanel } from '../features/schedules/SchedulePanel'
import { useSchedules } from '../features/schedules/useSchedules'
import { SessionList } from '../features/sessions/SessionList'
import { useSessions } from '../features/sessions/useSessions'
import { CliStatusButton } from '../features/status/CliStatus'
import { UsageBadge } from '../features/usage/UsageBadge'
import { useAccountUsage } from '../features/usage/useAccountUsage'
import { ConfirmHost } from '../shared/ui/ConfirmHost'
import { ToastHost } from '../shared/ui/Toast'
import { clearToken, loadToken, requestToken, saveToken } from '../shared/api/token'
import { initServerConnection } from '../shared/platform/server'
import { useNarrowScreen } from '../shared/platform/viewport'
import { ConnectScreen } from './mobile/ConnectScreen'
import { MobileShell } from './mobile/MobileShell'
import './App.css'

/** 주소에 토큰이 없으면 서버에서 받는 동안의 상태. */
type TokenState = { token: string } | { token: null; requesting: boolean }

/** 서버에서 토큰을 다시 받는 간격(서버가 아직 꺼져 있을 때). */
const TOKEN_RETRY_MS = 2_000

export function App() {
  const narrow = useNarrowScreen()
  const [state, setState] = useState<TokenState>(() => {
    const token = loadToken()
    return token ? { token } : { token: null, requesting: true }
  })
  const requesting = state.token === null && state.requesting

  // 이미 열린 탭에 `#token=...` 주소를 붙여 넣으면 새로고침 없이 해시만 바뀐다.
  useEffect(() => {
    const onHashChange = () => {
      const token = loadToken()
      if (token) setState({ token })
    }
    window.addEventListener('hashchange', onHashChange)
    return () => window.removeEventListener('hashchange', onHashChange)
  }, [])

  // 서버가 다시 켜져 토큰이 바뀌었으면 저장한 토큰을 버리고 새로 받는다.
  const renew = useCallback(() => {
    clearToken()
    setState({ token: null, requesting: true })
  }, [])

  // 주소에 토큰 없이 열었거나 Tauri에서 서버 연결 정보를 초기화해야 하면 서버에서 받는다.
  // 서버가 아직 꺼져 있으면 잠시 뒤 다시 묻는다.
  useEffect(() => {
    let cancelled = false
    let timer: number | undefined
    const connect = async () => {
      const connection = await initServerConnection()
      if (cancelled) return
      if (connection.token) {
        saveToken(connection.token)
        setState({ token: connection.token })
        return
      }
      if (!requesting) return
      const ask = () =>
        requestToken().then((token) => {
          if (cancelled) return
          if (token) setState({ token })
          else timer = window.setTimeout(ask, TOKEN_RETRY_MS)
        })
      void ask()
    }
    void connect()
    return () => {
      cancelled = true
      window.clearTimeout(timer)
    }
  }, [requesting])

  if (state.token === null) {
    if (narrow) return <ConnectScreen />
    return (
      <main className="app">
        <h1>Peter</h1>
        <p className="hint">서버에 연결하는 중입니다. 서버가 켜져 있으면 곧 열립니다.</p>
      </main>
    )
  }

  return (
    // 토큰이 바뀌면 이전 연결 상태를 버리고 새로 시작한다.
    <AuthGate
      key={state.token}
      token={state.token}
      onUnauthorized={renew}
      waiting={narrow ? <ConnectScreen /> : undefined}
    >
      <Workspace token={state.token} />
    </AuthGate>
  )
}

function Workspace({ token }: { token: string }) {
  const narrow = useNarrowScreen()
  const sessions = useSessions(token)
  const schedules = useSchedules(token)
  const running = useChatStore((state) => state.running)
  const tabsCount = usePanelStore((state) => state.tabs.length)
  const openTab = usePanelStore((state) => state.openTab)
  const usage = useAccountUsage(token, running)
  const { refresh } = sessions
  const { refresh: refreshSchedules } = schedules
  const [fullRoute, navigate] = useRoute()
  // 대화 목록·더보기는 휴대폰 전용 화면이다. 넓은 화면은 작업 공간으로 보여 준다.
  const route = narrow || (fullRoute.page !== 'sessions' && fullRoute.page !== 'more') ? fullRoute : { page: 'work' as const }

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

  const currentSession = sessions.list.find((session) => session.id === sessions.current) ?? null

  if (narrow) {
    return (
      <MobileShell
        token={token}
        route={route}
        sessions={sessions}
        schedules={schedules}
        usage={usage}
        onOpenScheduledSession={openScheduledSession}
      />
    )
  }

  return (
    <main className="app wide">
      <header className="app-header">
        <div className="brand">
          <span className="brand-mark" aria-hidden="true">
            <img src="/favicon.svg" width="26" height="26" alt="" />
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
              {currentSession?.work_dir && (
                <button
                  type="button"
                  title="이 대화의 작업 폴더에서 커밋하지 않은 변경을 봅니다"
                  onClick={() => openTab(createDiffTab(currentSession.id))}
                >
                  + 변경 사항
                </button>
              )}
            </div>
          )}
          <UsageBadge usages={usage} />
          <CliStatusButton token={token} />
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
              <ProjectSection
                token={token}
                current={sessions.current}
                currentProject={currentSession?.project}
                onOpenSession={sessions.open}
                onOpenArtifact={(artifact) => openTab(createArtifactTab(artifact.id, artifact.title))}
                onChanged={() => void refresh()}
              />
              <SessionList
                list={sessions.list.filter((session) => !session.project)}
                current={sessions.current}
                onOpen={sessions.open}
                onCreate={() => void sessions.create()}
                onCreateInFolder={() => void sessions.createInFolder()}
                onDelete={(id) => void sessions.remove(id)}
              />
              <SchedulePanel
                schedules={schedules}
                onOpenSession={openScheduledSession}
              />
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
      <ConfirmHost />
      <ToastHost />
    </main>
  )
}
