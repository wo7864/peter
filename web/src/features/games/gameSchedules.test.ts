import { describe, expect, it } from 'vitest'
import { gamePlayState, gameSchedules } from './gameSchedules'

describe('gamePlayState', () => {
  it('maps enabled/running combinations to clear Korean states', () => {
    expect(gamePlayState({ enabled: true, running: true })).toEqual({
      phase: 'running',
      label: '진행 중',
      active: true,
    })
    expect(gamePlayState({ enabled: false, running: true })).toEqual({
      phase: 'pausing',
      label: '일시정지 중…',
      active: true,
    })
    expect(gamePlayState({ enabled: true, running: false })).toEqual({
      phase: 'waiting',
      label: '자동 진행 켜짐',
      active: true,
    })
    expect(gamePlayState({ enabled: false, running: false })).toEqual({
      phase: 'paused',
      label: '일시정지',
      active: false,
    })
  })
})

describe('gameSchedules', () => {
  it('filters schedules mentioning any tool in the game toolset', () => {
    const schedules = [
      {
        id: '1',
        name: 'RPG',
        prompt: 'irpg_status로 화면 확인 후 진행해',
        interval_minutes: 1,
        daily_at: null,
        enabled: false,
        created_at: 0,
        next_run_at: 0,
        last_run_at: null,
        last_session_id: null,
        running: false,
      },
      {
        id: '2',
        name: '메일',
        prompt: 'gmail_search 확인',
        interval_minutes: 60,
        daily_at: null,
        enabled: false,
        created_at: 0,
        next_run_at: 0,
        last_run_at: null,
        last_session_id: null,
        running: false,
      },
    ]
    const toolset = {
      id: 'inflation_rpg',
      title: '인플레이션 RPG',
      description: '',
      instructions: null,
      game: 'inflation-rpg',
      tools: [{ name: 'irpg_status', description: '', input_schema: {}, observe: true }],
    }
    expect(gameSchedules(schedules, toolset).map((s) => s.id)).toEqual(['1'])
  })
})
