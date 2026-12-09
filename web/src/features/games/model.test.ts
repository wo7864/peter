import { describe, expect, it } from 'vitest'
import type { PlaySession } from '../../shared/types/PlaySession'
import {
  axisTicks,
  buildTimeline,
  chartPoints,
  defeatedBosses,
  endingProgress,
  estimateRunTimes,
  failureReasons,
  filterTimeline,
  levelSummary,
  parseHealSummary,
  parseRuns,
  plateauSpan,
} from './model'
import type { IncidentHistoryView } from './selfHeal'

const JOURNAL = [
  '# 진행 기록',
  '목표: 보스 28 격파',
  '',
  '판 1 종료: 최종 Lv 120, 총 3,200G, 0패.',
  '',
  '판 2 시작: Lv 1',
  '',
  '판 2 종료: 최종 Lv 829, 총 12000G. 보스 0 격파. 다음 판은 보스 1 격파 노림.',
  '',
  '판 3 마무리: 최종 레벨 약 829, 1패.',
  '',
  '판 4 상점 중단: Lv 10',
].join('\n')

const heal = (over: Partial<IncidentHistoryView>): IncidentHistoryView => ({
  id: 'h1',
  key: 'k',
  tier: 'tier2',
  status: 'rolled_back',
  summary: 'agy 시간 초과로 개선 세션이 끝났습니다.',
  created_at_ms: 1000,
  ...over,
})

const session = (over: Partial<PlaySession>): PlaySession => ({
  id: 's1' as PlaySession['id'],
  title: null,
  created_at: 5000,
  running: false,
  scheduled: true,
  tool_calls: 10,
  game_calls: 4,
  result: '판 종료',
  ...over,
})

describe('parseRuns', () => {
  it('끝난 판의 레벨·골드·보스를 읽고 시작·중단 줄과 계획 문장은 뺀다', () => {
    expect(parseRuns(JOURNAL)).toEqual([
      { run: 1, level: 120, gold: 3200, bosses: [] },
      { run: 2, level: 829, gold: 12000, bosses: [0] },
      { run: 3, level: 829, gold: null, bosses: [] },
    ])
  })

  it('같은 판이 여러 줄이면 마지막 줄이 이긴다', () => {
    const runs = parseRuns('판 5 종료: Lv 10\n판 5 마무리: Lv 99')
    expect(runs).toEqual([{ run: 5, level: 99, gold: null, bosses: [] }])
  })

  it('보스 번호는 격파 앞에서만 센다', () => {
    expect(defeatedBosses('보스 0 격파, 보스 3 도전 실패. 다음 판 보스 4 격파')).toEqual([0])
  })
})

describe('chartPoints', () => {
  const runs = parseRuns(JOURNAL)

  it('보스는 boss, 롤백된 판은 heal, 나머지는 normal', () => {
    const points = chartPoints(runs, [heal({ metrics_before: { latest_run_number: 3 } as never })])
    expect(points.map((point) => [point.run, point.kind])).toEqual([
      [1, 'normal'],
      [2, 'boss'],
      [3, 'heal'],
    ])
  })

  it('해결된 자기개선은 마커로 표시하지 않고, 판 번호가 없으면 마지막 판에 붙인다', () => {
    expect(chartPoints(runs, [heal({ status: 'resolved' })]).some((point) => point.kind === 'heal')).toBe(false)
    expect(chartPoints(runs, [heal({})]).at(-1)?.kind).toBe('heal')
  })

  it('정체 구간과 요약, 눈금', () => {
    const points = [120, 260, 829, 829, 835, 1065].map((level, index) => ({ run: index + 1, level, kind: 'normal' as const }))
    expect(plateauSpan(points)).toEqual([2, 4])
    expect(plateauSpan(points.slice(0, 3))).toBeNull()
    expect(levelSummary(points)).toEqual({ avg: (829 + 835 + 1065) / 3, delta: (829 + 835 + 1065) / 3 - (120 + 260 + 829) / 3 })
    expect(levelSummary([])).toBeNull()
    expect(axisTicks(3000)).toEqual([0, 1000, 2000, 3000, 4000].slice(0, axisTicks(3000).length))
    expect(axisTicks(3000)[0]).toBe(0)
    expect(axisTicks(3000).at(-1)).toBeGreaterThanOrEqual(3000)
  })
})

