import { useRouterRoles } from '../../features/models/useRouterRoles'
import type { RefObject } from 'react'
import { SECTIONS, SectionBody, topUsage } from '../../features/settings/Sections'
import { ThemePicker } from '../../shared/ui/ThemePicker'
import type { MoreSection } from '../../features/games/route'
import { groupOf, tabKindLabel, useLayout, type PaneTab } from '../../features/workspace/layout'
import { TabBody } from '../../features/workspace/TabBody'
import { SchedulePanel } from '../../features/schedules/SchedulePanel'
import type { useSchedules } from '../../features/schedules/useSchedules'
import { OPEN_POLL_MS, useCliStatus } from '../../features/status/useCliStatus'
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

const TITLE: Record<MoreSection, string> = { schedules: '예약 실행', panel: '화면', notify: '알림', connect: '연결', models: '모델', usage: '사용량' }

/** 휴대폰 설정 화면: 예약 실행, 화면·브라우저, 알림, 사용량·연결 상태. */
export function MoreScreen({ section, schedules, usage, scrollRef, panelProject, onOpenPanel, onOpenSession }: Props) {
  const cliStatus = useCliStatus(OPEN_POLL_MS)
  const roles = useRouterRoles()
  const group = useLayout((state) => (panelProject ? groupOf(state.groups, panelProject) : null))
  const tabs = group?.tabs.filter((tab) => tab.kind.type !== 'thread') ?? []

  if (section) {
    return (
      <>
        <TopBar title={TITLE[section]} back={{ label: '설정', onBack: () => goBack('#more') }} />
        <div className={`m-scroll more-section more-${section}`} ref={scrollRef}>
          {section === 'schedules' && <SchedulePanel schedules={schedules} onOpenSession={onOpenSession} />}
          {(section === 'notify' || section === 'connect' || section === 'models' || section === 'usage') && (
            <SectionBody section={section} usage={usage} roles={roles} status={cliStatus} />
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

  const top = topUsage(usage)
  const model = roles.roles?.options.find((option) => option.id === roles.roles?.think)?.label
  const peterRows = SECTIONS.filter((item) => item.id !== 'general').map((item) => ({
    ...item,
    detail: item.id === 'models' ? model : item.id === 'usage' && top ? `${top.percent}%` : undefined,
  }))
  return (
    <>
      <TopBar title="설정" back={{ label: 'Peter', onBack: () => goBack('#peter') }} />
      <div className="m-scroll more-root" ref={scrollRef}>
        <h2 className="set-title">Peter</h2>
        <ul className="set-group m-list">
          {peterRows.map((item) => (
            <MoreRow
              key={item.id}
              icon={item.icon}
              label={item.label}
              sub={item.id === 'connect' || item.id === 'notify' ? item.hint : undefined}
              detail={item.detail}
              warn={item.id === 'usage' && top?.warn}
              onClick={() => pushHash(`#more/${item.id}`)}
            />
          ))}
        </ul>
        <h2 className="set-title">도구</h2>
        <ul className="set-group m-list">
          <MoreRow icon="clock" label="예약 실행" detail={`${schedules.list.length}개`} onClick={() => pushHash('#more/schedules')} />
          <MoreRow icon="screen" label="에뮬레이터 화면" onClick={() => onOpenPanel('emulator')} />
          <MoreRow icon="globe" label="브라우저" onClick={() => onOpenPanel('browser')} />
        </ul>
        <h2 className="set-title">화면</h2>
        <div className="set-group">
          <ThemePicker />
        </div>
        <h2 className="set-title">기기</h2>
        <div className="set-group">
          <div className="set-row">
            <span className="set-dot" data-tone={navigator.onLine ? 'ok' : 'error'} aria-hidden="true" />
            <span className="set-row-main">
              <b>{navigator.onLine ? 'PC 서버' : '오프라인'}</b>
              <small>{getServerUrl() || window.location.host}</small>
            </span>
          </div>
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

function MoreRow({ icon, label, sub, detail, warn, onClick }: { icon: IconName; label: string; sub?: string; detail?: string; warn?: boolean; onClick: () => void }) {
  return (
    <li>
      <button type="button" className="set-row" onClick={onClick}>
        <span className="set-lead">
          <Icon name={icon} size={16} />
        </span>
        <span className="set-row-main">
          <b>{label}</b>
          {sub && <small>{sub}</small>}
        </span>
        {detail && (
          <span className="set-value" data-tone={warn ? 'warn' : undefined}>
            {detail}
          </span>
        )}
        <span className="set-chev">
          <Icon name="chevron" size={16} />
        </span>
      </button>
    </li>
  )
}
