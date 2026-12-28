import type { ChatItem } from '../chat/model'
import { splitA2ui } from '../a2ui/extract'

/** 이 기간이 지난 대화는 읽은 것으로 보고 한 줄 요약으로 접는다. 바꾸려면 이 숫자만 고친다. */
export const COLLAPSE_AFTER_DAYS = 3

const DAY_MS = 24 * 60 * 60 * 1000
const SEEN_KEY = 'peter.talk.seen'
const SUMMARY_CHARS = 80

export interface Turn {
  key: string
  items: ChatItem[]
}

/** 사용자(또는 코디네이터) 말 하나와 그 뒤 Peter의 답을 한 묶음으로. 보이는 항목만 담는다. */
export function groupTurns(all: ChatItem[], isVisible: (item: ChatItem) => boolean): Turn[] {
  const turns: Turn[] = []
  let current: Turn | null = null
  for (const item of all) {
    if (item.kind === 'user' || !current) {
      current = { key: item.key, items: [] }
      turns.push(current)
    }
    if (isVisible(item)) current.items.push(item)
  }
  return turns.filter((turn) => turn.items.length > 0)
}

function timeOf(item: ChatItem): number | undefined {
  return 'at' in item ? item.at : undefined
}

/**
 * 접어도 되는 묶음인가. 시각을 모르거나, 답을 기다리는 카드가 있거나,
 * 마지막으로 앱을 본 뒤에 온 것(아직 못 읽었을 수 있는 것)은 그대로 둔다.
 */
export function isOld(turn: Turn, now: number, readUntil: number): boolean {
  let last = 0
  for (const item of turn.items) {
    if (item.kind === 'tool' && item.name === 'ask_user') return false
    const at = timeOf(item)
    if (at === undefined) return false
    last = Math.max(last, at)
  }
  return last > 0 && last < now - COLLAPSE_AFTER_DAYS * DAY_MS && last <= readUntil
}

function plain(text: string): string {
  const prose = splitA2ui(text)
    .map((part) => (part.type === 'text' ? part.text : ''))
    .join(' ')
  return prose
    .replace(/```[\s\S]*?```/g, ' ')
    .replace(/\s*\(\s*[0-9a-f]{8}(?:[\s-]+[0-9a-f]{4}){3}[\s-]+[0-9a-f]{12}(?:\s*[,，]\s*[0-9a-f]{8}(?:[\s-]+[0-9a-f]{4}){3}[\s-]+[0-9a-f]{12})*\s*\)/gi, '')
    .replace(/\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b/gi, '')
    .replace(/!?\[([^\]]*)\]\([^)]*\)/g, '$1')
    .replace(/[*_`#>|~-]+/g, ' ')
    .replace(/\s+/g, ' ')
    .trim()
}

function clip(text: string): string {
  return text.length > SUMMARY_CHARS ? `${text.slice(0, SUMMARY_CHARS).trimEnd()}…` : text
}

/** 모델을 부르지 않고 글에서 바로 뽑는 한 줄 요약: 내가 한 말이 있으면 그것, 없으면 Peter 답의 첫 문장. */
export function summaryOf(turn: Turn): string {
  const user = turn.items.find((item) => item.kind === 'user')
  const asked = user?.kind === 'user' ? plain(user.text) : ''
  const answer = turn.items.find((item) => item.kind === 'assistant')
  const said = answer?.kind === 'assistant' ? plain(answer.text) : ''
  const first = said.split(/(?<=[.!?。])\s|(?<=요)\s/)[0] ?? ''
  if (asked && first) return clip(`${asked} → ${first}`)
  return clip(asked || first || '대화')
}

export function turnDate(turn: Turn): string {
  const at = timeOf(turn.items[turn.items.length - 1])
  if (at === undefined) return ''
  const date = new Date(at)
  return `${date.getMonth() + 1}/${date.getDate()}`
}

/** 앱을 마지막으로 본 시각. 이 뒤에 온 대화는 사흘이 지나도 읽은 것으로 치지 않는다. */
export function readLastSeen(): number {
  try {
    const stored = Number(localStorage.getItem(SEEN_KEY))
    return stored > 0 ? stored : Number.POSITIVE_INFINITY
  } catch {
    return Number.POSITIVE_INFINITY
  }
}

export function writeSeen(now = Date.now()): void {
  try {
    localStorage.setItem(SEEN_KEY, String(now))
  } catch {
    // 저장을 못 하면 다음에 모두 읽은 것으로 본다.
  }
}
