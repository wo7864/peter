import type { ScheduleInfo } from '../../shared/types/ScheduleInfo'
import { sessionTime } from '../sessions/model'

/** `240` → "4시간마다", `90` → "1시간 30분마다". */
export function intervalLabel(minutes: number): string {
  const hours = Math.floor(minutes / 60)
  const rest = minutes % 60
  if (hours === 0) return `${rest}분마다`
  return rest === 0 ? `${hours}시간마다` : `${hours}시간 ${rest}분마다`
}

/** 목록 한 줄에 붙이는 상태: 진행 중, 꺼짐, 다음 실행 시각. */
export function scheduleStatus(schedule: ScheduleInfo, now: Date = new Date()): string {
  if (schedule.running) return '실행 중'
  if (!schedule.enabled) return '꺼짐'
  if (schedule.next_run_at <= now.getTime()) return '곧 실행'
  return `다음 ${sessionTime(schedule.next_run_at, now)}`
}
