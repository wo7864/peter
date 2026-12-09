import { useState, type MouseEvent } from 'react'
import { deleteRequest, postJson } from '../../shared/api/http'
import type { Project } from '../../shared/types/Project'
import type { StartThreadRequest } from '../../shared/types/StartThreadRequest'
import { confirmDialog } from '../../shared/ui/confirmStore'
import { showToast } from '../../shared/ui/toastStore'
import { ProjectSettingsDialog } from '../projects/ProjectDialogs'
import { ContextMenu, type MenuItem } from './ContextMenu'
import { clearCoordinator, useProjects } from '../projects/useProjects'
import { useLayout } from './layout'
import { threadTab } from './openSession'

/** 새 스레드를 만들어 프로젝트 칸 옆에 연다. */
export async function startThread(project: string): Promise<void> {
  try {
    const body: StartThreadRequest = {}
    const started = await postJson<{ id: string }>(`/api/projects/${project}/threads`, body)
    if (started) useLayout.getState().openTab(project, threadTab(started.id, '새 스레드'))
    void useProjects.getState().refresh()
  } catch (cause) {
    showToast(`스레드를 만들 수 없습니다: ${String(cause)}`, 'error')
  }
}

/**
 * 프로젝트 우클릭 메뉴와 설정 창. `onContextMenu`를 프로젝트 줄·칸 제목에 달고, `element`를 함께 그린다.
 * `onOpen`이 있으면 메뉴 맨 위에 "열기"를 둔다.
 */
export function useProjectMenu(project: Project, onOpen?: () => void) {
  const [at, setAt] = useState<{ x: number; y: number } | null>(null)
  const [settings, setSettings] = useState(false)
  const open = useLayout((state) => state.columns.some((column) => column.project === project.id && !column.tab))
  const closeColumn = useLayout((state) => state.closeColumn)

  const onContextMenu = (event: MouseEvent) => {
    event.preventDefault()
    event.stopPropagation()
    setAt({ x: event.clientX, y: event.clientY })
  }

  const remove = async () => {
    if (!(await confirmDialog(`"${project.name}" 프로젝트를 지울까요? 대화는 기본 프로젝트로 옮겨지고, 워크트리와 아티팩트는 남습니다.`, '지우기'))) return
    try {
      await deleteRequest(`/api/projects/${project.id}`)
      useProjects.getState().remove(project.id)
      closeColumn({ project: project.id })
    } catch (cause) {
      showToast(`지우지 못했습니다: ${String(cause)}`, 'error')
    }
  }

  const items: MenuItem[] = [
    ...(onOpen ? [{ icon: 'folder' as const, label: '열기', run: onOpen }] : []),
    { icon: 'plus', label: '새 스레드', run: () => void startThread(project.id) },
    { icon: 'rotate', label: '대화 비우기…', run: () => void clearCoordinator(project) },
    { icon: 'gear', label: '프로젝트 설정…', run: () => setSettings(true) },
    ...(open ? [{ icon: 'close' as const, label: '칸 닫기', run: () => closeColumn({ project: project.id }) }] : []),
    ...(project.is_default ? [] : [{ icon: 'alert' as const, label: '프로젝트 지우기…', danger: true, run: () => void remove() }]),
  ]

  const element = (
    <>
      {at && <ContextMenu x={at.x} y={at.y} title={project.name} items={items} onClose={() => setAt(null)} />}
      {settings && (
        <ProjectSettingsDialog
          project={project}
          onClose={() => setSettings(false)}
          onDeleted={() => {
            setSettings(false)
            closeColumn({ project: project.id })
          }}
        />
      )}
    </>
  )
  return { onContextMenu, openSettings: () => setSettings(true), element }
}
