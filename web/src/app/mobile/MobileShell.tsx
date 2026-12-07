import { useEffect, useRef } from 'react'
import { CalendarPage } from '../../features/calendar/CalendarPage'
import { ReminderCenter } from '../../features/calendar/ReminderCenter'
import { calendarHash, CALENDAR_PREFIX, parseCalendarHash } from '../../features/calendar/route'
import { ChatView } from '../../features/chat/ChatView'
import { GameZone } from '../../features/games/GameZone'
import { routeHash, type Route } from '../../features/games/route'
import { usePanelStore } from '../../features/panels/store'
import { createArtifactTab, createBrowserTab, createDiffTab, createEmulatorTab } from '../../features/panels/tabs'
import { ProjectSection } from '../../features/projects/ProjectSection'
import type { useSchedules } from '../../features/schedules/useSchedules'
import { sessionTitle } from '../../features/sessions/model'
import { SessionScreen } from '../../features/sessions/SessionScreen'
import type { useSessions } from '../../features/sessions/useSessions'
import { goBack, pushHash, switchHash } from '../../shared/navigation/history'
import { isStandalone } from '../../shared/platform/viewport'
import type { AccountUsage } from '../../shared/types/AccountUsage'
import { SkeletonList } from '../../shared/ui/EmptyState'
import { ConfirmHost } from '../../shared/ui/ConfirmHost'
import { ToastHost } from '../../shared/ui/Toast'
import { showToast } from '../../shared/ui/toastStore'
import { TopBar } from '../../shared/ui/TopBar'
import { useEdgeSwipeBack } from '../../shared/ui/useEdgeSwipeBack'
import { ConnectionBanner } from './ConnectionBanner'
import { MoreScreen } from './MoreScreen'
import { TabBar, type MobileTab } from './TabBar'
import '../../shared/ui/ui.css'
import './mobile.css'

interface Props {
  token: string
  route: Route
  sessions: ReturnType<typeof useSessions>
  schedules: ReturnType<typeof useSchedules>
  usage: AccountUsage[]
  /** 예약·일정이 만든 대화를 연다(목록에 아직 없을 수 있어 다시 읽는다). */
  onOpenScheduledSession: (id: string) => void
}

function tabOf(route: Route): MobileTab {
  switch (route.page) {
    case 'work':
    case 'sessions':
      return 'chat'
    case 'calendar':
      return 'calendar'
    case 'games':
      return 'games'
    case 'more':
      return 'more'
  }
}

/** 각 탭을 처음 누를 때 여는 화면. 채팅은 마지막 대화로 바로 들어간다. */
const TAB_HOME: Record<MobileTab, string> = { chat: '', calendar: CALENDAR_PREFIX, games: '#games', more: '#more' }

