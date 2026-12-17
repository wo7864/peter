import { useEffect, useRef, useState } from 'react'
import { PETER_TITLE } from '../../features/brief/model'
import { PeterPage } from '../../features/brief/PeterPage'
import { CalendarPage } from '../../features/calendar/CalendarPage'
import { ReminderCenter } from '../../features/calendar/ReminderCenter'
import { parseCalendarHash } from '../../features/calendar/route'
import { ChatView } from '../../features/chat/ChatView'
import { ChatStoreProvider } from '../../features/chat/store'
import { LedgerPage } from '../../features/ledger/LedgerPage'
import { JobsPage } from '../../features/jobs/JobsPage'
import { TokensPage } from '../../features/tokens/TokensPage'
import { GameZone } from '../../features/games/GameZone'
import { routeHash, useRoute, type Route } from '../../features/games/route'
import { createBrowserTab, createDiffTab, createEmulatorTab } from '../../features/panels/tabs'
import { NewProjectDialog } from '../../features/projects/ProjectDialogs'
import { clearCoordinator, projectColor, projectStatus, useProject, useProjects } from '../../features/projects/useProjects'
import type { useSchedules } from '../../features/schedules/useSchedules'
import { useLayout } from '../../features/workspace/layout'
import { findSession, useSessionLinks } from '../../features/workspace/openSession'
import { postJson } from '../../shared/api/http'
import { usePolled } from '../../shared/api/usePolled'
import { goBack, markOwnNavigation, pushHash, switchHash } from '../../shared/navigation/history'
import { isStandalone } from '../../shared/platform/viewport'
import type { AccountUsage } from '../../shared/types/AccountUsage'
import type { ProjectDetailInfo } from '../../shared/types/ProjectDetailInfo'
import type { ProjectSummary } from '../../shared/types/ProjectSummary'
import type { StartThreadRequest } from '../../shared/types/StartThreadRequest'
import { BottomSheet } from '../../shared/ui/BottomSheet'
import { ConfirmHost } from '../../shared/ui/ConfirmHost'
import { EmptyState, SkeletonList } from '../../shared/ui/EmptyState'
import { Icon } from '../../shared/ui/icons'
import { scrollBehavior } from '../../shared/ui/motion'
import { PullToRefresh } from '../../shared/ui/PullToRefresh'
import { ToastHost } from '../../shared/ui/Toast'
import { showToast } from '../../shared/ui/toastStore'
import { IconButton, TopBar } from '../../shared/ui/TopBar'
import { useEdgeSwipeBack } from '../../shared/ui/useEdgeSwipeBack'
import { ConnectionBanner } from './ConnectionBanner'
import { MoreScreen } from './MoreScreen'
import { ScreenTransition } from './ScreenTransition'
import { TabBar, type MobileTab } from './TabBar'
import '../../shared/ui/ui.css'
import './mobile.css'

interface Props {
  schedules: ReturnType<typeof useSchedules>
  usage: AccountUsage[]
}

/** 휴대폰에서 지금 연 대화: 프로젝트의 코디네이터 또는 스레드. */
interface OpenChat {
  project: string
  session: string
  /** 스레드면 제목. 코디네이터면 `null`(프로젝트 이름을 보인다). */
  thread: string | null
}

const CHAT_KEY = 'peter.mobileChat'

function storedChat(): OpenChat | null {
  try {
    const saved = sessionStorage.getItem(CHAT_KEY)
    return saved ? (JSON.parse(saved) as OpenChat) : null
  } catch {
    return null
  }
}

function tabOf(route: Route): MobileTab {
  switch (route.page) {
    case 'peter':
      return 'peter'
    case 'work':
    case 'sessions':
      return 'chat'
    case 'calendar':
    case 'ledger':
    case 'jobs':
    case 'tokens':
    case 'games':
    case 'more':
      return 'more'
  }
}

