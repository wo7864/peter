// 게임존 한 페이지가 쓰는 순수 계산: 판별 성장 지점, 성장 곡선 표시, 기록 병합, 실패 원인 집계.
import type { Milestone } from '../../shared/types/Milestone'
import type { PlaySession } from '../../shared/types/PlaySession'
import { milestoneDone, parseJournal, type JournalEntry } from './journal'
import type { IncidentHistoryView } from './selfHeal'

// ── 판별 지표 (server/self-heal 의 parse_journal_runs 와 같은 규칙) ──

export interface RunPoint {
  run: number
  level: number | null
  gold: number | null
  bosses: number[]
}

const leadingNumber = (text: string): number | null => {
  const match = /^[\d,]+/.exec(text.trimStart())
  if (!match) return null
  const digits = match[0].replace(/,/g, '')
  return digits ? Number(digits) : null
}

function extractLevel(line: string): number | null {
  for (const token of ['Lv ', '최종 레벨 약 ', '최종 레벨 ', '레벨 약 ']) {
    const at = line.indexOf(token)
    if (at >= 0) {
      const level = leadingNumber(line.slice(at + token.length))
      if (level !== null) return level
    }
  }
  return null
}

function goldToken(token: string): number | null {
  const match = /^([\d,]+)G$/.exec(token)
  return match ? Number(match[1].replace(/,/g, '')) : null
}

function extractGold(line: string): number | null {
  const total = line.indexOf('총 ')
  if (total >= 0) {
    const first = line.slice(total + 2).trimStart().split(/\s/)[0] ?? ''
    const gold = goldToken(first.replace(/[.,]+$/, ''))
    if (gold !== null) return gold
  }
  const sentence = line.split('.')[0] ?? line
  for (const token of sentence.split(/[\s·]+/)) {
    const gold = goldToken(token.replace(/^[([]+|[)\],]+$/g, ''))
    if (gold !== null) return gold
  }
  return null
}

/** `보스 N 격파`로 적힌 보스 번호. `다음 판…` 뒤의 계획은 뺀다. */
export function defeatedBosses(text: string): number[] {
  const factual = text.split('다음 판')[0] ?? text
  const found = new Set<number>()
  for (const match of factual.matchAll(/보스\s*(\d+)\s*격파/g)) found.add(Number(match[1]))
  return [...found].sort((a, b) => a - b)
}

