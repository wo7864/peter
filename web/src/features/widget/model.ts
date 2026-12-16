import { daysLeft, type Overview } from '../jobs/model'

/** `/api/widget`: 답을 기다리거나 진행 중인 대화. */
export interface GlanceItem {
  session: string
  project: string
  /** 스레드 제목. 코디네이터면 없다. */
  title: string | null
  question: string | null
  options: string[]
  running: boolean
  activity: string | null
  since: number | null
}

/** `/api/widget/replies/{id}`: 위젯에서 시킨 일의 답. */
export interface Reply {
  running: boolean
  activity: string | null
  text: string
}

/** 마감이 이 날수 안이면 알린다. */
const CLOSING_DAYS = 3

/** 곧 마감하는 후보 수. */
export function closingSoon(jobs: Pick<Overview, 'applications' | 'today'>): number {
  return jobs.applications.filter((item) => {
    const left = daysLeft(item.deadline, jobs.today)
    return item.status === 'candidate' && left !== null && left >= 0 && left <= CLOSING_DAYS
  }).length
}

/** 시작한 뒤 지난 시간: `방금`, `4분`, `1시간 5분`. */
export function elapsed(since: number | null, now: number): string {
  if (since === null) return ''
  const minutes = Math.floor((now - since) / 60_000)
  if (minutes < 1) return '방금'
  if (minutes < 60) return `${minutes}분`
  return minutes % 60 === 0 ? `${minutes / 60}시간` : `${Math.floor(minutes / 60)}시간 ${minutes % 60}분`
}

/** 답을 작은 창에 맞는 글로: 카드·코드 블록은 빼고 마크다운 기호를 지운다. */
export function plainReply(text: string): string {
  const plain = text
    .replace(/```[\s\S]*?(```|$)/g, '')
    .replace(/^\s{0,3}#{1,6}\s+/gm, '')
    .replace(/\*\*([^*]+)\*\*/g, '$1')
    .replace(/`([^`]+)`/g, '$1')
    .replace(/\n{3,}/g, '\n\n')
    .trim()
  return plain || '답은 큰 창에서 볼 수 있어요.'
}