describe('parseHealSummary / failureReasons', () => {
  it('원인·조치·다음 라벨을 나눈다', () => {
    expect(parseHealSummary('원인: 호출 취소됨 조치: 전략 롤백 다음: 서킷 해제')).toEqual({
      cause: '호출 취소됨',
      action: '전략 롤백',
      next: '서킷 해제',
    })
  })

  it('라벨이 없으면 첫 문장을 원인으로 쓴다', () => {
    expect(parseHealSummary('시간이 초과됐다. 그래서 롤백했다.')).toEqual({ cause: '시간이 초과됐다.', action: '', next: '' })
  })

  it('롤백된 시도만 원인별로 센다', () => {
    const history = [
      heal({ id: 'a' }),
      heal({ id: 'b', summary: 'Maintainer 5분 한도 초과' }),
      heal({ id: 'c', summary: 'irpg_fight 호출이 취소됨' }),
      heal({ id: 'd', status: 'resolved', summary: '시간 초과였으나 해결' }),
      heal({ id: 'e', summary: '알 수 없는 이유' }),
    ]
    expect(failureReasons(history)).toEqual([
      { label: '시간 초과', count: 2 },
      { label: '도구 호출 취소', count: 1 },
      { label: '기타', count: 1 },
    ])
  })
})

describe('buildTimeline', () => {
  it('진행 기록·세션·자기개선을 시간순(최신 먼저)으로 합치고 필터한다', () => {
    const history = [
      heal({ id: 'x', created_at_ms: 2000, metrics_before: { latest_run_number: 2, avg_level: 829 } as never }),
      heal({ id: 'y', created_at_ms: 4000, metrics_before: { latest_run_number: 3, avg_level: 829 } as never }),
    ]
    const items = buildTimeline({ journal: JOURNAL, sessions: [session({ created_at: 9000 })], history })
    expect(items[0]).toMatchObject({ kind: 'play', sessionId: 's1', at: 9000 })
    const kinds = items.map((item) => item.kind)
    expect(kinds).toContain('boss')
    expect(kinds.filter((kind) => kind === 'heal')).toHaveLength(2)
    // 판 2·3 기준점으로 판 사이 시각이 보간된다.
    const run3 = items.find((item) => item.run === 3 && item.kind === 'play')
    expect(run3?.at).toBe(4000)
    expect(items.findIndex((item) => item.id === 'heal-y')).toBeLessThan(items.findIndex((item) => item.id === 'heal-x'))
    expect(filterTimeline(items, 'boss').every((item) => item.kind === 'boss')).toBe(true)
    expect(filterTimeline(items, 'all')).toBe(items)
    const rolled = items.find((item) => item.id === 'heal-x')
    expect(rolled?.badge).toEqual({ tone: 'err', text: '롤백' })
  })

  it('기준점이 없으면 최근 세션 시각을 최신 판부터 붙이고 남는 판은 맨 아래', () => {
    const times = estimateRunTimes([1, 2, 3], [], [900, 700])
    expect([...times.entries()]).toEqual([
      [3, 900],
      [2, 700],
    ])
    const items = buildTimeline({ journal: JOURNAL, sessions: [session({ created_at: 900 }), session({ id: 's2' as never, created_at: 700 })], history: [] })
    expect(items.at(-1)?.at).toBeNull()
  })
})

describe('endingProgress', () => {
  it('진행 기록의 표시 글로 이룬 단계와 다음 목표를 구한다', () => {
    const milestones = [
      { title: '보스 0', detail: '맵 1', marks: ['보스 0 격파'] },
      { title: '보스 1', detail: '맵 3', marks: ['보스 1 격파'] },
    ]
    expect(endingProgress(milestones, '판 2 종료: 보스 0 격파')).toEqual({ flags: [true, false], done: 1, next: milestones[1] })
    expect(endingProgress(milestones, '판 3 종료: 보스 0 격파, 보스 1 격파').next).toBeNull()
  })
})
