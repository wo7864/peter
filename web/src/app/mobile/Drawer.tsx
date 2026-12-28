import { useEffect, useRef, useState } from 'react'
import { BriefPanel } from '../../features/brief/BriefPanel'
import type { useOverview } from '../../features/brief/overview'
import { showLatest } from '../../features/brief/usePeterScroll'
import { needsCheck } from '../../features/brief/work'
import { CALENDAR_PREFIX } from '../../features/calendar/route'
import { routeHash } from '../../features/games/route'
import { projectColor, projectStatus, useProjects } from '../../features/projects/useProjects'
import { NewProjectDialog } from '../../features/projects/ProjectDialogs'
import { getPushState, type PushState } from '../../shared/platform/push'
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
  /** 오늘 보고와 Peter 대화. 읽기는 화면 틀이 한 곳에서만 한다. */
  brief: ReturnType<typeof useOverview>
  chief: string | undefined
  onOpenSession: (id: string) => void
  onGo: (hash: string) => void
  onOpenProject: (summary: ProjectSummary) => void
}

const EDGE = 22
const OPEN_DRAG = 56

/** 화면 오른쪽 가장자리에서 왼쪽으로 밀어 여는 사이드바. 오늘 보고·프로젝트·도구가 여기에 모인다. */
export function MobileDrawer({ open, onOpenChange, currentProject, isPeter, waiting, brief, chief, onOpenSession, onGo, onOpenProject }: Props) {
  const list = useProjects((state) => state.list)
  const panel = useRef<HTMLElement>(null)
  const [creating, setCreating] = useState(false)
  const [device, setDevice] = useState<PushState>()
  const { data } = brief
  const check = needsCheck(data, chief, waiting)

  // 설정에서 켜고 돌아온 경우까지, 열 때마다 다시 확인한다.
  useEffect(() => {
    const read = () => {
      if (!document.hidden) void getPushState().then(setDevice).catch(() => setDevice(undefined))
    }
    read()
    document.addEventListener('visibilitychange', read)
    return () => document.removeEventListener('visibilitychange', read)
  }, [open])

  useEffect(() => {
    let startX = 0
    let startY = 0
    let tracking: 'open' | 'close' | null = null
    const down = (event: TouchEvent) => {
      // 글 칸에서 커서를 옮기는 손짓은 사이드바를 여닫지 않는다.
      if (event.target instanceof Element && event.target.closest('input, textarea, select')) {
        tracking = null
        return
      }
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
    <button type="button" onClick={() => go(hash)}>
      <Icon name={icon} size={20} />
      <span>{label}</span>
    </button>
  )

  return (
    <>
      <button type="button" className="m-drawer-handle" aria-label={check ? '메뉴 열기, 확인할 것 있음' : '메뉴 열기'} aria-expanded={open}
        data-hidden={open} data-waiting={check || undefined} onClick={() => onOpenChange(true)} />
      <div className="m-drawer-scrim" data-open={open} onClick={() => onOpenChange(false)} aria-hidden="true" />
      <aside className="m-drawer glass" data-open={open} aria-label="메뉴" aria-hidden={!open} ref={panel} tabIndex={-1} inert={!open}>
        <div className="m-drawer-body">
          <section aria-label="오늘 보고">
            <BriefPanel {...brief} chief={chief} mobile pushOff={device === 'off' || device === 'denied'}
              onView={(view) => go(routeHash({ page: 'peter', view }))} onOpen={go}
              onOpenSession={(id) => {
                onOpenChange(false)
                onOpenSession(id)
              }}
              onAccept={() => {
                go('#peter')
                showLatest()
              }} />
          </section>
          <nav className="m-drawer-list" aria-label="프로젝트">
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
          </nav>
        </div>
        <nav className="m-drawer-tools" aria-label="도구">
          {tool('calendar', '캘린더', CALENDAR_PREFIX)}
          {tool('ledger', '가계부', '#ledger')}
          {tool('jobs', '구직', '#jobs')}
          {tool('tokens', '토큰', '#tokens')}
          {tool('games', '게임존', '#games')}
          {tool('gear', '설정', '#more')}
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