/** 화면을 가리키는 값과 단계(목록 0, 대화·더보기 안쪽 1, 스레드 2). 화면이 넘어가는 방향을 정한다. */
function screenOf(route: Route, chat: OpenChat | null): { id: string; depth: number } {
  switch (route.page) {
    case 'peter':
      return { id: `peter:${route.view}`, depth: route.view === 'home' ? 0 : 1 }
    case 'sessions':
      return { id: 'sessions', depth: 0 }
    case 'work':
      return { id: `chat:${chat?.session}`, depth: chat?.thread ? 2 : 1 }
    case 'more':
      return { id: `more:${route.section ?? ''}`, depth: route.section ? 1 : 0 }
    default:
      return { id: route.page, depth: 1 }
  }
}

/** 각 탭을 처음 누를 때 여는 화면. 프로젝트 탭은 프로젝트 목록에서 시작한다. */
const TAB_HOME: Record<MobileTab, string> = { peter: '#peter', chat: '#sessions', more: '#more' }

/** 휴대폰(아이폰 PWA) 화면 틀: 프로젝트 목록 → 대화, 하단 탭 바, 가장자리 스와이프 뒤로, 연결 상태. */
export function MobileShell({ schedules, usage }: Props) {
  const [route] = useRoute()
  const screen = useRef<HTMLElement>(null)
  const scroller = useRef<HTMLDivElement>(null)
  const active = tabOf(route)
  const lastHash = useRef<Record<MobileTab, string>>({ ...TAB_HOME })
  const [chat, setChat] = useState<OpenChat | null>(storedChat)
  const projects = useProjects((state) => state.list)
  const waiting = projects.some((item) => (item.waiting ?? 0) > 0 || item.question)
  const working = projects.some((item) => item.running > 0 || item.coordinator_running)

  useEffect(() => {
    lastHash.current[active] = window.location.hash
  }, [active, route])

  const openChat = (next: OpenChat) => {
    if (next.session !== chat?.session) markOwnNavigation()
    setChat(next)
    try {
      sessionStorage.setItem(CHAT_KEY, JSON.stringify(next))
    } catch {
      // 기억하지 못해도 지금은 연다.
    }
    if (route.page !== 'work') pushHash('')
  }

  const openProject = (summary: ProjectSummary) => {
    if (summary.project.coordinator) openChat({ project: summary.project.id, session: summary.project.coordinator, thread: null })
  }

  useSessionLinks((id) => {
    void findSession(id).then((session) => {
      if (!session) return
      openChat({ project: session.project, session: session.id, thread: session.role === 'thread' ? (session.title ?? '스레드') : null })
    })
  })

  // 프로젝트 목록 없이 대화 주소로 들어왔는데 열 대화가 없으면 목록으로 간다.
  useEffect(() => {
    if (route.page === 'work' && !chat) switchHash('#sessions')
  }, [route.page, chat])

  const back =
    route.page === 'work'
      ? () => goBack('#sessions')
      : route.page === 'peter' && route.view !== 'home'
      ? () => goBack('#peter')
      : (route.page === 'more' && route.section) ||
          route.page === 'games' ||
          route.page === 'ledger' ||
          route.page === 'jobs' ||
          route.page === 'tokens' ||
          (route.page === 'calendar' && !parseCalendarHash(window.location.hash).event)
        ? () => goBack('#more')
        : null
  useEdgeSwipeBack(screen, isStandalone() ? back : null)

  const scrollToTop = () => {
    const target = screen.current?.querySelector<HTMLElement>('.m-scroll, .messages')
    target?.scrollTo({ top: 0, behavior: scrollBehavior() })
  }

  const selectTab = (tab: MobileTab) => {
    if (tab !== active) {
      switchHash(lastHash.current[tab])
      return
    }
    // 지금 탭을 다시 누르면 그 탭의 첫 화면으로, 이미 첫 화면이면 맨 위로.
    if (route.page === 'work') switchHash('#sessions')
    else if (route.page === 'peter' && route.view !== 'home') switchHash('#peter')
    else if ((route.page === 'more' && route.section) || route.page === 'calendar' || route.page === 'ledger' || route.page === 'jobs' || route.page === 'tokens' || route.page === 'games') switchHash('#more')
    else scrollToTop()
  }

  /** 기기 화면은 지금 연 프로젝트(없으면 기본 프로젝트)에 붙여 더보기의 화면에서 보인다. */
  const panelProject = chat?.project ?? projects.find((item) => item.project.is_default)?.project.id ?? null
  const openPanel = (kind: 'emulator' | 'browser' | null) => {
    if (kind && panelProject) useLayout.getState().openTab(panelProject, kind === 'emulator' ? createEmulatorTab() : createBrowserTab())
    pushHash('#more/panel')
  }

  const showSession = (id: string) => {
    void findSession(id).then((session) => {
      if (session) openChat({ project: session.project, session: session.id, thread: session.role === 'thread' ? (session.title ?? '스레드') : null })
    })
  }

  return (
    <div className="m-shell" data-tab={active}>
      <ScreenTransition screen={screen} tab={active} {...screenOf(route, chat)}>
        {route.page === 'peter' && (
          <>
            {route.view === 'home' ? (
              <TopBar
                title="Peter"
                large
                actions={
                  <>
                    <IconButton label="지난 보고" onClick={() => pushHash('#peter/reports')}>
                      <Icon name="history" />
                    </IconButton>
                    <IconButton label="알림 설정" onClick={() => pushHash('#peter/settings')}>
                      <Icon name="bell" />
                    </IconButton>
                  </>
                }
              />
            ) : (
              <TopBar title={PETER_TITLE[route.view]} back={{ label: 'Peter', onBack: () => goBack('#peter') }} />
            )}
            <PeterPage view={route.view} mobile onView={(view) => pushHash(routeHash({ page: 'peter', view }))} onOpen={pushHash} onOpenSession={showSession} />
          </>
        )}
        {route.page === 'sessions' && <ProjectHome scrollRef={scroller} onOpen={openProject} />}
        {route.page === 'work' && chat && (
          <ChatStoreProvider sessionId={chat.session}>
            <MobileChat chat={chat} usage={usage} onOpen={openChat} onOpenPanel={openPanel} />
            <ConnectionBanner key={`banner:${chat.session}`} watchChat />
          </ChatStoreProvider>
        )}
        {route.page === 'calendar' && <CalendarPage onOpenSession={showSession} />}
        {route.page === 'ledger' && (
          <>
            <TopBar title="가계부" back={{ label: '더보기', onBack: () => goBack('#more') }} />
            <LedgerPage />
          </>
        )}
        {route.page === 'jobs' && (
          <>
            <TopBar title="구직" back={{ label: '더보기', onBack: () => goBack('#more') }} />
            <JobsPage />
          </>
        )}
        {route.page === 'tokens' && (
          <>
            <TopBar title="토큰" back={{ label: '더보기', onBack: () => goBack('#more') }} />
            <TokensPage />
          </>
        )}
        {route.page === 'games' && (
          <>
            <TopBar title="게임존" back={{ label: '더보기', onBack: () => goBack('#more') }} />
            <div className="m-scroll m-games">
              <GameZone
                route={route}
                onNavigate={(next) => switchHash(routeHash(next))}
                schedules={schedules}
                onOpenSession={showSession}
                onOpenScreen={() => openPanel('emulator')}
              />
            </div>
          </>
        )}
        {route.page === 'more' && (
          <MoreScreen
            section={route.section}
            schedules={schedules}
            usage={usage}
            scrollRef={scroller}
            panelProject={panelProject}
            onOpenPanel={openPanel}
            onOpenSession={showSession}
          />
        )}
        {route.page !== 'work' && <ConnectionBanner watchChat={false} />}
      </ScreenTransition>
      <TabBar active={active} working={working} waiting={waiting} onSelect={selectTab} />
      <ReminderCenter />
      <ConfirmHost />
      <ToastHost />
    </div>
  )
}

