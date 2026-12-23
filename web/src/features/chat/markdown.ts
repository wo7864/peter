// 모델 답변에 자주 나오는 마크다운만 다룬다. HTML을 만들지 않고 React 요소로 그리므로 메일 본문 같은 외부 텍스트가 섞여도 안전하다.

export type Inline =
  | { type: 'text'; text: string }
  | { type: 'code'; text: string }
  | { type: 'strong'; children: Inline[] }
  | { type: 'em'; children: Inline[] }
  | { type: 'link'; href: string; children: Inline[] }

export type Block =
  | { type: 'paragraph'; children: Inline[] }
  | { type: 'heading'; level: 1 | 2 | 3; children: Inline[] }
  | { type: 'list'; ordered: boolean; start: number; items: ListItem[] }
  | { type: 'rule' }
  | { type: 'quote'; children: Inline[] }
  | { type: 'code'; text: string }
  | { type: 'table'; align: Align[]; header: Inline[][]; rows: Inline[][][] }

/** 목록 한 칸. `blocks`는 그 칸 아래에 들여쓴 내용(하위 목록, 문단)이다. */
export interface ListItem {
  children: Inline[]
  blocks: Block[]
}

export type Align = 'left' | 'center' | 'right' | null

const FENCE = /^\s*```/
const HEADING = /^(#{1,6})\s+(.*)$/
const BULLET = /^\s*[-*+]\s+(.*)$/
const ORDERED = /^\s*\d+[.)]\s+(.*)$/
const RULE = /^\s*([-*_])(\s*\1){2,}\s*$/
const MARKER = /^(\s*)(?:([-*+])|(\d+)[.)])\s+(.*)$/
const QUOTE = /^\s*>\s?(.*)$/
const TABLE_RULE = /^\s*\|?\s*:?-{3,}:?\s*(\|\s*:?-{3,}:?\s*)*\|?\s*$/
const INLINE =
  /`([^`\n]+)`|\*\*(.+?)\*\*|\*([^*\s](?:[^*\n]*[^*\s])?)\*|\[([^\]\n]+)\]\((https?:\/\/[^)\s]+|file:\/\/\/[^)\s]+|artifact:[\w-]+)\)/

export function parseMarkdown(text: string): Block[] {
  const lines = text.replace(/\r\n?/g, '\n').split('\n')
  const blocks: Block[] = []
  let index = 0
  while (index < lines.length) {
    const line = lines[index]
    if (line.trim() === '') {
      index += 1
      continue
    }
    if (FENCE.test(line)) {
      const body: string[] = []
      index += 1
      while (index < lines.length && !FENCE.test(lines[index])) {
        body.push(lines[index])
        index += 1
      }
      index += 1
      blocks.push({ type: 'code', text: body.join('\n') })
      continue
    }
    if (startsTable(lines, index)) {
      const header = tableCells(line)
      const align = tableCells(lines[index + 1]).map(alignOf)
      index += 2
      const rows: Inline[][][] = []
      while (index < lines.length && lines[index].includes('|') && lines[index].trim() !== '') {
        const cells = tableCells(lines[index])
        rows.push(header.map((_, column) => parseInline(cells[column] ?? '')))
        index += 1
      }
      blocks.push({ type: 'table', align: header.map((_, column) => align[column] ?? null), header: header.map(parseInline), rows })
      continue
    }
    const heading = HEADING.exec(line)
    if (heading) {
      const level = Math.min(heading[1].length, 3) as 1 | 2 | 3
      blocks.push({ type: 'heading', level, children: parseInline(heading[2].trim()) })
      index += 1
      continue
    }
    if (RULE.test(line)) {
      blocks.push({ type: 'rule' })
      index += 1
      continue
    }
    if (MARKER.test(line)) {
      const parsed = parseList(lines, index)
      blocks.push(parsed.block)
      index = parsed.next
      continue
    }
    if (QUOTE.test(line)) {
      const body: string[] = []
      for (let quote = QUOTE.exec(lines[index]); quote; quote = QUOTE.exec(lines[index] ?? '')) {
        body.push(quote[1])
        index += 1
      }
      blocks.push({ type: 'quote', children: parseInline(body.join('\n')) })
      continue
    }
    const body: string[] = []
    while (index < lines.length && lines[index].trim() !== '' && !startsBlock(lines[index]) && !startsTable(lines, index)) {
      body.push(lines[index])
      index += 1
    }
    blocks.push({ type: 'paragraph', children: parseInline(body.join('\n')) })
  }
  return blocks
}

function indentOf(line: string): number {
  return line.length - line.trimStart().length
}

