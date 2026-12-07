// 에이전트 답변 글에서 ```a2ui 코드 블록을 찾아 A2UI 메시지로 꺼낸다.
// 블록 안은 JSONL(한 줄에 메시지 하나), JSON 배열, 여러 줄로 펼친 객체 어느 것이든 된다.
// 스트리밍 중 닫히지 않은 블록도 다 받은 메시지까지는 꺼내므로 화면이 받는 대로 자란다.

export type Segment =
  | { type: 'text'; text: string }
  | { type: 'a2ui'; messages: unknown[]; complete: boolean; errors: string[] }

const OPEN = /^[ \t]*```+[ \t]*a2ui[ \t]*$/i
const CLOSE = /^[ \t]*```+[ \t]*$/
export const ACTION_FENCE = 'a2ui-action'

const cache = new Map<string, Segment[]>()
const CACHE_LIMIT = 300

/** 글을 일반 글과 A2UI 블록으로 나눈다. A2UI 블록이 없으면 글 하나짜리 배열이다. */
export function splitA2ui(text: string): Segment[] {
  const hit = cache.get(text)
  if (hit) return hit
  const segments = split(text)
  if (cache.size >= CACHE_LIMIT) cache.delete(cache.keys().next().value as string)
  cache.set(text, segments)
  return segments
}

export function hasA2ui(text: string): boolean {
  return /```+[ \t]*a2ui[ \t]*(\r?\n|$)/i.test(text)
}

function split(text: string): Segment[] {
  if (!hasA2ui(text)) return [{ type: 'text', text }]
  const lines = text.replace(/\r\n?/g, '\n').split('\n')
  const segments: Segment[] = []
  let buffer: string[] = []
  const flush = () => {
    const joined = buffer.join('\n')
    if (joined.trim() !== '') segments.push({ type: 'text', text: joined })
    buffer = []
  }
  let index = 0
  let inOtherFence = false
  while (index < lines.length) {
    const line = lines[index]
    if (!inOtherFence && OPEN.test(line)) {
      flush()
      const body: string[] = []
      index += 1
      while (index < lines.length && !CLOSE.test(lines[index])) {
        body.push(lines[index])
        index += 1
      }
      const complete = index < lines.length
      index += 1
      const { values, errors } = parseJsonValues(body.join('\n'), complete)
      const messages = values.flatMap((value) => (Array.isArray(value) ? value : [value]))
      segments.push({ type: 'a2ui', messages, complete, errors })
      continue
    }
    // 다른 코드 블록 안의 ```a2ui 예시는 그대로 글로 둔다.
    if (/^[ \t]*```/.test(line)) inOtherFence = !inOtherFence
    buffer.push(line)
    index += 1
  }
  flush()
  return segments
}

/** 이어 붙은 JSON 값들을 하나씩 꺼낸다. 끝이 잘린 마지막 값은 `complete`가 아니면 조용히 버린다. */
export function parseJsonValues(source: string, complete = true): { values: unknown[]; errors: string[] } {
  const values: unknown[] = []
  const errors: string[] = []
  let depth = 0
  let start = -1
  let inString = false
  let escaped = false
  for (let i = 0; i < source.length; i += 1) {
    const char = source[i]
    if (inString) {
      if (escaped) escaped = false
      else if (char === '\\') escaped = true
      else if (char === '"') inString = false
      continue
    }
    if (char === '"') {
      inString = true
    } else if (char === '{' || char === '[') {
      if (depth === 0) start = i
      depth += 1
    } else if (char === '}' || char === ']') {
      depth -= 1
      if (depth === 0 && start !== -1) {
        const chunk = source.slice(start, i + 1)
        try {
          values.push(JSON.parse(chunk))
        } catch (error) {
          errors.push(`JSON을 읽지 못했습니다: ${String(error)}`)
        }
        start = -1
      } else if (depth < 0) {
        depth = 0
        start = -1
      }
    }
  }
  if (depth > 0 && complete) errors.push('A2UI 블록의 JSON이 닫히지 않았습니다.')
  return { values, errors }
}

/** 사용자 조작을 에이전트에게 보낼 글. 사람이 읽을 한 줄과 기계가 읽을 JSON 블록으로 이뤄진다. */
export function actionText(summary: string, message: unknown): string {
  return `${summary}\n\n\`\`\`${ACTION_FENCE}\n${JSON.stringify(message)}\n\`\`\``
}

/** 사용자 말풍선에서 조작 메시지를 알아본다. 조작 메시지가 아니면 null. */
export function parseActionText(text: string): { summary: string; message: unknown } | null {
  const match = new RegExp(`^([\\s\\S]*?)\\n*\`\`\`${ACTION_FENCE}\\n([\\s\\S]*?)\\n\`\`\`\\s*$`).exec(text)
  if (!match) return null
  try {
    return { summary: match[1].trim(), message: JSON.parse(match[2]) }
  } catch {
    return null
  }
}