/** 프로젝트 탭의 첫 화면: 프로젝트마다 한 줄 상태. 답이 필요한 것이 맨 위에 온다. */
function ProjectHome({ scrollRef, onOpen }: { scrollRef: React.RefObject<HTMLDivElement | null>; onOpen: (summary: ProjectSummary) => void }) {
  const list = useProjects((state) => state.list)
  const loaded = useProjects((state) => state.loaded)
  const refresh = useProjects((state) => state.refresh)
  const [creating, setCreating] = useState(false)

  return (
    <>
      <TopBar
        title="프로젝트"
        large
        actions={
          <IconButton label="새 프로젝트" className="accent" onClick={() => setCreating(true)}>
            <Icon name="plus" />
          </IconButton>
        }
      />
      <PullToRefresh className="m-scroll" onRefresh={refresh} scrollRef={scrollRef}>
        {!loaded && <SkeletonList label="프로젝트를 불러오는 중" />}
        {loaded && list.length === 0 && <EmptyState icon="folder" title="프로젝트가 없습니다" description="새 프로젝트를 만들어 보세요." />}
        <ul className="m-list m-projects-home" aria-label="프로젝트">
          {list.map((summary) => {
            const status = projectStatus(summary)
            return (
              <li key={summary.project.id}>
                <button type="button" className="m-project" onClick={() => onOpen(summary)}>
                  <span className="m-project-line">
                    <span className="swatch" style={{ background: projectColor(summary.project) }} aria-hidden="true" />
                    <span className="m-project-name">{summary.project.name}</span>
                    {status.tone === 'wait' && <span className="badge-wait">답 필요</span>}
                  </span>
                  {status.text && (
                    <span className="m-project-status" data-tone={status.tone}>
                      {status.tone !== 'idle' && <span className="dot" data-tone={status.tone} aria-hidden="true" />}
                      <span>{status.text}</span>
                    </span>
                  )}
                </button>
              </li>
            )
          })}
        </ul>
      </PullToRefresh>
      {creating && (
        <NewProjectDialog
          onClose={() => setCreating(false)}
          onCreated={(project) => {
            setCreating(false)
            if (project.coordinator) onOpen({ project, running: 0, queued: 0, coordinator_running: false, activity: null, question: null, waiting: 0, last_title: null, last_at: null })
          }}
        />
      )}
    </>
  )
}

