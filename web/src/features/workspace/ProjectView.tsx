import { ContextMenu } from './ContextMenu'
import { Fragment, useRef, useState, type CSSProperties, type PointerEvent as ReactPointerEvent } from 'react'
import { usePolled } from '../../shared/api/usePolled'
import type { ProjectDetailInfo } from '../../shared/types/ProjectDetailInfo'
import type { ProjectSummary } from '../../shared/types/ProjectSummary'
import type { ThreadInfo } from '../../shared/types/ThreadInfo'
import { Icon, type IconName } from '../../shared/ui/icons'
import { Leaving } from '../../shared/ui/Leaving'
import { ChatView } from '../chat/ChatView'
import { ChatStoreProvider } from '../chat/store'
import { createArtifactTab, createDiffTab } from '../panels/tabs'
import { ProjectIcon } from '../projects/ProjectIcon'
import { clearCoordinator, projectColor, projectStatus, useProject, useProjects } from '../projects/useProjects'
import { folderName } from '../sessions/model'
import { ColumnMotion, paneShape } from './columnMotion'
import { paneDropTarget, tabDragSource, usePaneDrag } from './dragPane'
import {
  groupOf,
  resolvePane,
  useLayout,
  type DropZone,
  type PaneLeaf,
  type PaneNode,
  type PaneSplit,
  type PaneTab,
} from './layout'
import { threadTab } from './openSession'
import { startThread, useProjectMenu } from './ProjectMenu'
import { TabBody } from './TabBody'

const DROP_LABELS: Record<DropZone, string> = {
  top: '위쪽 분할',
  bottom: '아래쪽 분할',
  left: '왼쪽 분할',
  right: '오른쪽 분할',
  center: '탭 합치기',
}

/** 작업 공간: 지금 프로젝트의 대화와, 그 옆에 붙은 탭 칸. */
export function ProjectView() {
  const area = useRef<HTMLElement>(null)
  const project = useLayout((state) => state.project)
  const group = useLayout((state) => (state.project ? groupOf(state.groups, state.project) : null))
  const structure = JSON.stringify(paneShape(group && resolvePane(group)))

  return (
    <main className="project-view" ref={area}>
      <ColumnMotion root={area} structure={structure}>
        {project ? <ProjectGroup key={project} project={project} /> : <p className="project-view-empty">왼쪽에서 프로젝트를 고르세요.</p>}
      </ColumnMotion>
    </main>
  )
}

function usePaneDropZone(project: string, leafId: string): DropZone | undefined {
  return usePaneDrag((state) => {
    const target = state.target
    return target && target.project === project && target.leafId === leafId ? target.zone : undefined
  })
}

/** 드래그 중 창이 분할/배치될 영역을 반투명 유리 하이라이트로 미리 보여 주는 오버레이. */
function DropPreview({ zone }: { zone: DropZone }) {
  return (
    <div className="drop-preview" data-zone={zone} aria-hidden="true">
      <span className="drop-preview-label">{DROP_LABELS[zone]}</span>
    </div>
  )
}

function Swatch({ project }: { project: ProjectSummary | null }) {
  return project ? <ProjectIcon project={project.project} size={24} /> : null
}

/** 프로젝트 대화와, 그 옆에 붙은 탭 칸. 함께 움직인다. */
function ProjectGroup({ project }: { project: string }) {
  const summary = useProject(project)
  const attached = useLayout((state) => groupOf(state.groups, project).tabs.length > 0)
  const coordinator = summary?.project.coordinator ?? null

  if (!summary) return null
  return (
    <ChatStoreProvider sessionId={coordinator ?? project}>
      <section className="col" data-col-key="chat" data-grouped={attached}>
        <ProjectHeader summary={summary} />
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
          <p className="project-view-empty">코디네이터 대화가 없습니다.</p>
        )}
      </section>
      {attached && <AttachedPane project={project} />}
    </ChatStoreProvider>
  )
}

