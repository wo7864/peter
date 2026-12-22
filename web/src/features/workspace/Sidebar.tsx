import { useState } from 'react'
import type { ProjectSummary } from '../../shared/types/ProjectSummary'
import { Icon, type IconName } from '../../shared/ui/icons'
import { Modal } from '../../shared/ui/Modal'
import { hasTitleBar } from '../../shared/platform/window'
import type { AccountUsage } from '../../shared/types/AccountUsage'
import { NewProjectDialog } from '../projects/ProjectDialogs'
import { ProjectIcon } from '../projects/ProjectIcon'
import { useProjects } from '../projects/useProjects'
import { SchedulePanel } from '../schedules/SchedulePanel'
import type { useSchedules } from '../schedules/useSchedules'
import { hasTrouble } from '../status/model'
import { CLOSED_POLL_MS, useCliStatus } from '../status/useCliStatus'
import { useLayout } from './layout'
import { openSession } from './openSession'
import { useProjectMenu } from './ProjectMenu'
import { SettingsDialog } from './SettingsDialog'

export type SidePage = 'peter' | 'work' | 'calendar' | 'ledger' | 'jobs' | 'tokens' | 'games'

interface Props {
  /** 접으면 사이드바를 통째로 숨기고 펼치기 단추만 남긴다. */
  hidden: boolean
  onToggle: () => void
  /** 화면에 보이는 프로젝트. */
  current: string | null
  page: SidePage
  onPage: (page: SidePage) => void
  schedules: ReturnType<typeof useSchedules>
  usage: AccountUsage[]
}

/** 왼쪽: 맨 위는 Peter(보고), 그 아래는 프로젝트만 보이고, 답을 기다리는 수를 줄 오른쪽에 쓴다. 아래에 캘린더·가계부·게임존·예약. */
export function Sidebar({ hidden, onToggle, current, page, onPage, schedules, usage }: Props) {
  const list = useProjects((state) => state.list)
  const error = useProjects((state) => state.error)
  const openProject = useLayout((state) => state.openProject)
  const [creating, setCreating] = useState(false)
  const [scheduling, setScheduling] = useState(false)
  const [settings, setSettings] = useState(false)
  // 모델에 문제가 있으면 설정 단추에 점을 찍는다.
  const trouble = hasTrouble(useCliStatus(CLOSED_POLL_MS))

  const waiting = list.reduce((sum, item) => sum + waitingOf(item), 0)

  const pick = (project: string) => {
    openProject(project)
    onPage('work')
  }

  const nav: { icon: IconName; label: string; active?: boolean; alert?: boolean; onClick: () => void }[] = [
    { icon: 'calendar', label: '캘린더', active: page === 'calendar', onClick: () => onPage(page === 'calendar' ? 'work' : 'calendar') },
    { icon: 'ledger', label: '가계부', active: page === 'ledger', onClick: () => onPage(page === 'ledger' ? 'work' : 'ledger') },
    { icon: 'jobs', label: '구직', active: page === 'jobs', onClick: () => onPage(page === 'jobs' ? 'work' : 'jobs') },
    { icon: 'tokens', label: '토큰', active: page === 'tokens', onClick: () => onPage(page === 'tokens' ? 'work' : 'tokens') },
    { icon: 'games', label: '게임존', active: page === 'games', onClick: () => onPage(page === 'games' ? 'work' : 'games') },
    { icon: 'clock', label: '예약', onClick: () => setScheduling(true) },
    { icon: 'gear', label: '설정', alert: trouble, onClick: () => setSettings(true) },
  ]

  // 데스크톱 앱은 접기·펼치기 단추가 상단바에 있다.
  const titleBar = hasTitleBar()

  if (hidden) {
    return titleBar ? null : (
      <button type="button" className="side-reopen" aria-label="사이드바 펼치기" title="사이드바 펼치기" onClick={onToggle}>
        <Icon name="sidebar" size={17} />
      </button>
    )
  }

  return (
    <nav className="sidebar" aria-label="프로젝트">
      {!titleBar && (
        <div className="side-head">
          <button type="button" className="side-icon" aria-label="사이드바 접기" title="사이드바 접기" onClick={onToggle}>
            <Icon name="sidebar" size={17} />
          </button>
        </div>
      )}
      <div className="side-peter">
        <button type="button" className="side-project" aria-current={page === 'peter' ? 'page' : undefined} onClick={() => onPage('peter')}>
          <img src="/favicon.svg" width={28} height={28} alt="" />
          <span className="side-project-name">Peter</span>
          {waiting > 0 && (
            <span className="side-count" aria-label={`답을 기다리는 알림 ${waiting}개`}>
              {waiting}
            </span>
          )}
        </button>
      </div>
      <button type="button" className="side-new" onClick={() => setCreating(true)}>
        <span className="side-new-icon">
          <Icon name="plus" size={20} />
        </span>
        <span>새 프로젝트</span>
      </button>
      {error && <p className="hint error side-error">{error}</p>}
      <ul className="side-projects">
        {list.map((summary) => (
          <ProjectRow key={summary.project.id} summary={summary} open={page === 'work' && current === summary.project.id} onPick={pick} />
        ))}
      </ul>
      <div className="side-nav">
        {nav.map((item) => (
          <button
            key={item.label}
            type="button"
            className="side-nav-item"
            aria-current={item.active ? 'page' : undefined}
            onClick={item.onClick}
          >
            <Icon name={item.icon} size={21} />
            <span>{item.label}</span>
            {item.alert && <span className="alert-dot" aria-label="문제 있음" />}
          </button>
        ))}
      </div>
      {creating && (
        <NewProjectDialog
          onClose={() => setCreating(false)}
          onCreated={(project) => {
            setCreating(false)
            pick(project.id)
          }}
        />
      )}
      {settings && <SettingsDialog usage={usage} onClose={() => setSettings(false)} />}
      {scheduling && (
        <Modal title="예약 실행" className="schedule-dialog" onClose={() => setScheduling(false)}>
          <SchedulePanel
            schedules={schedules}
            onOpenSession={(id) => {
              setScheduling(false)
              onPage('work')
              void openSession(id)
            }}
          />
        </Modal>
      )}
    </nav>
  )
}

function waitingOf(summary: ProjectSummary): number {
  return summary.waiting ?? (summary.question ? 1 : 0)
}

function ProjectRow({ summary, open, onPick }: { summary: ProjectSummary; open: boolean; onPick: (id: string) => void }) {
  const menu = useProjectMenu(summary.project, () => onPick(summary.project.id))
  const { name } = summary.project
  const waiting = waitingOf(summary)
  return (
    <li className="side-row" data-open={open} onContextMenu={menu.onContextMenu}>
      <button type="button" className="side-project" title={name} onClick={() => onPick(summary.project.id)}>
        <ProjectIcon project={summary.project} size={28} />
        <span className="side-project-name">{name}</span>
        {waiting > 0 && (
          <span className="side-count" aria-label={`답을 기다리는 알림 ${waiting}개`}>
            {waiting}
          </span>
        )}
      </button>
      <button type="button" className="side-more" aria-label={`${name} 메뉴`} title="메뉴" onClick={menu.onContextMenu}>
        <Icon name="more" size={16} />
      </button>
      {menu.element}
    </li>
  )
}
