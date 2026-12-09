import { useState } from 'react'
import type { ProjectSummary } from '../../shared/types/ProjectSummary'
import { Icon, type IconName } from '../../shared/ui/icons'
import { Modal } from '../../shared/ui/Modal'
import type { AccountUsage } from '../../shared/types/AccountUsage'
import { createBrowserTab, createEmulatorTab } from '../panels/tabs'
import { NewProjectDialog } from '../projects/ProjectDialogs'
import { ProjectIcon } from '../projects/ProjectIcon'
import { projectStatus, useProjects } from '../projects/useProjects'
import { SchedulePanel } from '../schedules/SchedulePanel'
import type { useSchedules } from '../schedules/useSchedules'
import { hasTrouble } from '../status/model'
import { CLOSED_POLL_MS, useCliStatus } from '../status/useCliStatus'
import { focusedProject, useLayout } from './layout'
import { openSession } from './openSession'
import { useProjectMenu } from './ProjectMenu'
import { SettingsDialog } from './SettingsDialog'

export type SidePage = 'work' | 'calendar' | 'games'

interface Props {
  /** 아이콘 줄로 접었는지(칸이 여럿일 때). */
  rail: boolean
  onToggle: () => void
  /** 프로젝트별 앞 칸 번호(`1`, `1·2`). 없으면 뒤 칸이거나 닫혀 있다. */
  numbers: Map<string, string>
  /** 뒤 칸에 있는 프로젝트. */
  behind: Set<string>
  page: SidePage
  onPage: (page: SidePage) => void
  schedules: ReturnType<typeof useSchedules>
  usage: AccountUsage[]
}

/** 왼쪽: 프로젝트만 보이고, 줄마다 한 줄 상태. 아래에 캘린더·게임존·기기·예약. */
export function Sidebar({ rail, onToggle, numbers, behind, page, onPage, schedules, usage }: Props) {
  const list = useProjects((state) => state.list)
  const error = useProjects((state) => state.error)
  const openProject = useLayout((state) => state.openProject)
  const openTab = useLayout((state) => state.openTab)
  const [creating, setCreating] = useState(false)
  const [scheduling, setScheduling] = useState(false)
  const [settings, setSettings] = useState(false)
  // 모델에 문제가 있으면 설정 단추에 점을 찍는다.
  const trouble = hasTrouble(useCliStatus(CLOSED_POLL_MS))

  const pick = (project: string) => {
    openProject(project)
    onPage('work')
  }

  /** 기기 탭은 가장 최근에 본 프로젝트(없으면 기본 프로젝트) 칸에 붙인다. */
  const openDevice = (kind: 'emulator' | 'browser') => {
    const target = focusedProject(useLayout.getState()) ?? list.find((item) => item.project.is_default)?.project.id
    if (!target) return
    openTab(target, kind === 'emulator' ? createEmulatorTab() : createBrowserTab())
    onPage('work')
  }

  const nav: { icon: IconName; label: string; active?: boolean; alert?: boolean; onClick: () => void }[] = [
    { icon: 'calendar', label: '캘린더', active: page === 'calendar', onClick: () => onPage(page === 'calendar' ? 'work' : 'calendar') },
    { icon: 'games', label: '게임존', active: page === 'games', onClick: () => onPage(page === 'games' ? 'work' : 'games') },
    { icon: 'screen', label: '에뮬레이터', onClick: () => openDevice('emulator') },
    { icon: 'globe', label: '브라우저', onClick: () => openDevice('browser') },
    { icon: 'clock', label: '예약', onClick: () => setScheduling(true) },
    { icon: 'gear', label: '설정', alert: trouble, onClick: () => setSettings(true) },
  ]

  return (
    <nav className="sidebar" data-rail={rail} aria-label="프로젝트">
      <div className="side-head">
        <button type="button" className="brand" onClick={onToggle} title={rail ? '사이드바 펼치기' : '사이드바 접기'} aria-label={rail ? '사이드바 펼치기' : '사이드바 접기'}>
          <img src="/favicon.svg" width="22" height="22" alt="" />
          {!rail && <span>Peter</span>}
        </button>
        {!rail && (
          <button type="button" className="side-icon" aria-label="새 프로젝트" title="새 프로젝트" onClick={() => setCreating(true)}>
            <Icon name="plus" size={16} />
          </button>
        )}
      </div>
      {error && !rail && <p className="hint error side-error">{error}</p>}
      <ul className="side-projects">
        {list.map((summary) => (
          <li key={summary.project.id}>
            {rail ? (
              <RailProject summary={summary} number={numbers.get(summary.project.id)} behind={behind.has(summary.project.id)} onPick={pick} />
            ) : (
              <ProjectRow summary={summary} number={numbers.get(summary.project.id)} behind={behind.has(summary.project.id)} onPick={pick} />
            )}
          </li>
        ))}
        {rail && (
          <li>
            <button type="button" className="rail-btn" aria-label="새 프로젝트" title="새 프로젝트" onClick={() => setCreating(true)}>
              <Icon name="plus" size={16} />
            </button>
          </li>
        )}
      </ul>
      <div className="side-nav">
        {nav.map((item) => (
          <button
            key={item.label}
            type="button"
            className="side-nav-item"
            aria-current={item.active ? 'page' : undefined}
            title={item.label}
            aria-label={rail ? item.label : undefined}
            onClick={item.onClick}
          >
            <Icon name={item.icon} size={17} />
            {!rail && <span>{item.label}</span>}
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

function ProjectRow({ summary, number, behind, onPick }: { summary: ProjectSummary; number?: string; behind: boolean; onPick: (id: string) => void }) {
  const status = projectStatus(summary)
  const menu = useProjectMenu(summary.project, () => onPick(summary.project.id))
  return (
    <>
      <button type="button" className="side-project" data-open={number !== undefined} onClick={() => onPick(summary.project.id)} onContextMenu={menu.onContextMenu}>
      <span className="side-project-line">
        <ProjectIcon project={summary.project} size={20} />
        <span className="side-project-name">{summary.project.name}</span>
        {number && <span className="side-place">{number}</span>}
        {!number && behind && <span className="side-place">뒤</span>}
      </span>
      {status.text && (
        <span className="side-status" data-tone={status.tone}>
          {status.tone !== 'idle' && <span className="dot" data-tone={status.tone} aria-hidden="true" />}
          <span className="side-status-text">{status.tone === 'wait' ? `답 기다림 · ${status.text}` : status.text}</span>
        </span>
      )}
      </button>
      {menu.element}
    </>
  )
}

function RailProject({ summary, number, behind, onPick }: { summary: ProjectSummary; number?: string; behind: boolean; onPick: (id: string) => void }) {
  const status = projectStatus(summary)
  const menu = useProjectMenu(summary.project, () => onPick(summary.project.id))
  return (
    <>
    <button
      type="button"
      className="rail-btn rail-project"
      data-open={number !== undefined}
      aria-label={`${summary.project.name}${status.text ? `, ${status.text}` : ''}`}
      title={summary.project.name}
      onClick={() => onPick(summary.project.id)}
      onContextMenu={menu.onContextMenu}
    >
      <ProjectIcon project={summary.project} size={28} />
      {status.tone !== 'idle' && <span className="dot rail-dot" data-tone={status.tone} aria-hidden="true" />}
      {(number || behind) && <span className="rail-place">{number ?? '뒤'}</span>}
    </button>
    {menu.element}
    </>
  )
}
