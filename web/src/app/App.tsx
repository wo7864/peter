import { useCallback, useEffect, useState, type ReactNode } from 'react'
import { PeterPage } from '../features/brief/PeterPage'
import { startAtPeter } from '../features/brief/start'
import { AuthGate } from '../features/auth/AuthGate'
import { BootScreen } from '../features/auth/BootScreen'
import { CalendarPage } from '../features/calendar/CalendarPage'
import { LedgerPage } from '../features/ledger/LedgerPage'
import { JobsPage } from '../features/jobs/JobsPage'
import { TokensPage } from '../features/tokens/TokensPage'
import { ReminderCenter } from '../features/calendar/ReminderCenter'
import { DesktopAlerts } from '../features/brief/DesktopAlerts'
import { GameZone } from '../features/games/GameZone'
import { useRoute } from '../features/games/route'
import { useProjectPolling, useProjects } from '../features/projects/useProjects'
import { useSchedules } from '../features/schedules/useSchedules'
import { useAccountUsage } from '../features/usage/useAccountUsage'
import { useLayout } from '../features/workspace/layout'
import { openLocatedSession, openSession, useSessionLinks } from '../features/workspace/openSession'
import { ProjectView } from '../features/workspace/ProjectView'
import { Sidebar, type SidePage } from '../features/workspace/Sidebar'
import { useSidebar } from '../features/workspace/useSidebar'
import '../features/workspace/workspace.css'
import { ConfirmHost } from '../shared/ui/ConfirmHost'
import { ToastHost } from '../shared/ui/Toast'
import { onUnauthorized, setAuthToken } from '../shared/api/auth'
import { clearToken, loadToken, requestToken, saveToken } from '../shared/api/token'
import { initServerConnection } from '../shared/platform/server'
import { useNarrowScreen } from '../shared/platform/viewport'
import { onOpenPage } from '../shared/platform/widget'
import { MobileShell } from './mobile/MobileShell'
import './App.css'

/** 주소에 토큰이 없으면 서버에서 받는 동안의 상태. */
type TokenState = { token: string } | { token: null; requesting: boolean }

/** 서버에서 토큰을 다시 받는 간격(서버가 아직 꺼져 있을 때). */
const TOKEN_RETRY_MS = 2_000