function ProjectHeader({ summary }: { summary: ProjectSummary }) {
  const project = summary.project
  const openTab = useLayout((state) => state.openTab)
  const [menu, setMenu] = useState(false)
  const [more, setMore] = useState<{ x: number; y: number } | null>(null)
  const projectMenu = useProjectMenu(project)
  const status = projectStatus(summary)
  const busy = summary.running > 0 || summary.coordinator_running

  return (
    <header className="col-head" onContextMenu={projectMenu.onContextMenu}>
      <Swatch project={summary} />
      <span className="col-title">{project.name}</span>
      <span className="spacer" />
      {status.tone !== 'idle' && <span className="dot" data-tone={status.tone} title={status.text} aria-label={status.tone === 'wait' ? '답 기다림' : '진행 중'} />}
      <span className="menu-anchor">
        <button type="button" className="col-btn" aria-expanded={menu} aria-label="스레드와 문서" title="스레드와 문서" onClick={() => setMenu((value) => !value)}>
          <Icon name="threads" size={18} />
          {busy && summary.running > 0 && <span className="col-badge">{summary.running}</span>}
        </button>
        {menu && <ThreadsMenu summary={summary} onClose={() => setMenu(false)} />}
      </span>
      <button
        type="button"
        className="col-btn"
        aria-label="컨텍스트"
        title="컨텍스트: 지금 읽는 것과 메모리·검색 결과"
        onClick={() => openTab(project.id, { id: `context-${project.id}`, title: '컨텍스트', kind: { type: 'context' } })}
      >
        <Icon name="layers" size={18} />
      </button>
      <button
        type="button"
        className="col-btn"
        aria-label="더 보기"
        title="더 보기"
        onClick={(event) => {
          const box = event.currentTarget.getBoundingClientRect()
          setMore({ x: box.left, y: box.bottom + 4 })
        }}
      >
        <Icon name="more" size={18} />
      </button>
      {more && (
        <ContextMenu
          x={more.x}
          y={more.y}
          title={project.name}
          items={[{ icon: 'rotate', label: '대화 비우기…', run: () => void clearCoordinator(project) }]}
          onClose={() => setMore(null)}
        />
      )}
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
      <Leaving kind="menu" className="menu" role="dialog" aria-label={`${project.name} 스레드`}>
        <button
          type="button"
          className="menu-row menu-new"
          onClick={() => {
            onClose()
            void startThread(project.id)
          }}
        >
          <Icon name="plus" size={18} />
          <span>새 스레드</span>
        </button>
        {data === null && <p className="menu-empty">불러오는 중…</p>}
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
      </Leaving>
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

/** 프로젝트 대화 옆에 붙은 탭 칸. 분할 트리(`PaneNode`)에 따라 상하·좌우로 여러 스레드를 동시에 띄운다. */
function AttachedPane({ project }: { project: string }) {
  const summary = useProject(project)
  const group = useLayout((state) => groupOf(state.groups, project))
  const pane = resolvePane(group)

  if (!pane) return null
  const tabMap = new Map(group.tabs.map((tab) => [tab.id, tab]))
  const color = summary ? projectColor(summary.project) : undefined
  const style = color ? ({ '--project-color': color } as CSSProperties) : undefined

  return (
    <div className="col col-pane-root" data-col-key="chat" data-attached="true" style={style}>
      <PaneBranch node={pane} project={project} tabMap={tabMap} />
    </div>
  )
}

function PaneBranch({
  node,
  project,
  tabMap,
}: {
  node: PaneNode
  project: string
  tabMap: Map<string, PaneTab>
}) {
  if (node.type === 'split') {
    return <PaneSplitView node={node} project={project} tabMap={tabMap} />
  }
  return <PaneLeafView leaf={node} project={project} tabMap={tabMap} />
}

/** 분할 컨테이너: 자식 영역과 드래그 리사이즈 경계선을 그린다. */
function PaneSplitView({
  node,
  project,
  tabMap,
}: {
  node: PaneSplit
  project: string
  tabMap: Map<string, PaneTab>
}) {
  const containerRef = useRef<HTMLDivElement>(null)
  const resizeSplit = useLayout((state) => state.resizeSplit)
  const [resizingIndex, setResizingIndex] = useState<number | null>(null)
  const sizes = node.sizes.length === node.children.length ? node.sizes : node.children.map(() => 1)

  const startResize = (dividerIndex: number) => (event: ReactPointerEvent<HTMLDivElement>) => {
    const container = containerRef.current
    if (!container) return
    event.preventDefault()
    event.stopPropagation()

    const vertical = node.direction === 'vertical'
    const rect = container.getBoundingClientRect()
    const totalPx = vertical ? rect.height : rect.width
    if (totalPx <= 0) return

    setResizingIndex(dividerIndex)
    const startPos = vertical ? event.clientY : event.clientX
    const startSizes = [...sizes]
    const totalUnits = startSizes.reduce((sum, value) => sum + value, 0)
    const pairUnits = startSizes[dividerIndex] + startSizes[dividerIndex + 1]
    const minUnits = Math.min(pairUnits * 0.45, Math.max(totalUnits * 0.14, (totalUnits * 110) / totalPx))

    const onMove = (moveEvent: PointerEvent) => {
      const pos = vertical ? moveEvent.clientY : moveEvent.clientX
      const deltaUnits = ((pos - startPos) / totalPx) * totalUnits
      const nextFirst = Math.max(minUnits, Math.min(pairUnits - minUnits, startSizes[dividerIndex] + deltaUnits))
      const next = [...startSizes]
      next[dividerIndex] = nextFirst
      next[dividerIndex + 1] = pairUnits - nextFirst
      resizeSplit(project, node.id, next)
    }

    const onUp = () => {
      setResizingIndex(null)
      window.removeEventListener('pointermove', onMove)
      window.removeEventListener('pointerup', onUp)
      window.removeEventListener('pointercancel', onUp)
    }

    window.addEventListener('pointermove', onMove)
    window.addEventListener('pointerup', onUp)
    window.addEventListener('pointercancel', onUp)
  }

  return (
    <div ref={containerRef} className="pane-split" data-direction={node.direction}>
      {node.children.map((child, i) => (
        <Fragment key={child.id}>
          {i > 0 && (
            <div
              className="pane-resizer"
              data-direction={node.direction}
              data-resizing={resizingIndex === i - 1 || undefined}
              role="separator"
              aria-orientation={node.direction === 'vertical' ? 'horizontal' : 'vertical'}
              onPointerDown={startResize(i - 1)}
            />
          )}
          <div className="pane-slot" style={{ flex: `${sizes[i]} 1 0` }}>
            <PaneBranch node={child} project={project} tabMap={tabMap} />
          </div>
        </Fragment>
      ))}
    </div>
  )
}

/** 분할 트리의 잎(실제 탭 줄 + 본문 + 드래그 분할 미리보기). */
function PaneLeafView({
  leaf,
  project,
  tabMap,
}: {
  leaf: PaneLeaf
  project: string
  tabMap: Map<string, PaneTab>
}) {
  const summary = useProject(project)
  const selectTab = useLayout((state) => state.selectTab)
  const closeTabs = useLayout((state) => state.closeTabs)
  const paneDrop = usePaneDropZone(project, leaf.id)
  const draggingTab = usePaneDrag((state) =>
    state.dragging?.project === project ? state.dragging.tab : null,
  )

  const tabs = leaf.tabs.map((id) => tabMap.get(id)).filter((tab): tab is PaneTab => tab !== undefined)
  if (tabs.length === 0) return null
  const shown = tabs.find((tab) => tab.id === leaf.active) ?? tabs[tabs.length - 1]

  return (
    <section
      className="pane-leaf pane"
      data-leaf-key={`${project}/${leaf.id}`}
      data-pane-drop={paneDrop}
      {...paneDropTarget(project, leaf.id, tabs.length)}
    >
      <header className="col-head">
        {summary && <span className="pane-project-dot" aria-hidden="true" />}
        <TabPicker
          project={project}
          leaf={leaf.id}
          tabs={tabs}
          shown={shown}
          dragging={draggingTab}
          onSelect={(id) => selectTab(project, id, leaf.id)}
          onClose={(id) => closeTabs(project, id)}
        />
        <span className="spacer" />
        <button type="button" className="col-btn" aria-label={`${shown.title} 닫기`} title="닫기" onClick={() => closeTabs(project, shown.id)}>
          <Icon name="close" size={18} />
        </button>
      </header>
      <div className="pane-body">
        <TabBody key={shown.id} tab={shown} project={project} />
      </div>
      {paneDrop && <DropPreview zone={paneDrop} />}
    </section>
  )
}

/** 탭 종류 아이콘. */
function tabKindIcon(tab: PaneTab): IconName {
  switch (tab.kind.type) {
    case 'thread':
      return 'chat'
    case 'emulator':
      return 'screen'
    case 'diff':
      return 'diff'
    case 'artifact':
      return 'doc'
    case 'browser':
      return 'globe'
    case 'context':
      return 'layers'
  }
}

/** 칸에 열린 탭을 고르는 셀렉트. 지금 탭을 끌면 화면을 나누고, 누르면 탭 목록이 열린다. */
function TabPicker({
  project,
  leaf,
  tabs,
  shown,
  dragging,
  onSelect,
  onClose,
}: {
  project: string
  leaf: string
  tabs: PaneTab[]
  shown: PaneTab
  dragging: string | null
  onSelect: (id: string) => void
  onClose: (id: string) => void
}) {
  const [open, setOpen] = useState(false)
  const many = tabs.length > 1
  return (
    <span className="menu-anchor tab-picker">
      <button
        type="button"
        className="tab-picker-btn"
        aria-haspopup={many ? 'listbox' : undefined}
        aria-expanded={many ? open : undefined}
        title={`${shown.title} (끌어서 화면 분할)`}
        data-dragging={dragging === shown.id || undefined}
        {...tabDragSource(project, shown.id, leaf)}
        onClick={() => many && setOpen((value) => !value)}
      >
        <Icon name={tabKindIcon(shown)} size={16} />
        <span className="pane-tab-title">{shown.title}</span>
        {many && (
          <>
            <span className="tab-picker-count">{tabs.length}</span>
            <Icon name="caret" size={14} />
          </>
        )}
      </button>
      {open && (
        <>
          <div className="menu-backdrop" onClick={() => setOpen(false)} />
          <Leaving kind="menu" className="menu tab-picker-menu" role="listbox" aria-label="열린 탭">
            {tabs.map((tab) => (
              <div key={tab.id} className="menu-thread" data-selected={tab.id === shown.id || undefined} {...tabDragSource(project, tab.id, leaf)}>
                <button
                  type="button"
                  role="option"
                  aria-selected={tab.id === shown.id}
                  className="menu-row"
                  onClick={() => {
                    onSelect(tab.id)
                    setOpen(false)
                  }}
                >
                  <Icon name={tabKindIcon(tab)} size={16} />
                  <span className="menu-title">{tab.title}</span>
                </button>
                <button type="button" className="tab-picker-act" aria-label={`${tab.title} 닫기`} title="닫기" onClick={() => onClose(tab.id)}>
                  <Icon name="close" size={15} />
                </button>
              </div>
            ))}
          </Leaving>
        </>
      )}
    </span>
  )
}
