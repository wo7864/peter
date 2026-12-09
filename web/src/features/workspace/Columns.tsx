import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { usePolled } from '../../shared/api/usePolled'
import type { ProjectDetailInfo } from '../../shared/types/ProjectDetailInfo'
import type { ProjectSummary } from '../../shared/types/ProjectSummary'
import type { ThreadInfo } from '../../shared/types/ThreadInfo'
import { Icon } from '../../shared/ui/icons'
import { ChatView } from '../chat/ChatView'
import { ChatStoreProvider } from '../chat/store'
import { createArtifactTab, createDiffTab } from '../panels/tabs'
import { ProjectIcon } from '../projects/ProjectIcon'
import { clearCoordinator, projectColor, projectStatus, useProject, useProjects } from '../projects/useProjects'
import { folderName } from '../sessions/model'
import { columnDragSource, columnDropTarget, tabDragSource, useColumnDrag } from './dragColumns'
import { arrange, attachedTabs, columnKey, groupOf, paneHost, tabKindLabel, useLayout, type Column, type PaneTab } from './layout'
import { threadTab } from './openSession'
import { startThread, useProjectMenu } from './ProjectMenu'
import { TabBody } from './TabBody'

/** 한 칸의 최소 폭(px). 이보다 좁아지면 칸을 뒤로 보낸다. */
const COLUMN_PX = 280
/** 앞에 띄울 최대 칸 수. */
const MAX_COLUMNS = 4
/** 뒤 칸 카드 폭과 겹치는 폭(px). */
const BACK_PX = 118
const BACK_OVERLAP_PX = 8
/** 뒤 칸 카드를 이만큼까지 보이고 나머지는 숫자로 줄인다. */
const BACK_SHOWN = 3

function capacityFor(width: number): number {
  return Math.max(1, Math.min(MAX_COLUMNS, Math.floor(width / COLUMN_PX)))
}

function backWidth(count: number): number {
  const shown = Math.min(count, BACK_SHOWN)
  return shown === 0 ? 0 : shown * (BACK_PX - BACK_OVERLAP_PX) + BACK_OVERLAP_PX
}

/** 칸 배치: 앞 칸과 뒤 칸. 폭이 바뀌면 다시 나눈다. */
function useArrangement(width: number) {
  const columns = useLayout((state) => state.columns)
  const groups = useLayout((state) => state.groups)
  const seen = useLayout((state) => state.seen)
  const first = arrange(columns, groups, seen, capacityFor(width))
  if (first.back.length === 0) return first
  return arrange(columns, groups, seen, capacityFor(width - backWidth(first.back.length)))
}

