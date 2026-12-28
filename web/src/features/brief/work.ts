import { OUTCOMES, type Coding, type Overview, type Work } from './model'

/** 작업 목록 한 줄. `coding`은 Claude Code·Codex(보기만), `peter`는 Peter가 맡긴 대화다. */
export type WorkRow = { key: string; title: string; place: string; at: number | null; state: 'waiting' | 'running' | 'interrupted' | 'finished' } & (
  | { kind: 'coding'; tool: Coding['tool']; label: string; suffix?: string }
  | { kind: 'peter'; session: string; label: string }
)

/**
 * 확인할 것이 있는지(사이드바 손잡이·오늘 보고 단추의 점): 답을 기다리는 프로젝트(`waiting`),
 * 답할 질문, 확인할 메일, 제안, 확인을 기다리는 Claude Code 작업.
 */
export function needsCheck(data: Overview | null, chief: string | undefined, waiting: boolean): boolean {
  return waiting || !!data?.suggestion || !!data?.confirms?.length
    || !!data?.asks.some((ask) => ask.session !== chief) || !!data?.coding?.some((item) => item.state === 'waiting')
}

/** 한 번에 보이는 줄 수. 나머지는 접는다. */
export const SHOWN_WORK = 6

export const interrupted = (work: Work) => !!work.outcome && work.outcome !== 'completed' && work.outcome !== 'cancelled'

const newest = (a: WorkRow, b: WorkRow) => (b.at ?? 0) - (a.at ?? 0)

const placeOf = (name: string) => (name === 'Peter' ? 'Peter가 직접' : name || '프로젝트')

const codingRow = (item: Coding): WorkRow => ({
  kind: 'coding',
  key: `coding:${item.tool}:${item.id}`,
  tool: item.tool,
  title: item.title ?? '제목 없는 작업',
  place: item.folder,
  suffix: item.tool === 'codex' ? 'Codex' : undefined,
  label: item.state === 'waiting' ? '확인 기다림' : item.state === 'answered' ? '답 나옴' : '',
  state: item.state === 'answered' ? 'finished' : item.state,
  at: item.at,
})

const peterRow = (work: Work, running: boolean): WorkRow => ({
  kind: 'peter',
  key: `peter:${work.session}`,
  session: work.session,
  title: work.title,
  place: placeOf(work.project_name),
  label: running ? '' : work.outcome ? OUTCOMES[work.outcome] : '끝남',
  state: running ? 'running' : interrupted(work) ? 'interrupted' : 'finished',
  at: work.at,
})

/**
 * 확인 기다림 → 중단 → 진행(최신순)으로 늘어놓고 여섯 줄만 보인다.
 * 끝난 일(완료·취소·답 나옴)은 따로 접는다.
 */
export function workRows({ running, done, coding = [], mine }: { running: Work[]; done: Work[]; coding?: Coding[]; mine?: string }) {
  const agents = coding.map(codingRow)
  const ran = done.map((work) => peterRow(work, false))
  const active = [
    ...agents.filter((row) => row.state === 'waiting').sort(newest),
    ...ran.filter((row) => row.state === 'interrupted'),
    ...[...agents.filter((row) => row.state === 'running'), ...running.filter((work) => work.session !== mine).map((work) => peterRow(work, true))].sort(newest),
  ]
  return {
    shown: active.slice(0, SHOWN_WORK),
    more: active.slice(SHOWN_WORK),
    finished: [...ran, ...agents].filter((row) => row.state === 'finished').sort(newest),
  }
}
