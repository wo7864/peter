import { useCallback, useEffect, useState } from 'react'
import { AuthGate } from '../features/auth/AuthGate'
import { CalendarPage } from '../features/calendar/CalendarPage'
import { ReminderCenter } from '../features/calendar/ReminderCenter'
import { GameZone } from '../features/games/GameZone'
import { useRoute } from '../features/games/route'
import { useProjectPolling, useProjects } from '../features/projects/useProjects'
import { useSchedules } from '../features/schedules/useSchedules'
import { useAccountUsage } from '../features/usage/useAccountUsage'
import { Columns } from '../features/workspace/Columns'
import { columnNumbers, useLayout, type Column } from '../features/workspace/layout'
import { openSession, useSessionLinks } from '../features/workspace/openSession'
import { Sidebar, type SidePage } from '../features/workspace/Sidebar'
import '../features/workspace/workspace.css'
import { ConfirmHost } from '../shared/ui/ConfirmHost'
import { ToastHost } from '../shared/ui/Toast'
import { setAuthToken } from '../shared/api/auth'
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

  // 아래 화면의 API 호출과 소켓이 읽는 토큰. 바뀌면 `key`로 트리를 새로 만든다.
  setAuthToken(state.token)
  return (
    // 토큰이 바뀌면 이전 연결 상태를 버리고 새로 시작한다.
    <AuthGate
      key={state.token}
      onUnauthorized={renew}
      waiting={narrow ? <ConnectScreen /> : undefined}
    >
      <Workspace />
    </AuthGate>
  )
}

function Workspace() {
  const narrow = useNarrowScreen()
  useProjectPolling()
  const schedules = useSchedules()
  const busy = useProjects((state) => state.list.some((item) => item.running > 0 || item.coordinator_running))
  const usage = useAccountUsage(busy)
  if (narrow) return <MobileShell schedules={schedules} usage={usage} />
  return <DesktopShell schedules={schedules} usage={usage} />
}

/** 사이드바를 아이콘 줄로 접을지 사용자가 정한 값. 없으면 프로젝트 칸이 둘 이상 열려 있을 때 접는다. */
const RAIL_KEY = 'peter.sidebar'

function DesktopShell({ schedules, usage }: { schedules: ReturnType<typeof useSchedules>; usage: ReturnType<typeof useAccountUsage> }) {
  const [route, navigate] = useRoute()
  const groups = useLayout((state) => state.groups)
  const columnCount = useLayout((state) => state.columns.length)
  const hasColumns = columnCount > 0
  const openProject = useLayout((state) => state.openProject)
  const projects = useProjects((state) => state.list)
  const loaded = useProjects((state) => state.loaded)
  const [arranged, setArranged] = useState<{ front: Column[]; back: Column[] }>({ front: [], back: [] })
  const [railChoice, setRailChoice] = useState<boolean | null>(() => {
    const saved = localStorage.getItem(RAIL_KEY)
    return saved === null ? null : saved === 'rail'
  })
  const page: SidePage = route.page === 'calendar' || route.page === 'games' ? route.page : 'work'
  const rail = railChoice ?? columnCount > 1

  useSessionLinks((id) => {
    navigate({ page: 'work' })
    void openSession(id)
  })

  // 처음 열었거나 칸을 모두 닫았으면 기본 프로젝트를 띄운다.
  const fallback = projects.find((item) => item.project.is_default)?.project.id
  useEffect(() => {
    if (loaded && !hasColumns && fallback) openProject(fallback)
  }, [loaded, hasColumns, fallback, openProject])

  const onArranged = useCallback((front: Column[], back: Column[]) => setArranged({ front, back }), [])

  const toggleRail = () => {
    const next = !rail
    setRailChoice(next)
    localStorage.setItem(RAIL_KEY, next ? 'rail' : 'full')
  }

  const showSession = (id: string) => {
    navigate({ page: 'work' })
    void openSession(id)
  }

  return (
    <div className="shell">
      <Sidebar
        rail={rail}
        onToggle={toggleRail}
        numbers={columnNumbers(arranged.front, groups)}
        behind={new Set(arranged.back.map((column) => column.project))}
        page={page}
        onPage={(next) =>
          navigate(next === 'games' ? { page: 'games', game: null, tab: 'overview', doc: null } : { page: next })
        }
        schedules={schedules}
        usage={usage}
      />
      {route.page === 'calendar' ? (
        <div className="page">
          <CalendarPage onOpenSession={showSession} />
        </div>
      ) : route.page === 'games' ? (
        <div className="page">
          <GameZone route={route} onNavigate={navigate} schedules={schedules} onOpenSession={showSession} />
        </div>
      ) : (
        <Columns onArranged={onArranged} />
      )}
      <ReminderCenter />
      <ConfirmHost />
      <ToastHost />
    </div>
  )
}
