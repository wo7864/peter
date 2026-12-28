import { useEffect, useRef, useState } from 'react'
import { CALENDAR_PREFIX } from '../../features/calendar/route'
import { projectColor, projectStatus, useProjects } from '../../features/projects/useProjects'
import { NewProjectDialog } from '../../features/projects/ProjectDialogs'
import type { ProjectSummary } from '../../shared/types/ProjectSummary'
import { Icon, type IconName } from '../../shared/ui/icons'

interface Props {
  open: boolean
  onOpenChange: (open: boolean) => void
  /** 지금 열려 있는 프로젝트 대화(없으면 null). */
  currentProject: string | null
  isPeter: boolean
  /** 답을 기다리는 질문이 있다. */
  waiting: boolean
  onGo: (hash: string) => void
  onOpenProject: (summary: ProjectSummary) => void
}

const EDGE = 22
const OPEN_DRAG = 56

/** 화면 오른쪽 가장자리에서 왼쪽으로 밀어 여는 사이드바. 알림·최근 기록·프로젝트·도구가 여기에 모인다. */
export function MobileDrawer({ open, onOpenChange, currentProject, isPeter, waiting, onGo, onOpenProject }: Props) {
  const list = useProjects((state) => state.list)
  const panel = useRef<HTMLElement>(null)
  const [creating, setCreating] = useState(false)

  useEffect(() => {
    let startX = 0
    let startY = 0
    let tracking: 'open' | 'close' | null = null
    const down = (event: TouchEvent) => {
      const touch = event.touches[0]
      startX = touch.clientX
      startY = touch.clientY
      tracking = open ? 'close' : touch.clientX > window.innerWidth - EDGE ? 'open' : null
    }
    const move = (event: TouchEvent) => {
      if (!tracking) return
      const touch = event.touches[0]
      const dx = touch.clientX - startX
      const dy = touch.clientY - startY
      if (Math.abs(dy) > Math.abs(dx) && Math.abs(dy) > 10) {
        tracking = null
        return
      }
      if (tracking === 'open' && dx < -OPEN_DRAG) {
        tracking = null
        onOpenChange(true)
      } else if (tracking === 'close' && dx > OPEN_DRAG) {
        tracking = null
        onOpenChange(false)
      }
    }
    const end = () => {
      tracking = null
    }
    window.addEventListener('touchstart', down, { passive: true })
    window.addEventListener('touchmove', move, { passive: true })
    window.addEventListener('touchend', end)
    window.addEventListener('touchcancel', end)
    return () => {
      window.removeEventListener('touchstart', down)
      window.removeEventListener('touchmove', move)
      window.removeEventListener('touchend', end)
      window.removeEventListener('touchcancel', end)
    }
  }, [open, onOpenChange])

  useEffect(() => {
    if (!open) return
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') onOpenChange(false)
    }
    window.addEventListener('keydown', onKey)
    panel.current?.focus()
    return () => window.removeEventListener('keydown', onKey)
  }, [open, onOpenChange])

  const go = (hash: string) => {
    onOpenChange(false)
    onGo(hash)
  }

  const tool = (icon: IconName, label: string, hash: string) => (
    <button type="button" className="m-drawer-item" onClick={() => go(hash)}>
      <Icon name={icon} size={19} />
      <span>{label}</span>
    </button>
  )

  return (
    <>
      <button type="button" className="m-drawer-handle" aria-label="메뉴 열기" aria-expanded={open} data-hidden={open} onClick={() => onOpenChange(true)} />
      <div className="m-drawer-scrim" data-open={open} onClick={() => onOpenChange(false)} aria-hidden="true" />
      <aside className="m-drawer glass" data-open={open} aria-label="메뉴" aria-hidden={!open} ref={panel} tabIndex={-1} inert={!open}>
        <nav className="m-drawer-body">
          {tool('bell', '알림', '#peter/settings')}
          {tool('history', '최근 기록', '#peter/reports')}
          <div className="m-drawer-label">프로젝트</div>
          <button type="button" className="m-drawer-item" data-active={isPeter} onClick={() => go('#peter')}>
            <Icon name="home" size={19} />
            <span>Peter</span>
            {waiting && <span className="m-drawer-badge">답 필요</span>}
          </button>
          {list.map((summary) => {
            const status = projectStatus(summary)
            return (
              <button
                key={summary.project.id}
                type="button"
                className="m-drawer-item"
                data-active={summary.project.id === currentProject}
                onClick={() => {
                  onOpenChange(false)
                  onOpenProject(summary)
                }}
              >
                <span className="m-drawer-swatch" style={{ background: projectColor(summary.project) }} aria-hidden="true" />
                <span>{summary.project.name}</span>
                {status.tone === 'wait' && <span className="m-drawer-badge">답 필요</span>}
                {status.tone === 'run' && <span className="dot" data-tone="run" aria-hidden="true" />}
              </button>
            )
          })}
          <button type="button" className="m-drawer-item muted" onClick={() => setCreating(true)}>
            <Icon name="plus" size={19} />
            <span>새 프로젝트</span>
          </button>
          <div className="m-drawer-tools">
            {tool('calendar', '캘린더', CALENDAR_PREFIX)}
            {tool('ledger', '가계부', '#ledger')}
            {tool('jobs', '구직', '#jobs')}
            {tool('tokens', '토큰', '#tokens')}
            {tool('games', '게임존', '#games')}
            {tool('gear', '설정', '#more')}
          </div>
        </nav>
      </aside>
      {creating && (
        <NewProjectDialog
          onClose={() => setCreating(false)}
          onCreated={(project) => {
            setCreating(false)
            onOpenChange(false)
            if (project.coordinator) {
              onOpenProject({ project, running: 0, queued: 0, coordinator_running: false, activity: null, question: null, waiting: 0, last_title: null, last_at: null })
            }
          }}
        />
      )}
    </>
  )
}