/** 휴대폰(아이폰 PWA) 화면 틀: 화면 단계 이동, 하단 탭 바, 가장자리 스와이프 뒤로, 연결 상태. */
export function MobileShell({ token, route, sessions, schedules, usage, onOpenScheduledSession }: Props) {
  const tabsCount = usePanelStore((state) => state.tabs.length)
  const openTab = usePanelStore((state) => state.openTab)
  const screen = useRef<HTMLElement>(null)
  const scroller = useRef<HTMLDivElement>(null)
  const active = tabOf(route)
  // 탭마다 마지막으로 본 화면. 다른 탭에 다녀와도 그 자리로 돌아간다.
  const lastHash = useRef<Record<MobileTab, string>>({ ...TAB_HOME })

  useEffect(() => {
    lastHash.current[active] = window.location.hash
  }, [active, route])

  useEffect(() => {
    if (sessions.error) showToast(sessions.error, 'error')
  }, [sessions.error])

  const back =
    route.page === 'work'
      ? () => goBack('#sessions')
      : route.page === 'more' && route.section
        ? () => goBack('#more')
        : null
  useEdgeSwipeBack(screen, isStandalone() ? back : null)

  const scrollToTop = () => {
    const target = screen.current?.querySelector<HTMLElement>('.m-scroll, .messages')
    target?.scrollTo({ top: 0, behavior: 'smooth' })
  }

  const selectTab = (tab: MobileTab) => {
    if (tab !== active) {
      switchHash(lastHash.current[tab])
      return
    }
    // 지금 탭을 다시 누르면 그 탭의 첫 화면으로, 이미 첫 화면이면 맨 위로.
    if (route.page === 'work') switchHash('#sessions')
    else if (route.page === 'more' && route.section) switchHash('#more')
    else if (route.page === 'calendar' && parseCalendarHash(window.location.hash).event) {
      switchHash(calendarHash({ ...parseCalendarHash(window.location.hash), event: null }))
    } else scrollToTop()
  }

  const openSession = (id: string) => {
    sessions.open(id)
    pushHash('')
  }

  const openPanel = (kind: 'emulator' | 'browser' | null) => {
    if (kind) openTab(kind === 'emulator' ? createEmulatorTab() : createBrowserTab())
    pushHash('#more/panel')
  }

  const current = sessions.list.find((session) => session.id === sessions.current) ?? null

  return (
    <div className="m-shell" data-tab={active}>
      <main className="m-screen" ref={screen}>
        {route.page === 'sessions' && (
          <SessionScreen
            header={
              <div className="m-projects">
                <ProjectSection
                  token={token}
                  current={sessions.current}
                  currentProject={current?.project}
                  onOpenSession={openSession}
                  onOpenArtifact={(artifact) => {
                    openTab(createArtifactTab(artifact.id, artifact.title))
                    pushHash('#more/panel')
                  }}
                  onChanged={() => void sessions.refresh()}
                />
              </div>
            }
            list={sessions.list.filter((session) => !session.project)}
            current={sessions.current}
            loaded={sessions.loaded}
            scrollRef={scroller}
            onOpen={openSession}
            onCreate={() => {
              void sessions.create().then(() => pushHash(''))
            }}
            onCreateInFolder={() => {
              void sessions.createInFolder().then((created) => {
                if (created) pushHash('')
              })
            }}
            onDelete={(id) => void sessions.remove(id)}
            onRefresh={sessions.refresh}
          />
        )}
        {route.page === 'work' &&
          (sessions.current ? (
            <ChatView
              key={sessions.current}
              token={token}
              sessionId={sessions.current}
              onSessionLost={() => void sessions.recover()}
              header={{
                title: current ? sessionTitle(current) : '대화',
                model: current?.model ?? null,
                usage,
                panelCount: tabsCount,
                onBack: () => goBack('#sessions'),
                onNewChat: () => void sessions.create(),
                onOpenPanel: openPanel,
                onOpenChanges: current?.work_dir
                  ? () => {
                      openTab(createDiffTab(current.id))
                      pushHash('#more/panel')
                    }
                  : undefined,
              }}
            />
          ) : (
            <>
              <TopBar title="대화" back={{ label: '대화 목록', onBack: () => goBack('#sessions') }} />
              <SkeletonList label="대화를 여는 중" />
            </>
          ))}
        {route.page === 'calendar' && (
          <CalendarPage
            token={token}
            onOpenSession={(id) => {
              onOpenScheduledSession(id)
              pushHash('')
            }}
          />
        )}
        {route.page === 'games' && (
          <>
            <TopBar title="게임존" large />
            <div className="m-scroll m-games">
              <GameZone
                token={token}
                route={route}
                onNavigate={(next) => switchHash(routeHash(next))}
                schedules={schedules}
                onOpenSession={(id) => {
                  onOpenScheduledSession(id)
                  pushHash('')
                }}
                onOpenScreen={() => openPanel('emulator')}
              />
            </div>
          </>
        )}
        {route.page === 'more' && (
          <MoreScreen
            token={token}
            section={route.section}
            schedules={schedules}
            usage={usage}
            scrollRef={scroller}
            onOpenSession={(id) => {
              onOpenScheduledSession(id)
              pushHash('')
            }}
          />
        )}
        <ConnectionBanner key={`banner:${sessions.current ?? ''}`} watchChat={route.page === 'work'} />
      </main>
      <TabBar
        active={active}
        working={sessions.list.some((session) => session.running)}
        onSelect={selectTab}
      />
      <ReminderCenter token={token} />
      <ConfirmHost />
      <ToastHost />
    </div>
  )
}
