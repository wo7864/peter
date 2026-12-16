import { RouterRolesView } from '../../features/models/RouterRoles'
import { useRouterRoles } from '../../features/models/useRouterRoles'
import type { RefObject } from 'react'
import { CALENDAR_PREFIX } from '../../features/calendar/route'
import { NotificationSettings } from '../../features/calendar/Sidebar'
import { ThemePicker } from '../../shared/ui/ThemePicker'
import type { MoreSection } from '../../features/games/route'
import { groupOf, tabKindLabel, useLayout, type PaneTab } from '../../features/workspace/layout'
import { TabBody } from '../../features/workspace/TabBody'
import { SchedulePanel } from '../../features/schedules/SchedulePanel'
import type { useSchedules } from '../../features/schedules/useSchedules'
import { CliStatusView } from '../../features/status/CliStatus'
import { OPEN_POLL_MS, useCliStatus } from '../../features/status/useCliStatus'
import { UsageBadge } from '../../features/usage/UsageBadge'
import { goBack, pushHash } from '../../shared/navigation/history'
import { getServerUrl } from '../../shared/platform/server'
import type { AccountUsage } from '../../shared/types/AccountUsage'
import { EmptyState } from '../../shared/ui/EmptyState'
import { Icon, type IconName } from '../../shared/ui/icons'
import { TopBar } from '../../shared/ui/TopBar'

interface Props {
  section: MoreSection | null
  schedules: ReturnType<typeof useSchedules>
  usage: AccountUsage[]
  scrollRef: RefObject<HTMLDivElement | null>
  /** 기기 화면·문서 탭이 붙는 프로젝트(지금 연 프로젝트). */
  panelProject: string | null
  onOpenPanel: (kind: 'emulator' | 'browser' | null) => void
  onOpenSession: (id: string) => void
}

const TITLE: Record<MoreSection, string> = { schedules: '예약 실행', panel: '화면', notify: '알림' }

