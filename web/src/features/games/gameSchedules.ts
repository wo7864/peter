import type { ScheduleInfo } from '../../shared/types/ScheduleInfo'
import type { ToolsetInfo } from '../../shared/types/ToolsetInfo'

/** 이 게임의 도구를 부르라고 지시하는 예약. 예약에는 게임 표시가 없어 지시문으로 고른다. */
export function gameSchedules(schedules: ScheduleInfo[], toolset: ToolsetInfo | undefined): ScheduleInfo[] {
  const tools = toolset?.tools.map((tool) => tool.name) ?? []
  return schedules.filter((schedule) => tools.some((name) => schedule.prompt.includes(name)))
}

export type GamePlayPhase = 'running' | 'pausing' | 'waiting' | 'paused'

export function gamePlayState(schedule: Pick<ScheduleInfo, 'enabled' | 'running'>): {
  phase: GamePlayPhase
  label: string
  active: boolean
} {
  if (schedule.enabled && schedule.running) {
    return { phase: 'running', label: '진행 중', active: true }
  }
  if (!schedule.enabled && schedule.running) {
    return { phase: 'pausing', label: '일시정지 중…', active: true }
  }
  if (schedule.enabled) {
    return { phase: 'waiting', label: '자동 진행 켜짐', active: true }
  }
  return { phase: 'paused', label: '일시정지', active: false }
}