/** 서버 연결과 인증을 마치면 `children`(없으면 작업 화면)을 그린다. 그동안은 `waiting`을 보인다. */
export function App({ children, waiting = <BootScreen /> }: { children?: ReactNode; waiting?: ReactNode }) {
  const [state, setState] = useState<TokenState>(() => {
    const token = loadToken()
    return token ? { token } : { token: null, requesting: true }
  })
  const requesting = state.token === null && state.requesting
  // 서버 주소를 알기 전(Tauri)에 인증을 확인하면 실패하므로 연결 정보를 받을 때까지 기다린다.
  const [ready, setReady] = useState(false)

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

  // 화면을 연 뒤에 서버가 다시 켜져도(폴링 요청이 401) 토큰을 새로 받는다.
  useEffect(() => {
    onUnauthorized(renew)
    return () => onUnauthorized(null)
  }, [renew])

  // 주소에 토큰 없이 열었거나 Tauri에서 서버 연결 정보를 초기화해야 하면 서버에서 받는다.
  // 서버가 아직 꺼져 있으면 잠시 뒤 다시 묻는다.
  useEffect(() => {
    let cancelled = false
    let timer: number | undefined
    const connect = async () => {
      const connection = await initServerConnection()
      if (cancelled) return
      setReady(true)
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

  if (!ready || state.token === null) return waiting

  // 아래 화면의 API 호출과 소켓이 읽는 토큰. 바뀌면 `key`로 트리를 새로 만든다.
  setAuthToken(state.token)
  return (
    // 토큰이 바뀌면 이전 연결 상태를 버리고 새로 시작한다.
    <AuthGate key={state.token} onUnauthorized={renew} waiting={waiting}>
      {children ?? <Workspace />}
    </AuthGate>
  )
}

function Workspace() {
  // 첫 화면을 정한 뒤에 아래 화면이 주소를 읽는다.
  useState(startAtPeter)
  const narrow = useNarrowScreen()
  useProjectPolling()
  const schedules = useSchedules()
  const busy = useProjects((state) => state.list.some((item) => item.running > 0 || item.coordinator_running))
  const usage = useAccountUsage(busy)
  if (narrow) return <MobileShell schedules={schedules} usage={usage} />
  return <DesktopShell schedules={schedules} usage={usage} />
}

function DesktopShell({ schedules, usage }: { schedules: ReturnType<typeof useSchedules>; usage: ReturnType<typeof useAccountUsage> }) {
  const [route, navigate] = useRoute()
  const current = useLayout((state) => state.project)
  const openProject = useLayout((state) => state.openProject)
  const projects = useProjects((state) => state.list)
  const loaded = useProjects((state) => state.loaded)
  const hidden = useSidebar((state) => state.hidden)
  const toggleSidebar = useSidebar((state) => state.toggle)
  useEffect(() => {
    useSidebar.setState({ mounted: true })
    return () => useSidebar.setState({ mounted: false })
  }, [])
  const page: SidePage = route.page === 'peter' || route.page === 'calendar' || route.page === 'ledger' || route.page === 'jobs' || route.page === 'tokens' || route.page === 'games' ? route.page : 'work'

  useSessionLinks((id) => {
    navigate({ page: 'work' })
    void openSession(id)
  })

  // 위젯에서 누른 것을 이 창에서 연다.
  useEffect(
    () =>
      onOpenPage((target) => {
        if (target.startsWith('session:')) {
          window.location.hash = ''
          void openSession(target.slice('session:'.length))
        } else if (target) {
          window.location.hash = target
        }
      }),
    [],
  )

  // 처음 열었거나 보던 프로젝트가 없어졌으면 기본 프로젝트를 띄운다.
  const fallback = projects.find((item) => item.project.is_default)?.project.id
  const exists = projects.some((item) => item.project.id === current)
  useEffect(() => {
    if (loaded && !exists && fallback) openProject(fallback)
  }, [loaded, exists, fallback, openProject])

  const showSession = (id: string) => {
    navigate({ page: 'work' })
    void openSession(id)
  }

  return (
    <div className="shell" data-sidebar={hidden ? 'hidden' : undefined}>
      <Sidebar
        hidden={hidden}
        onToggle={toggleSidebar}
        current={current}
        page={page}
        onPage={(next) =>
          navigate(
            next === 'games'
              ? { page: 'games', game: null, panels: [], doc: null }
              : next === 'peter'
                ? { page: 'peter', view: 'home' }
                : { page: next },
          )
        }
        schedules={schedules}
        usage={usage}
      />
      {route.page === 'peter' ? (
        <div key="peter" className="page">
          <PeterPage
            view={route.view}
            onView={(view) => navigate({ page: 'peter', view })}
            onOpen={(href) => {
              window.location.hash = href
            }}
            onOpenSession={(session) => {
              openLocatedSession(session)
              navigate({ page: 'work' })
            }}
          />
        </div>
      ) : route.page === 'calendar' ? (
        <div key="calendar" className="page">
          <CalendarPage onOpenSession={showSession} />
        </div>
      ) : route.page === 'ledger' ? (
        <div key="ledger" className="page">
          <LedgerPage />
        </div>
      ) : route.page === 'jobs' ? (
        <div key="jobs" className="page">
          <JobsPage />
        </div>
      ) : route.page === 'tokens' ? (
        <div key="tokens" className="page">
          <TokensPage />
        </div>
      ) : route.page === 'games' ? (
        <div key="games" className="page">
          <GameZone route={route} onNavigate={navigate} schedules={schedules} onOpenSession={showSession} />
        </div>
      ) : (
        <ProjectView />
      )}
      <ReminderCenter />
      <DesktopAlerts />
      <ConfirmHost />
      <ToastHost />
    </div>
  )
}