/** 번호 목록 칸 아래에서 이어지는 내용. 모델이 들여쓰지 않아도 다음 번호(n+1)가 곧 나오면 그 사이는 이 칸의 내용이다. */
function foldsIntoItem(lines: string[], from: number, indent: number, number: number): boolean {
  let fenced = false
  for (let index = from; index < lines.length && index < from + 40; index += 1) {
    const line = lines[index]
    if (FENCE.test(line)) fenced = !fenced
    if (fenced) continue
    const marker = MARKER.exec(line)
    if (marker && marker[3] !== undefined && indentOf(line) === indent) return Number(marker[3]) === number + 1
    if (HEADING.test(line) || RULE.test(line)) return false
  }
  return false
}

function parseList(lines: string[], start: number): { block: Block; next: number } {
  const first = MARKER.exec(lines[start])!
  const indent = first[1].length
  const ordered = first[3] !== undefined
  const items: ListItem[] = []
  let index = start
  while (index < lines.length) {
    const marker = MARKER.exec(lines[index])
    if (!marker || marker[1].length !== indent || (marker[3] !== undefined) !== ordered) break
    const number = marker[3] !== undefined ? Number(marker[3]) : 0
    const body: string[] = []
    // 앞 칸의 내용이 들여쓰지 않은 채 이어졌다면 마지막 칸도 같은 모양으로 쓴 것이다.
    const tailFold = ordered && items.length > 0 && items[items.length - 1].blocks.length > 0
    let next = index + 1
    while (next < lines.length) {
      const line = lines[next]
      if (line.trim() === '') {
        let peek = next + 1
        while (peek < lines.length && lines[peek].trim() === '') peek += 1
        const after = lines[peek]
        if (after === undefined) break
        const sibling = MARKER.exec(after)
        if (indentOf(after) > indent || (sibling && sibling[1].length === indent && (sibling[3] !== undefined) === ordered)) {
          for (; next < peek; next += 1) body.push('')
          continue
        }
        if (ordered && (foldsIntoItem(lines, peek, indent, number) || (tailFold && sibling && sibling[2] !== undefined && sibling[1].length === indent))) {
          for (; next < peek; next += 1) body.push('')
          continue
        }
        break
      }
      const sibling = MARKER.exec(line)
      if (indentOf(line) > indent) {
        body.push(line)
        next += 1
        continue
      }
      if (sibling && (sibling[1].length < indent || (sibling[1].length === indent && (sibling[3] !== undefined) === ordered))) break
      if (FENCE.test(line) || HEADING.test(line) || RULE.test(line) || QUOTE.test(line)) break
      if (ordered && (foldsIntoItem(lines, next, indent, number) || (tailFold && sibling && sibling[2] !== undefined && sibling[1].length === indent))) {
        body.push(line)
        next += 1
        continue
      }
      // 들여쓰지 않은 다음 줄은 같은 문단의 이어짐으로 본다.
      if (body.length === 0 && !sibling) {
        body.push(line)
        next += 1
        continue
      }
      break
    }
    const margin = Math.min(...body.filter((line) => line.trim() !== '').map(indentOf), Infinity)
    const detail = body.map((line) => (line.trim() === '' ? '' : line.slice(Number.isFinite(margin) ? Math.min(margin, indentOf(line)) : 0)))
    items.push({ children: parseInline(marker[4].trim()), blocks: parseMarkdown(detail.join('\n')) })
    index = next
  }
  const firstNumber = first[3] !== undefined ? Number(first[3]) : 1
  return { block: { type: 'list', ordered, start: firstNumber, items }, next: index }
}

/** 표 한 줄의 칸들. 양 끝의 `|`는 떼고, `\|`는 칸 구분이 아니다. */
function tableCells(line: string): string[] {
  const trimmed = line.trim().replace(/^\|/, '').replace(/(?<!\\)\|$/, '')
  return trimmed.split(/(?<!\\)\|/).map((cell) => cell.trim().replaceAll('\\|', '|'))
}

function alignOf(rule: string): Align {
  const left = rule.startsWith(':')
  const right = rule.endsWith(':')
  return left && right ? 'center' : right ? 'right' : left ? 'left' : null
}

function startsTable(lines: string[], index: number): boolean {
  return lines[index].includes('|') && TABLE_RULE.test(lines[index + 1] ?? '')
}

function startsBlock(line: string): boolean {
  return [FENCE, HEADING, BULLET, ORDERED, QUOTE, RULE].some((pattern) => pattern.test(line))
}

export function parseInline(text: string): Inline[] {
  const nodes: Inline[] = []
  let rest = text
  for (let match = INLINE.exec(rest); match; match = INLINE.exec(rest)) {
    if (match.index > 0) nodes.push({ type: 'text', text: rest.slice(0, match.index) })
    const [whole, code, strong, em, label, href] = match
    if (code !== undefined) nodes.push({ type: 'code', text: code })
    else if (strong !== undefined) nodes.push({ type: 'strong', children: parseInline(strong) })
    else if (em !== undefined) nodes.push({ type: 'em', children: parseInline(em) })
    else nodes.push({ type: 'link', href, children: parseInline(label) })
    rest = rest.slice(match.index + whole.length)
  }
  if (rest !== '') nodes.push({ type: 'text', text: rest })
  return nodes
}