/** 대화 화면: 위에 프로젝트 상태 줄(진행·기다림), 스레드 시트. */
function MobileChat({
  chat,
  usage,
  onOpen,
  onOpenPanel,
}: {
  chat: OpenChat
  usage: AccountUsage[]
  onOpen: (chat: OpenChat) => void
  onOpenPanel: (kind: 'emulator' | 'browser' | null) => void
}) {
  const summary = useProject(chat.project)
  const panelCount = useLayout((state) => state.groups[chat.project]?.tabs.filter((tab) => tab.kind.type !== 'thread').length ?? 0)
  const [threads, setThreads] = useState(false)
  const status = summary ? projectStatus(summary) : null
  const name = summary?.project.name ?? '프로젝트'
  const coordinator = summary?.project.coordinator ?? null

  // 다른 탭·기기에서 코디네이터 대화를 비웠을 때도 새 코디네이터 세션으로 맞춘다.
  useEffect(() => {
    if (!chat.thread && coordinator && coordinator !== chat.session) {
      onOpen({ project: chat.project, session: coordinator, thread: null })
    }
  }, [chat.thread, chat.project, chat.session, coordinator, onOpen])

  const handleClear = !chat.thread && summary
    ? async () => {
        const updated = await clearCoordinator(summary.project)
        if (updated?.coordinator) onOpen({ project: chat.project, session: updated.coordinator, thread: null })
      }
    : undefined

  return (
    <>
      <ChatView
        key={chat.session}
        sessionId={chat.session}
        project={chat.project}
        placeholder={chat.thread ? '이 스레드에 지시하기' : `${name}에 지시하기`}
        onSessionLost={() => switchHash('#sessions')}
        onClear={handleClear ? () => void handleClear() : undefined}
        strip={
          status && status.tone !== 'idle' ? (
            <button type="button" className="m-status-strip" data-tone={status.tone} onClick={() => setThreads(true)}>
              <span className="dot" data-tone={status.tone} aria-hidden="true" />
              <span className="m-status-text">{status.tone === 'wait' ? `답 기다림 · ${status.text}` : status.text}</span>
              <Icon name="chevron" size={16} />
            </button>
          ) : null
        }
        header={{
          title: chat.thread ?? name,
          model: null,
          usage,
          panelCount,
          backLabel: chat.thread ? name : '프로젝트',
          onBack: () =>
            chat.thread && coordinator ? onOpen({ project: chat.project, session: coordinator, thread: null }) : goBack('#sessions'),
          onThreads: () => setThreads(true),
          onOpenPanel,
          onOpenChanges: chat.thread
            ? () => {
                useLayout.getState().openTab(chat.project, createDiffTab(chat.session, `변경 · ${chat.thread}`))
                pushHash('#more/panel')
              }
            : undefined,
          onClear: handleClear ? () => void handleClear() : undefined,
          onOpenContext: () => {
            useLayout
              .getState()
              .openTab(chat.project, { id: `context-${chat.session}`, title: chat.thread ?? '코디네이터', kind: { type: 'context', session: chat.session } })
            pushHash('#more/panel')
          },
        }}
      />
      {threads && (
        <ThreadSheet
          project={chat.project}
          current={chat.session}
          onClose={() => setThreads(false)}
          onOpen={(next) => {
            setThreads(false)
            onOpen(next)
          }}
        />
      )}
    </>
  )
}

