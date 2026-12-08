/** 폴더 경로의 마지막 이름. 경로가 없으면 `null`. */
export function folderName(path: string | null): string | null {
  if (!path) return null
  const parts = path.split(/[\\/]+/).filter(Boolean)
  return parts.at(-1) ?? path
}

/** 오늘이면 시각만, 아니면 월/일과 시각. */
export function sessionTime(createdAt: number, now: Date = new Date()): string {
  const date = new Date(createdAt)
  const time = date.toLocaleTimeString('ko-KR', { hour: '2-digit', minute: '2-digit' })
  if (date.toDateString() === now.toDateString()) return time
  return `${date.getMonth() + 1}/${date.getDate()} ${time}`
}