/** 진행 기록 원문에서 끝난 판의 레벨·골드·격파 보스를 판 번호 순으로 읽는다. 같은 판이 여러 줄이면 마지막 줄이 이긴다. */
export function parseRuns(text: string): RunPoint[] {
  const byRun = new Map<number, RunPoint>()
  for (const raw of text.replace(/\r\n/g, '\n').split('\n').map((line) => line.trim())) {
    if (!raw || /^(#|목표:|개발자 메모|정정\(|-)/.test(raw) || !raw.startsWith('판 ')) continue
    const rest = raw.slice(2)
    const run = leadingNumber(rest)
    if (run === null) continue
    const header = [...rest].slice(0, 28).join('')
    if (/시작|중단|진행:/.test(header)) continue
    if (!(/종료|마무리/.test(header) || raw.includes('최종 Lv') || raw.includes('BP 0'))) continue
    byRun.set(run, { run, level: extractLevel(raw), gold: extractGold(raw), bosses: defeatedBosses(raw) })
  }
  return [...byRun.values()].sort((a, b) => a.run - b.run)
}

// ── 자기개선 기록 ──

export type Tone = 'ok' | 'wait' | 'err' | 'run' | 'neutral'

export function categoryLabel(category?: string): string {
  switch (category) {
    case 'plateau':
      return '성장 정체'
    case 'bottleneck':
      return '병목'
    case 'agent_requested':
      return '자율 요청'
    case 'stall':
      return '진행 중단'
    case 'manual':
      return '수동'
    default:
      return '오류'
  }
}

const ROLLBACK = new Set(['rolled_back', 'circuit_open', 'failed'])
export const isRollback = (status: string) => ROLLBACK.has(status)

export function healBadge(status: string): { tone: Tone; text: string } {
  switch (status) {
    case 'rolled_back':
      return { tone: 'err', text: '롤백' }
    case 'circuit_open':
      return { tone: 'err', text: '서킷 열림' }
    case 'failed':
      return { tone: 'err', text: '실패' }
    case 'resolved':
      return { tone: 'ok', text: '완료' }
    case 'verifying':
      return { tone: 'run', text: '검증 중' }
    default:
      return { tone: 'neutral', text: '진단 중' }
  }
}

/** `원인: … 조치: … 다음: …` 형식의 요약을 나눈다. 라벨이 없으면 첫 문장만 원인으로 본다. */
export function parseHealSummary(summary: string): { cause: string; action: string; next: string } {
  const text = summary.replace(/\s+/g, ' ').trim()
  const grab = (label: string, others: string[]): string => {
    const start = text.indexOf(`${label}:`)
    if (start < 0) return ''
    const body = text.slice(start + label.length + 1)
    const ends = others.map((other) => body.indexOf(`${other}:`)).filter((index) => index >= 0)
    return (ends.length ? body.slice(0, Math.min(...ends)) : body).trim()
  }
  const cause = grab('원인', ['조치', '다음'])
  const action = grab('조치', ['원인', '다음'])
  const next = grab('다음', ['원인', '조치'])
  if (cause || action || next) return { cause, action, next }
  const sentence = /^.*?[.。!?](?=\s|$)/.exec(text)?.[0] ?? text
  return { cause: sentence, action: '', next: '' }
}

export const truncate = (text: string, max: number): string =>
  [...text].length > max ? `${[...text].slice(0, max - 1).join('')}…` : text

const REASONS: [RegExp, string][] = [
  [/시간\s*초과|time(d)?\s*out|5분/i, '시간 초과'],
  [/취소|cancel/i, '도구 호출 취소'],
  [/화면.{0,8}(열기|열지|못)|열기 실패/, '화면 열기 실패'],
  [/ANR|응답 없음|무응답/, '앱 응답 없음'],
  [/검증/, '검증 실패'],
]

export function failureReason(item: Pick<IncidentHistoryView, 'summary' | 'changes'>): string {
  const text = `${item.summary} ${(item.changes ?? []).join(' ')}`
  return REASONS.find(([pattern]) => pattern.test(text))?.[1] ?? '기타'
}

/** 실패한 시도를 원인별로 센다. 많은 순. */
export function failureReasons(history: IncidentHistoryView[]): { label: string; count: number }[] {
  const counts = new Map<string, number>()
  for (const item of history) {
    if (!isRollback(item.status)) continue
    const label = failureReason(item)
    counts.set(label, (counts.get(label) ?? 0) + 1)
  }
  return [...counts.entries()].map(([label, count]) => ({ label, count })).sort((a, b) => b.count - a.count)
}

const levelText = (value: number) => Math.round(value).toLocaleString('ko-KR')

function healDelta(item: IncidentHistoryView): string | undefined {
  const before = item.metrics_before
  const after = item.metrics_after
  if (before && after) return `Lv ${levelText(before.avg_level)} → ${levelText(after.avg_level)}`
  if (before) return `기준선 Lv ${levelText(before.avg_level)}`
  return undefined
}

// ── 성장 곡선 ──

export type MarkerKind = 'boss' | 'heal' | 'normal'

export interface ChartPoint {
  run: number
  level: number
  kind: MarkerKind
}

/** 롤백된 자기개선이 가리키는 판. 판 번호가 없으면 가장 최근 판. */
function healRun(item: IncidentHistoryView, runs: RunPoint[]): number | null {
  const run = item.metrics_after?.latest_run_number || item.metrics_before?.latest_run_number
  if (run) return runs.some((point) => point.run === run) ? run : (runs.filter((point) => point.run <= run).at(-1)?.run ?? null)
  return runs.at(-1)?.run ?? null
}

/** 레벨을 읽은 판마다 한 점. 롤백이 있으면 heal, 보스를 이겼으면 boss, 아니면 normal. */
export function chartPoints(runs: RunPoint[], history: IncidentHistoryView[]): ChartPoint[] {
  const healRuns = new Set(
    history
      .filter((item) => isRollback(item.status))
      .map((item) => healRun(item, runs))
      .filter((run): run is number => run !== null),
  )
  return runs
    .filter((point): point is RunPoint & { level: number } => point.level !== null)
    .map((point) => ({
      run: point.run,
      level: point.level,
      kind: healRuns.has(point.run) ? 'heal' : point.bosses.length > 0 ? 'boss' : 'normal',
    }))
}

/** 레벨이 거의 오르지 않은 3판 이상의 가장 긴 구간(점 번호 범위). */
export function plateauSpan(points: ChartPoint[]): [number, number] | null {
  let best: [number, number] | null = null
  for (let start = 0; start < points.length; start += 1) {
    let end = start
    const base = points[start].level
    while (end + 1 < points.length && Math.abs(points[end + 1].level - base) <= base * 0.05) end += 1
    if (end - start >= 2 && (!best || end - start > best[1] - best[0])) best = [start, end]
  }
  return best
}

/** 축 눈금: 0부터 최댓값을 덮는 1·2·5 배수 4칸. */
export function axisTicks(max: number): number[] {
  const safe = Math.max(max, 1)
  const raw = safe / 4
  const power = 10 ** Math.floor(Math.log10(raw))
  const step = [1, 2, 5, 10].map((m) => m * power).find((s) => s >= raw) ?? power * 10
  const ticks: number[] = []
  for (let value = 0; value < safe + step; value += step) ticks.push(value)
  return ticks
}

export function levelSummary(points: ChartPoint[]): { avg: number; delta: number | null } | null {
  if (points.length === 0) return null
  const mean = (list: ChartPoint[]) => list.reduce((sum, point) => sum + point.level, 0) / list.length
  const recent = points.slice(-3)
  const before = points.slice(-6, -3)
  const avg = mean(recent)
  return { avg, delta: before.length ? avg - mean(before) : null }
}

export function endingProgress(
  milestones: Milestone[],
  journal: string,
): { flags: boolean[]; done: number; next: Milestone | null } {
  const flags = milestones.map((milestone) => milestoneDone(journal, milestone))
  const index = flags.indexOf(false)
  return { flags, done: flags.filter(Boolean).length, next: index >= 0 ? milestones[index] : null }
}

// ── 기록 병합 ──

export type TimelineKind = 'play' | 'heal' | 'boss'
export type TimelineFilter = 'all' | TimelineKind

export interface TimelineItem {
  id: string
  kind: TimelineKind
  /** Unix ms. 진행 기록 항목은 시각이 없어 추정한 값이라 approx가 true다. */
  at: number | null
  approx: boolean
  run: number | null
  title: string
  subtitle: string
  /** 줄이지 않은 원문(펼치면 보인다). */
  detail?: string
  badge: { tone: Tone; text: string }
  delta?: string
  sessionId?: string
}

/**
 * 진행 기록 항목에는 시각이 없다. 자기개선 기록(판 번호 + 시각)을 기준점으로 삼아 사이는 선형으로,
 * 기준점이 없으면 최근 세션 시각을 최신 판부터 차례로 붙여 추정한다. 못 구하면 빈 칸이다.
 */
export function estimateRunTimes(
  runs: number[],
  history: IncidentHistoryView[],
  sessionTimes: number[],
): Map<number, number> {
  const anchors = history
    .map((item) => ({
      run: item.metrics_after?.latest_run_number || item.metrics_before?.latest_run_number || 0,
      at: item.created_at_ms,
    }))
    .filter((anchor) => anchor.run > 0)
    .sort((a, b) => a.run - b.run)
  const out = new Map<number, number>()
  if (anchors.length >= 2) {
    const first = anchors[0]
    const last = anchors[anchors.length - 1]
    const perRun = last.run > first.run ? (last.at - first.at) / (last.run - first.run) : 0
    for (const run of runs) {
      const exact = anchors.find((anchor) => anchor.run === run)
      if (exact) out.set(run, exact.at)
      else if (run < first.run) out.set(run, first.at - (first.run - run) * perRun)
      else if (run > last.run) out.set(run, last.at + (run - last.run) * perRun)
      else {
        const upper = anchors.find((anchor) => anchor.run > run) ?? last
        const lower = [...anchors].reverse().find((anchor) => anchor.run < run) ?? first
        const span = upper.run - lower.run
        out.set(run, span > 0 ? lower.at + ((run - lower.run) / span) * (upper.at - lower.at) : lower.at)
      }
    }
    return out
  }
  const newestFirst = [...runs].sort((a, b) => b - a)
  const times = [...sessionTimes].sort((a, b) => b - a)
  newestFirst.forEach((run, index) => {
    if (times[index] !== undefined) out.set(run, times[index])
  })
  return out
}

function journalItem(
  entry: JournalEntry,
  index: number,
  runs: Map<number, RunPoint>,
  times: Map<number, number>,
): TimelineItem | null {
  if (entry.run === null) return null
  const text = [entry.title, ...entry.lines].join(' ')
  const bosses = defeatedBosses(text)
  const point = runs.get(entry.run)
  const stalled = /중단|실패/.test(entry.title)
  const ongoing = /시작|진행:/.test(entry.title)
  const [first = '', ...more] = entry.lines
  const at = times.get(entry.run) ?? null
  const base = {
    id: `journal-${entry.run}-${index}`,
    at,
    approx: true,
    run: entry.run,
    detail: more.length > 0 || [...first].length > 90 ? entry.lines.join('\n') : undefined,
  }
  if (bosses.length > 0) {
    return {
      ...base,
      kind: 'boss',
      title: `보스 ${bosses.join('·')} 격파 (${entry.run}판)`,
      subtitle: truncate(first, 90),
      badge: { tone: 'ok', text: `보스 ${bosses.at(-1)}` },
      delta: point?.level != null ? `Lv ${point.level.toLocaleString('ko-KR')}` : undefined,
    }
  }
  return {
    ...base,
    kind: 'play',
    title: entry.title,
    subtitle: truncate(first, 90),
    badge: stalled ? { tone: 'wait', text: '중단' } : ongoing ? { tone: 'neutral', text: '진행' } : { tone: 'ok', text: '완료' },
    delta: point?.level != null ? `Lv ${point.level.toLocaleString('ko-KR')}` : undefined,
  }
}

function sessionItem(session: PlaySession): TimelineItem {
  const title = session.title?.trim() || (session.scheduled ? '예약 실행' : '직접 지시')
  return {
    id: `session-${session.id}`,
    kind: 'play',
    at: session.created_at,
    approx: false,
    run: null,
    title: truncate(title, 60),
    subtitle: session.running ? '진행 중…' : truncate(session.result ?? '답 없음', 90),
    badge: session.running ? { tone: 'run', text: '진행 중' } : { tone: 'neutral', text: '세션' },
    delta: `게임 도구 ${session.game_calls}회`,
    sessionId: session.id,
  }
}

function healItem(item: IncidentHistoryView, runs: RunPoint[]): TimelineItem {
  const parts = parseHealSummary(item.summary)
  return {
    id: `heal-${item.id}`,
    kind: 'heal',
    at: item.created_at_ms,
    approx: false,
    run: healRun(item, runs),
    title: `${categoryLabel(item.category)} · ${truncate(parts.cause || item.summary, 48)}`,
    subtitle: truncate(parts.action || item.changes?.[0] || (item.tier ? `Tier ${item.tier}` : ''), 90),
    detail: item.summary,
    badge: healBadge(item.status),
    delta: healDelta(item),
  }
}

/** 진행 기록·플레이 세션·자기개선 기록을 한 줄기로 합친다. 최근 것이 먼저. */
export function buildTimeline(input: {
  journal: string
  sessions: PlaySession[]
  history: IncidentHistoryView[]
}): TimelineItem[] {
  const runs = parseRuns(input.journal)
  const byRun = new Map(runs.map((point) => [point.run, point]))
  const entries = parseJournal(input.journal)
  const times = estimateRunTimes(
    entries.flatMap((entry) => (entry.run === null ? [] : [entry.run])),
    input.history,
    input.sessions.map((session) => session.created_at),
  )
  const items: TimelineItem[] = [
    ...entries.map((entry, index) => journalItem(entry, index, byRun, times)).filter((item): item is TimelineItem => item !== null),
    ...input.sessions.map(sessionItem),
    ...input.history.map((item) => healItem(item, runs)),
  ]
  // 시각이 있는 것은 시각 내림차순, 없는 것은 판 번호 내림차순으로 맨 아래.
  return items.sort((a, b) => {
    if (a.at !== null && b.at !== null) return b.at - a.at || (b.run ?? 0) - (a.run ?? 0)
    if (a.at !== null) return -1
    if (b.at !== null) return 1
    return (b.run ?? 0) - (a.run ?? 0)
  })
}

export function filterTimeline(items: TimelineItem[], filter: TimelineFilter): TimelineItem[] {
  return filter === 'all' ? items : items.filter((item) => item.kind === filter)
}