/** 작업 공간: 프로젝트 칸(과 붙은 탭), 따로 꺼낸 칸, 오른쪽의 뒤 칸. */
export function Columns({ onArranged }: { onArranged: (front: Column[], back: Column[]) => void }) {
  const area = useRef<HTMLElement>(null)
  const [width, setWidth] = useState(1200)
  const { front, back } = useArrangement(width)
  const groups = useLayout((state) => state.groups)

  useLayoutEffect(() => {
    const element = area.current
    if (!element) return
    const observer = new ResizeObserver(([entry]) => setWidth(entry.contentRect.width))
    observer.observe(element)
    return () => observer.disconnect()
  }, [])

  const frontKeys = front.map(columnKey).join(',')
  const backKeys = back.map(columnKey).join(',')
  useEffect(() => {
    onArranged(front, back)
    // 칸 목록이 바뀔 때만 알린다.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [frontKeys, backKeys])

  let number = 0
  return (
    <main className="columns" ref={area}>
      {front.length === 0 && <p className="columns-empty">왼쪽에서 프로젝트를 고르세요.</p>}
      {front.map((column) => {
        const index = ++number
        if (column.tab) {
          const tab = groupOf(groups, column.project).tabs.find((item) => item.id === column.tab)
          return tab ? <DetachedColumn key={columnKey(column)} index={index} project={column.project} tab={tab} /> : null
        }
        const attached = attachedTabs(groupOf(groups, column.project))
        if (attached.length > 0) number++
        return <ProjectGroup key={columnKey(column)} index={index} project={column.project} />
      })}
      {back.length > 0 && <BackStack columns={back} />}
    </main>
  )
}

/**
 * 끌어 놓을 자리 표시. 프로젝트 대화와 붙은 탭은 한 칸이라 앞은 대화 칸, 뒤는 탭 칸에 그린다.
 * 아래에 붙이는 자리는 `host`가 같은 칸에만 그린다.
 */
function useDropSide(key: string, edges: 'before' | 'after' | 'both', host: string): 'before' | 'after' | 'below' | undefined {
  return useColumnDrag((state) => {
    const target = state.target
    if (target?.side === 'below') return target.key === host ? 'below' : undefined
    if (target?.key !== key) return undefined
    return edges === 'both' || edges === target.side ? target.side : undefined
  })
}

/** `host` 칸과 그 아래에 붙은 칸들을 위아래로 쌓는다. 붙은 칸이 없으면 그대로 그린다. */
function Stack({ host, children }: { host: string; children: ReactNode }) {
  const keys = useLayout((state) =>
    state.columns
      .filter((column) => column.under === host && column.tab)
      .map(columnKey)
      .join('|'),
  )
  const groups = useLayout((state) => state.groups)
  if (!keys) return children
  return (
    <div className="col-stack">
      {children}
      {keys.split('|').map((key) => {
        const [project, tabId] = key.split('/')
        const tab = groupOf(groups, project).tabs.find((item) => item.id === tabId)
        return tab ? <DetachedColumn key={key} project={project} tab={tab} /> : null
      })}
    </div>
  )
}

function ColumnNumber({ index }: { index?: number }) {
  return index === undefined ? null : <span className="col-number">{index}</span>
}

function Swatch({ project }: { project: ProjectSummary | null }) {
  return project ? <ProjectIcon project={project.project} size={18} /> : null
}

/** 프로젝트 대화와, 그 옆에 붙은 탭 칸. 함께 움직인다. */
function ProjectGroup({ index, project }: { index: number; project: string }) {
  const summary = useProject(project)
  const group = useLayout((state) => groupOf(state.groups, project))
  const attached = attachedTabs(group)
  const coordinator = summary?.project.coordinator ?? null
  const focus = useLayout((state) => state.focus)
  const drop = useDropSide(project, attached.length > 0 ? 'before' : 'both', project)

  if (!summary) return null
  return (
    <ChatStoreProvider sessionId={coordinator ?? project}>
      <Stack host={project}>
        <section className="col" data-grouped={attached.length > 0} data-drop={drop} {...columnDropTarget({ project })} onPointerDown={() => focus({ project })}>
          <ProjectHeader index={index} summary={summary} />
          {coordinator ? (
            <ChatView
              key={coordinator}
              sessionId={coordinator}
              project={project}
              placeholder={`${summary.project.name}에 지시하기`}
              onSessionLost={() => void useProjects.getState().refresh()}
              onClear={() => void clearCoordinator(summary.project)}
            />
          ) : (
            <p className="columns-empty">코디네이터 대화가 없습니다.</p>
          )}
        </section>
      </Stack>
      {attached.length > 0 && <AttachedPane index={index + 1} project={project} tabs={attached} active={group.active} />}
    </ChatStoreProvider>
  )
}

function ProjectHeader({ index, summary }: { index: number; summary: ProjectSummary }) {
  const project = summary.project
  const closeColumn = useLayout((state) => state.closeColumn)
  const [menu, setMenu] = useState(false)
  const projectMenu = useProjectMenu(project)
  const status = projectStatus(summary)
  const busy = summary.running > 0 || summary.coordinator_running

  return (
    <header className="col-head" {...columnDragSource({ project: project.id })} onContextMenu={projectMenu.onContextMenu}>
      <ColumnNumber index={index} />
      <Swatch project={summary} />
      <span className="col-title">{project.name}</span>
      {project.folders.length > 0 && (
        <span className="col-folders" title={project.folders.join('\n')}>
          <span className="chip">
            {folderName(project.folders[0])}
            {project.folders.length > 1 && ` +${project.folders.length - 1}`}
          </span>
        </span>
      )}
      <span className="spacer" />
      {status.tone !== 'idle' && <span className="dot" data-tone={status.tone} title={status.text} aria-label={status.tone === 'wait' ? '답 기다림' : '진행 중'} />}
      <span className="menu-anchor">
        <button
          type="button"
          className="col-btn text"
          aria-expanded={menu}
          onClick={() => setMenu((value) => !value)}
          title="스레드와 문서"
        >
          스레드{busy && summary.running > 0 ? ` ${summary.running}` : ''}
        </button>
        {menu && <ThreadsMenu summary={summary} onClose={() => setMenu(false)} />}
      </span>
      <button type="button" className="col-btn" aria-label="대화 비우기" title="대화 비우기" onClick={() => void clearCoordinator(project)}>
        <Icon name="rotate" size={14} />
      </button>
      <button type="button" className="col-btn" aria-label="프로젝트 설정" title="프로젝트 설정" onClick={projectMenu.openSettings}>
        <Icon name="gear" size={15} />
      </button>
      <button type="button" className="col-btn" aria-label="칸 닫기" title="칸 닫기" onClick={() => closeColumn({ project: project.id })}>
        <Icon name="close" size={14} />
      </button>
      {projectMenu.element}
    </header>
  )
}

/** 프로젝트의 스레드(진행·대기·끝남)와 문서. 누르면 프로젝트 칸 옆에 붙여 연다. */
function ThreadsMenu({ summary, onClose }: { summary: ProjectSummary; onClose: () => void }) {
  const project = summary.project
  const { data } = usePolled<ProjectDetailInfo>(`/api/projects/${project.id}`, { intervalMs: 4_000 })
  const openTab = useLayout((state) => state.openTab)
  const threads = data?.threads ?? []
  const open = threads.filter((thread) => !thread.resolved)
  const done = threads.filter((thread) => thread.resolved)

  const pick = (tab: PaneTab) => {
    openTab(project.id, tab)
    onClose()
  }

  return (
    <>
      <div className="menu-backdrop" onClick={onClose} />
      <div className="menu" role="dialog" aria-label={`${project.name} 스레드`}>
        <button
          type="button"
          className="menu-row menu-new"
          onClick={() => {
            onClose()
            void startThread(project.id)
          }}
        >
          <Icon name="plus" size={15} />
          <span>새 스레드</span>
        </button>
        {data === null && <p className="menu-empty">불러오는 중…</p>}
        {data !== null && open.length === 0 && done.length === 0 && <p className="menu-empty">코디네이터에게 일을 맡기면 스레드가 생깁니다.</p>}
        {open.map((thread) => (
          <ThreadRow key={thread.id} thread={thread} onOpen={pick} />
        ))}
        {done.length > 0 && (
          <details className="menu-done">
            <summary>끝남 {done.length}</summary>
            {done.map((thread) => (
              <ThreadRow key={thread.id} thread={thread} onOpen={pick} />
            ))}
          </details>
        )}
        {(data?.artifacts.length ?? 0) > 0 && <p className="menu-label">문서</p>}
        {data?.artifacts.map((artifact) => (
          <button key={artifact.id} type="button" className="menu-row" onClick={() => pick(createArtifactTab(artifact.id, artifact.title))}>
            <span className="menu-title">{artifact.title}</span>
            <span className="menu-meta">v{artifact.version}</span>
          </button>
        ))}
      </div>
    </>
  )
}

function ThreadRow({ thread, onOpen }: { thread: ThreadInfo; onOpen: (tab: PaneTab) => void }) {
  const title = thread.title ?? '스레드'
  const meta = thread.running ? (thread.activity ?? '진행 중') : thread.queued ? '대기' : thread.branch ?? (thread.work_dir ? folderName(thread.work_dir) : null)
  return (
    <div className="menu-thread">
      <button type="button" className="menu-row" onClick={() => onOpen(threadTab(thread.id, thread.title))}>
        <span className="dot" data-tone={thread.running ? 'run' : 'idle'} aria-hidden="true" />
        <span className="menu-title">{title}</span>
        {meta && <span className="menu-meta">{meta}</span>}
      </button>
      {thread.work_dir && (
        <button type="button" className="menu-side" title="커밋하지 않은 변경 보기" onClick={() => onOpen(createDiffTab(thread.id, `변경 · ${title}`))}>
          변경
        </button>
      )}
    </div>
  )
}

/** 프로젝트 대화 옆에 붙은 탭 칸. 탭이 여럿이면 위에 탭 줄을 보인다. */
function AttachedPane({ index, project, tabs, active }: { index: number; project: string; tabs: PaneTab[]; active: string | null }) {
  const selectTab = useLayout((state) => state.selectTab)
  const closeTabs = useLayout((state) => state.closeTabs)
  const detach = useLayout((state) => state.detach)
  const shown = tabs.find((tab) => tab.id === active) ?? tabs[tabs.length - 1]
  const drop = useDropSide(project, 'after', paneHost(project))

  return (
    <Stack host={paneHost(project)}>
      <section className="col pane" data-attached="true" data-drop={drop} {...columnDropTarget({ project }, paneHost(project))}>
        <header className="col-head">
          <ColumnNumber index={index} />
          {tabs.length === 1 ? (
            <span className="col-title">{shown.title}</span>
          ) : (
            <div className="pane-tabs" role="tablist" onDragOver={(event) => event.stopPropagation()}>
              {tabs.map((tab) => (
                <span key={tab.id} className="pane-tab-item" data-selected={tab.id === shown.id} {...tabDragSource(project, tab.id)}>
                  <button
                    type="button"
                    role="tab"
                    className="pane-tab"
                    aria-selected={tab.id === shown.id}
                    title={tab.title}
                    onClick={() => selectTab(project, tab.id)}
                  >
                    <span className="pane-kind">{tabKindLabel(tab)}</span>
                    <span className="pane-tab-title">{tab.title}</span>
                  </button>
                  <button type="button" className="pane-tab-close" data-split aria-label={`${tab.title} 옆 칸에 띄우기`} title="옆 칸에 나란히 띄우기" onClick={() => detach(project, tab.id)}>
                    <Icon name="split" size={11} strokeWidth={2.2} />
                  </button>
                  <button type="button" className="pane-tab-close" aria-label={`${tab.title} 닫기`} title="닫기" onClick={() => closeTabs(project, tab.id)}>
                    <Icon name="close" size={11} strokeWidth={2.2} />
                  </button>
                </span>
              ))}
            </div>
          )}
          <span className="spacer" />
          <button type="button" className="col-btn" title="옆 칸에 나란히 띄우기" aria-label="옆 칸에 나란히 띄우기" onClick={() => detach(project, shown.id)}>
            <Icon name="split" size={15} strokeWidth={1.9} />
          </button>
          <button type="button" className="col-btn" aria-label={`${shown.title} 닫기`} title="닫기" onClick={() => closeTabs(project, shown.id)}>
            <Icon name="close" size={14} />
          </button>
        </header>
        <div className="pane-body">
          <TabBody key={shown.id} tab={shown} project={project} />
        </div>
      </section>
    </Stack>
  )
}

/** 따로 꺼낸 칸. `‹ 프로젝트`를 누르면 프로젝트 대화 옆에 다시 붙는다. */
function DetachedColumn({ index, project, tab }: { index?: number; project: string; tab: PaneTab }) {
  const summary = useProject(project)
  const attach = useLayout((state) => state.attach)
  const closeColumn = useLayout((state) => state.closeColumn)
  const focus = useLayout((state) => state.focus)
  const name = summary?.project.name ?? '프로젝트'
  const key = `${project}/${tab.id}`
  const drop = useDropSide(key, 'both', key)

  return (
    <Stack host={key}>
      <section className="col pane" data-detached="true" data-drop={drop} {...columnDropTarget({ project, tab: tab.id })} onPointerDown={() => focus({ project, tab: tab.id })}>
        <header className="col-head" {...columnDragSource({ project, tab: tab.id })} style={{ boxShadow: `inset 0 2px 0 ${summary ? projectColor(summary.project) : 'transparent'}` }}>
          <ColumnNumber index={index} />
          <Swatch project={summary} />
          <button type="button" className="crumb" aria-label={`${name} 대화 옆에 붙이기`} title="프로젝트 대화 옆에 붙이기" onClick={() => attach(project, tab.id)}>
            <Icon name="back" size={12} strokeWidth={2.4} />
            {name}
          </button>
          <span className="crumb-sep">/</span>
          <span className="col-title">{tab.title}</span>
          <span className="spacer" />
          <button type="button" className="col-btn" aria-label="칸 닫기" title="칸 닫기" onClick={() => closeColumn({ project, tab: tab.id })}>
            <Icon name="close" size={14} />
          </button>
        </header>
        <div className="pane-body">
          <TabBody tab={tab} project={project} />
        </div>
      </section>
    </Stack>
  )
}

/** 앞에 다 못 띄운 칸. 좁고 흐리게 겹쳐 쌓이고, 누르면 앞으로 나온다. */
function BackStack({ columns }: { columns: Column[] }) {
  const shown = columns.slice(0, BACK_SHOWN)
  const rest = columns.length - shown.length
  return (
    <div className="back-stack" aria-label="뒤 칸">
      {shown.map((column) => (
        <BackCard key={columnKey(column)} column={column} />
      ))}
      {rest > 0 && <span className="back-more">+{rest}</span>}
    </div>
  )
}

function BackCard({ column }: { column: Column }) {
  const summary = useProject(column.project)
  const tab = useLayout((state) => (column.tab ? groupOf(state.groups, column.project).tabs.find((item) => item.id === column.tab) : undefined))
  const focus = useLayout((state) => state.focus)
  if (!summary) return null
  const status = projectStatus(summary)
  const name = summary.project.name
  return (
    <button type="button" className="back-card" aria-label={`${tab ? `${name} / ${tab.title}` : name} 앞으로 가져오기`} onClick={() => focus(column)}>
      <span className="back-name">
        <span className="dot" data-tone={status.tone} aria-hidden="true" />
        {name}
      </span>
      {tab && <span className="back-sub">{tab.title}</span>}
      {status.tone === 'wait' && <span className="badge-wait">답 필요</span>}
      {status.text && <span className="back-text">{status.text}</span>}
    </button>
  )
}
