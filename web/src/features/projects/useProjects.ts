import { useEffect } from 'react'
import { create } from 'zustand'
import { getJson, postJson } from '../../shared/api/http'
import type { Project } from '../../shared/types/Project'
import type { ProjectSummary } from '../../shared/types/ProjectSummary'
import { confirmDialog } from '../../shared/ui/confirmStore'
import { showToast } from '../../shared/ui/toastStore'

/** 프로젝트 상태를 다시 읽는 간격. */
const POLL_MS = 4_000

interface ProjectsState {
  list: ProjectSummary[]
  loaded: boolean
  error: string | null
  refresh: () => Promise<void>
  /** 서버를 기다리지 않고 바뀐 프로젝트를 먼저 반영한다. */
  put: (project: Project) => void
  remove: (id: string) => void
}

export const useProjects = create<ProjectsState>((set) => ({
  list: [],
  loaded: false,
  error: null,
  refresh: () =>
    getJson<ProjectSummary[]>('/api/projects').then(
      (list) => set({ list, loaded: true, error: null }),
      (cause: unknown) => set({ error: `프로젝트를 불러올 수 없습니다: ${String(cause)}` }),
    ),
  put: (project) =>
    set((state) => {
      const exists = state.list.some((item) => item.project.id === project.id)
      const list = exists
        ? state.list.map((item) =>
            item.project.id === project.id
              ? item.project.coordinator !== project.coordinator
                ? { ...item, project, coordinator_running: false, question: null, waiting: 0 }
                : { ...item, project }
              : item,
          )
        : [{ project, running: 0, queued: 0, coordinator_running: false, activity: null, question: null, waiting: 0, last_title: null, last_at: null }, ...state.list]
      return { list }
    }),
  remove: (id) => set((state) => ({ list: state.list.filter((item) => item.project.id !== id) })),
}))

/** 화면 틀에서 한 번 부른다: 프로젝트 목록을 읽고 계속 새로 고친다. */
export function useProjectPolling(): void {
  useEffect(() => {
    const refresh = useProjects.getState().refresh
    void refresh()
    const timer = window.setInterval(() => void refresh(), POLL_MS)
    return () => window.clearInterval(timer)
  }, [])
}

export function useProject(id: string): ProjectSummary | null {
  return useProjects((state) => state.list.find((item) => item.project.id === id) ?? null)
}

const COLORS = ['#9db4ff', '#c7a6ff', '#8fd6a8', '#e8a3a3', '#7fd1d9', '#d9c27f']

/** 프로젝트 색. 사용자가 고른 색, 없으면 id로 정한 색(기본 프로젝트는 회색). */
export function projectColor(project: Pick<Project, 'id' | 'is_default' | 'color'>): string {
  if (project.color) return project.color
  if (project.is_default) return 'var(--muted)'
  let hash = 0
  for (const char of project.id) hash = (hash * 31 + char.charCodeAt(0)) >>> 0
  return COLORS[hash % COLORS.length]
}

export type StatusTone = 'wait' | 'run' | 'idle'

/** 프로젝트 줄 아래 한 줄 상태: 답을 기다리는 질문, 진행 중인 일, 마지막으로 끝난 일 순. */
export function projectStatus(summary: ProjectSummary): { tone: StatusTone; text: string } {
  if (summary.question) return { tone: 'wait', text: summary.question }
  if (summary.running > 0) {
    const head = summary.running > 1 ? `진행 ${summary.running}` : '진행 중'
    return { tone: 'run', text: summary.activity ? `${head} · ${summary.activity}` : head }
  }
  if (summary.coordinator_running) return { tone: 'run', text: '답 쓰는 중' }
  if (summary.queued > 0) return { tone: 'idle', text: `대기 ${summary.queued}` }
  return { tone: 'idle', text: summary.last_title ?? (summary.last_at ? '' : '아직 대화 없음') }
}

/** 확인 후 코디네이터 대화만 비우고 새 코디네이터 세션으로 교체한다. */
export async function clearCoordinator(project: Pick<Project, 'id' | 'name'>): Promise<Project | null> {
  const confirmed = await confirmDialog(
    `"${project.name}"의 코디네이터 대화를 비울까요? 대화 내용만 지워지고 프로젝트 지침·메모리·스레드·아티팩트는 그대로 남습니다.`,
    '대화 비우기',
  )
  if (!confirmed) return null
  try {
    const updated = await postJson<Project>(`/api/projects/${project.id}/coordinator/clear`)
    if (!updated) return null
    useProjects.getState().put(updated)
    void useProjects.getState().refresh()
    showToast('코디네이터 대화를 비웠습니다.')
    return updated
  } catch (cause) {
    showToast(`대화를 비우지 못했습니다: ${String(cause)}`, 'error')
    return null
  }
}

/** 답을 기다리는 프로젝트가 있는지. */
export function useWaiting(): boolean {
  return useProjects((state) => state.list.some((item) => (item.waiting ?? 0) > 0 || !!item.question))
}
