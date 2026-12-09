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
  | { type: 'list'; ordered: boolean; items: Inline[][] }
  | { type: 'quote'; children: Inline[] }
  | { type: 'code'; text: string }
  | { type: 'table'; align: Align[]; header: Inline[][]; rows: Inline[][][] }

export type Align = 'left' | 'center' | 'right' | null

const FENCE = /^\s*```/
const HEADING = /^(#{1,6})\s+(.*)$/
const BULLET = /^\s*[-*+]\s+(.*)$/
const ORDERED = /^\s*\d+[.)]\s+(.*)$/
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
    const list = BULLET.test(line) ? BULLET : ORDERED.test(line) ? ORDERED : null
    if (list) {
      const items: Inline[][] = []
      while (index < lines.length) {
        const item = list.exec(lines[index])
        if (!item) break
        items.push(parseInline(item[1]))
        index += 1
      }
      blocks.push({ type: 'list', ordered: list === ORDERED, items })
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
  return [FENCE, HEADING, BULLET, ORDERED, QUOTE].some((pattern) => pattern.test(line))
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
