import type { Milestone } from '../../shared/types/Milestone'

/** 진행 기록의 한 항목(`판 2 종료: …` 문단). */
export type JournalEntry = {
  /** 판 번호. 없으면 판과 무관한 메모다. */
  run: number | null
  /** `판 2 종료`처럼 `:` 앞부분. */
  title: string
  /** `:` 뒤 글과 이어지는 줄들. */
  lines: string[]
}

/** 빈 줄로 나뉜 문단을 항목으로 읽는다. 제목(`#`)과 `목표:` 머리말은 뺀다. 최근 항목이 먼저 온다. */
export function parseJournal(text: string): JournalEntry[] {
  return text
    .replace(/\r\n/g, '\n')
    .split(/\n\s*\n/)
    .map((block) => block.trim())
    .filter((block) => block && !block.startsWith('#') && !block.startsWith('목표:'))
    .map((block) => {
      const [first, ...rest] = block.split('\n')
      const colon = first.indexOf(':')
      const title = colon >= 0 ? first.slice(0, colon).trim() : first.trim()
      const head = colon >= 0 ? first.slice(colon + 1).trim() : ''
      const run = /^판\s*(\d+)/.exec(title)
      return {
        run: run ? Number(run[1]) : null,
        title,
        lines: [head, ...rest.map((line) => line.replace(/^\s*-\s*/, '').trim())].filter(Boolean),
      }
    })
    .reverse()
}

/** 공백을 빼고 비교한다(`보스 0 격파` = `보스0격파`). */
const squash = (text: string) => text.replace(/\s+/g, '')

/** 진행 기록 항목에 표시 글이 있으면 이룬 단계다. 머리말(`목표: … 보스 28 …`)은 보지 않는다. */
export function milestoneDone(journal: string, milestone: Milestone): boolean {
  const text = squash(
    parseJournal(journal)
      .map((entry) => [entry.title, ...entry.lines].join(' '))
      .join(' '),
  )
  return milestone.marks.some((mark) => text.includes(squash(mark)))
}