/** 휴대폰 더보기 탭: 예약 실행, 화면·브라우저, 알림, 사용량·연결 상태. */
export function MoreScreen({ section, schedules, usage, scrollRef, panelProject, onOpenPanel, onOpenSession }: Props) {
  const cliStatus = useCliStatus(OPEN_POLL_MS)
  const roles = useRouterRoles()
  const group = useLayout((state) => (panelProject ? groupOf(state.groups, panelProject) : null))
  const tabs = group?.tabs.filter((tab) => tab.kind.type !== 'thread') ?? []

  if (section) {
    return (
      <>
        <TopBar title={TITLE[section]} back={{ label: '더보기', onBack: () => goBack('#more') }} />
        <div className={`m-scroll more-section more-${section}`} ref={scrollRef}>
          {section === 'schedules' && <SchedulePanel schedules={schedules} onOpenSession={onOpenSession} />}
          {section === 'notify' && (
            <div className="more-notify cal-side">
              <p className="cal-note">일정 알림을 이 기기로 받습니다. PC가 켜져 있어야 알림이 옵니다.</p>
              <NotificationSettings />
            </div>
          )}
          {section === 'panel' &&
            (tabs.length > 0 && panelProject ? (
              <PanelTabs project={panelProject} tabs={tabs} active={group?.active ?? null} />
            ) : (
              <EmptyState
                icon="screen"
                title="열린 화면이 없습니다"
                description="에뮬레이터나 브라우저를 열어 에이전트가 보는 화면을 함께 보세요."
                action={
                  <div className="more-panel-actions">
                    <button type="button" onClick={() => onOpenPanel('emulator')}>
                      에뮬레이터 열기
                    </button>
                    <button type="button" onClick={() => onOpenPanel('browser')}>
                      브라우저 열기
                    </button>
                  </div>
                }
              />
            ))}
        </div>
      </>
    )
  }

  return (
    <>
      <TopBar title="더보기" large />
      <div className="m-scroll more-root" ref={scrollRef}>
        <ul className="m-list more-list">
          <MoreRow icon="calendar" label="캘린더" onClick={() => pushHash(CALENDAR_PREFIX)} />
          <MoreRow icon="ledger" label="가계부" onClick={() => pushHash('#ledger')} />
          <MoreRow icon="jobs" label="구직" onClick={() => pushHash('#jobs')} />
          <MoreRow icon="tokens" label="토큰" onClick={() => pushHash('#tokens')} />
          <MoreRow icon="games" label="게임존" onClick={() => pushHash('#games')} />
          <MoreRow icon="clock" label="예약 실행" detail={`${schedules.list.length}개`} onClick={() => pushHash('#more/schedules')} />
          <MoreRow icon="screen" label="에뮬레이터 화면" onClick={() => onOpenPanel('emulator')} />
          <MoreRow icon="globe" label="브라우저" onClick={() => onOpenPanel('browser')} />
          <MoreRow icon="bell" label="알림" onClick={() => pushHash('#more/notify')} />
        </ul>
        <h2 className="m-section-title">화면</h2>
        <div className="more-card">
          <ThemePicker />
        </div>
        {usage.length > 0 && (
          <>
            <h2 className="m-section-title">계정 사용량</h2>
            <div className="more-card">
              <UsageBadge usages={usage} />
            </div>
          </>
        )}
        {roles.roles !== null && (
          <>
            <h2 className="m-section-title">모델 선택</h2>
            <div className="more-card">
              <RouterRolesView state={roles} />
            </div>
          </>
        )}
        {cliStatus !== null && cliStatus.length > 0 && (
          <>
            <h2 className="m-section-title">모델 상태</h2>
            <div className="more-card">
              <CliStatusView status={cliStatus} />
            </div>
          </>
        )}
        <h2 className="m-section-title">연결</h2>
        <div className="more-card more-connection">
          <span className="more-dot" data-online={navigator.onLine} aria-hidden="true" />
          <span>{navigator.onLine ? 'PC 서버' : '오프라인'}</span>
          <span className="more-host">{getServerUrl() || window.location.host}</span>
        </div>
      </div>
    </>
  )
}

/** 휴대폰의 화면 탭: 위에 탭 줄, 아래에 고른 탭. */
function PanelTabs({ project, tabs, active }: { project: string; tabs: PaneTab[]; active: string | null }) {
  const selectTab = useLayout((state) => state.selectTab)
  const closeTabs = useLayout((state) => state.closeTabs)
  const shown = tabs.find((tab) => tab.id === active) ?? tabs[tabs.length - 1]
  return (
    <div className="m-panel">
      <div className="m-panel-tabs" role="tablist">
        {tabs.map((tab) => (
          <span key={tab.id} className="m-panel-tab" data-active={tab.id === shown.id}>
            <button type="button" role="tab" aria-selected={tab.id === shown.id} onClick={() => selectTab(project, tab.id)}>
              <span className="pane-kind">{tabKindLabel(tab)}</span> {tab.title}
            </button>
            <button type="button" aria-label={`${tab.title} 닫기`} onClick={() => closeTabs(project, tab.id)}>
              <Icon name="close" size={14} />
            </button>
          </span>
        ))}
      </div>
      <div className="m-panel-body">
        <TabBody key={shown.id} tab={shown} project={project} />
      </div>
    </div>
  )
}

function MoreRow({ icon, label, detail, onClick }: { icon: IconName; label: string; detail?: string; onClick: () => void }) {
  return (
    <li>
      <button type="button" className="m-row" onClick={onClick}>
        <span className="m-row-icon">
          <Icon name={icon} size={18} />
        </span>
        <span className="m-row-main">{label}</span>
        {detail && <span className="m-row-detail">{detail}</span>}
        <Icon name="chevron" size={18} />
      </button>
    </li>
  )
}