/** 프로젝트의 스레드 목록. 누르면 그 스레드 대화로 간다. */
function ThreadSheet({
  project,
  current,
  onClose,
  onOpen,
}: {
  project: string
  current: string
  onClose: () => void
  onOpen: (chat: OpenChat) => void
}) {
  const { data } = usePolled<ProjectDetailInfo>(`/api/projects/${project}`, { intervalMs: 4_000 })
  const threads = data?.threads ?? []
  const open = threads.filter((thread) => !thread.resolved)
  const done = threads.filter((thread) => thread.resolved)
  const coordinator = data?.project.coordinator ?? null

  const startThread = async () => {
    try {
      const body: StartThreadRequest = {}
      const started = await postJson<{ id: string }>(`/api/projects/${project}/threads`, body)
      if (started) onOpen({ project, session: started.id, thread: '새 스레드' })
      void useProjects.getState().refresh()
    } catch (cause) {
      showToast(`스레드를 만들 수 없습니다: ${String(cause)}`, 'error')
    }
  }

  return (
    <BottomSheet title="스레드" onClose={onClose}>
      <ul className="m-list m-threads">
        {coordinator && coordinator !== current && (
          <li>
            <button type="button" className="m-row" onClick={() => onOpen({ project, session: coordinator, thread: null })}>
              <span className="m-row-main">{data?.project.name ?? '프로젝트'} 대화</span>
              <Icon name="chevron" size={18} />
            </button>
          </li>
        )}
        {data === null && <li className="m-thread-empty">불러오는 중…</li>}
        {[...open, ...done].map((thread) => (
          <li key={thread.id}>
            <button
              type="button"
              className="m-row"
              data-active={thread.id === current}
              data-done={thread.resolved}
              onClick={() => onOpen({ project, session: thread.id, thread: thread.title ?? '스레드' })}
            >
              <span className="dot" data-tone={thread.running ? 'run' : 'idle'} aria-hidden="true" />
              <span className="m-row-main">
                {thread.title ?? '스레드'}
                {(thread.activity || thread.queued || thread.resolved) && (
                  <span className="m-thread-meta">{thread.running ? thread.activity : thread.queued ? '대기' : '끝남'}</span>
                )}
              </span>
              <Icon name="chevron" size={18} />
            </button>
          </li>
        ))}
      </ul>
      <div className="m-thread-actions">
        <button type="button" onClick={() => void startThread()}>
          <Icon name="plus" size={18} /> 새 스레드
        </button>
      </div>
    </BottomSheet>
  )
}
