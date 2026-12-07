import type { SessionInfo } from '../../shared/types/SessionInfo'

/** 열 세션: 저장해 둔 세션이 목록에 있으면 그것, 없으면 가장 최근 세션. 목록이 비었으면 `null`(새로 만든다). */
export function pickSession(list: SessionInfo[], stored: string | null): string | null {
  if (stored && list.some((session) => session.id === stored)) return stored
  return list[0]?.id ?? null
}

/** 세션을 지운 뒤의 목록과, 지운 세션이 열려 있었다면 대신 열 세션. */
export function afterDelete(
  list: SessionInfo[],
  deleted: string,
  current: string | null,
): { list: SessionInfo[]; current: string | null } {
  const rest = list.filter((session) => session.id !== deleted)
  return { list: rest, current: current === deleted ? (rest[0]?.id ?? null) : current }
}

/** 작업 폴더 경로의 마지막 이름. 작업 폴더가 없으면 `null`. */
/** 목록에 보일 작업 위치: 폴더 이름, 세션 전용 워크트리면 저장소 이름과 브랜치. */
export function placeLabel(session: Pick<SessionInfo, 'work_dir' | 'repo' | 'branch'>): string | null {
  const folder = folderName(session.repo ?? session.work_dir)
  if (!folder) return null
  return session.branch ? `📁 ${folder} · ${session.branch}` : `📁 ${folder}`
}

export function folderName(workDir: string | null): string | null {
  if (!workDir) return null
  const parts = workDir.split(/[\\/]+/).filter(Boolean)
  return parts.at(-1) ?? workDir
}

export function sessionTitle(session: SessionInfo): string {
  return session.title ?? '새 대화'
}

/** 오늘이면 시각만, 아니면 월/일과 시각. */
export function sessionTime(createdAt: number, now: Date = new Date()): string {
  const date = new Date(createdAt)
  const time = date.toLocaleTimeString('ko-KR', { hour: '2-digit', minute: '2-digit' })
  if (date.toDateString() === now.toDateString()) return time
  return `${date.getMonth() + 1}/${date.getDate()} ${time}`
}
