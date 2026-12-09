/** 감독관의 지금 방향(전략 메모)을 읽고, 대화 답에서 방향 변경안을 꺼낸다. */

export type Direction = {
  /** 첫 줄: 지금 목표 한 문장. */
  focus: string
  /** 목표 다음의 `- `가 아닌 줄들: 이유. */
  why: string
  /** `- `로 시작하는 실행 항목. */
  items: string[]
}

const strip = (line: string) => line.replace(/^#+\s*/, '').replace(/^\*\*(.*)\*\*$/, '$1').trim()

/** 메모 원문을 목표·이유·항목으로 나눈다. 형식이 달라도 줄 단위로 최대한 보여 준다. */
export function parseDirection(text: string): Direction | null {
  const lines = text
    .split('\n')
    .map((line) => line.trim())
    .filter(Boolean)
  if (lines.length === 0) return null
  const items: string[] = []
  const prose: string[] = []
  for (const line of lines) {
    const bullet = /^[-*•]\s+(.*)$/.exec(line) ?? /^\d+[.)]\s+(.*)$/.exec(line)
    if (bullet) items.push(strip(bullet[1]))
    else prose.push(strip(line))
  }
  const [focus = items.shift() ?? '', ...rest] = prose
  return { focus, why: rest.join(' '), items }
}

export type AnswerPart = { kind: 'text'; text: string } | { kind: 'proposal'; text: string }

const FENCE = /```direction[^\n]*\n([\s\S]*?)(?:```|$)/g

/** 감독관 답을 글과 ```direction 변경안으로 나눈다. 닫히지 않은 블록(받는 중)도 변경안으로 본다. */
export function splitAnswer(text: string): AnswerPart[] {
  const parts: AnswerPart[] = []
  let last = 0
  for (const match of text.matchAll(FENCE)) {
    const before = text.slice(last, match.index).trim()
    if (before) parts.push({ kind: 'text', text: before })
    const body = match[1].trim()
    if (body) parts.push({ kind: 'proposal', text: body })
    last = match.index + match[0].length
  }
  const tail = text.slice(last).trim()
  if (tail) parts.push({ kind: 'text', text: tail })
  return parts
}

export type DiffLine = { sign: '+' | '-' | ' '; text: string }

/** 지금 방향과 변경안을 줄 단위로 견준다. 빠진 줄은 `-`, 새 줄은 `+`, 그대로인 줄은 ` `. */
export function diffDirection(current: string, proposal: string): DiffLine[] {
  const lines = (text: string) =>
    text
      .split('\n')
      .map((line) => strip(line.replace(/^[-*•]\s+/, '')))
      .filter(Boolean)
  const before = lines(current)
  const after = lines(proposal)
  const kept = new Set(before.filter((line) => after.includes(line)))
  return [
    ...before.filter((line) => !kept.has(line)).map((text) => ({ sign: '-' as const, text })),
    ...after.map((text) => ({ sign: kept.has(text) ? (' ' as const) : ('+' as const), text })),
  ]
}

/** 대화 세션의 첫 지시(화면에 숨긴다). 서버 `TALK_PROMPT`의 머리말과 같다. */
export const TALK_PROMPT_HEAD = '[게임존 감독관 대화]'
