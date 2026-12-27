import { useEffect } from 'react'
import { onPushOpen } from '../../shared/platform/push'
import { getJson } from '../../shared/api/http'
import type { SessionInfo } from '../../shared/types/SessionInfo'
import { showToast } from '../../shared/ui/toastStore'
import { useProjects } from '../projects/useProjects'
import { useLayout, type PaneTab } from './layout'

export function threadTab(session: string, title: string | null): PaneTab {
  return { id: `thread-${session}`, title: title ?? '스레드', kind: { type: 'thread', session } }
}

/**
 * 대화를 찾아 띄운다(알림·예약·일정이 연 대화). 그 프로젝트로 화면을 바꾸고, 스레드면 대화 옆에 붙여 연다.
 * 막 만든 대화는 아직 프로젝트에 들어가기 전일 수 있어 목록을 다시 읽는다.
 */
export async function openSession(id: string): Promise<void> {
  const session = await findSession(id)
  if (session) openLocatedSession(session)
}

export type LocatedSession = SessionInfo & { project: string }

export function openLocatedSession(session: LocatedSession): void {
  // Peter 총책임자 프로젝트는 목록에 없다. 그 대화(Peter 대화·작업자)는 Peter 화면에서 본다.
  if (!useProjects.getState().list.some((item) => item.project.id === session.project)) {
    window.location.hash = '#peter'
    return
  }
  const layout = useLayout.getState()
  layout.openProject(session.project)
  if (session.role !== 'coordinator') layout.openTab(session.project, threadTab(session.id, session.title))
}

/** 대화와 그 프로젝트를 찾는다. 못 찾으면 알리고 `null`. */
export async function findSession(id: string): Promise<LocatedSession | null> {
  try {
    const sessions = await getJson<SessionInfo[]>('/api/sessions')
    const session = sessions.find((item) => item.id === id)
    await useProjects.getState().refresh()
    if (session?.project) return { ...session, project: session.project }
    showToast('대화를 아직 찾을 수 없습니다. 잠시 뒤 다시 열어 보세요.', 'error')
  } catch (cause) {
    showToast(`대화를 열 수 없습니다: ${String(cause)}`, 'error')
  }
  return null
}

/** 알림이 연 주소(`/?session=<id>`)의 세션. */
export function sessionFromUrl(url: string): string | null {
  try {
    return new URL(url, 'https://peter.invalid').searchParams.get('session')
  } catch {
    return null
  }
}

/**
 * 알림으로 들어온 대화를 연다: 처음 연 주소의 `session` 값과, 이미 열린 앱으로 돌아온 푸시 알림.
 * 주소의 값은 새로 고침 때 다시 열리지 않게 지운다.
 */
export function useSessionLinks(open: (id: string) => void): void {
  useEffect(() => {
    const fromUrl = sessionFromUrl(window.location.href)
    if (fromUrl) {
      const url = new URL(window.location.href)
      url.searchParams.delete('session')
      window.history.replaceState(window.history.state, '', url.pathname + url.search + url.hash)
      open(fromUrl)
    }
    return onPushOpen((url) => {
      const id = sessionFromUrl(url)
      if (id) open(id)
    })
    // 처음 한 번만 건다.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])
}
