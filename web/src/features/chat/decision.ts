export interface Decision {
  question: string
  options: { label: string; description?: string }[]
}

/** `ask_user` 도구 입력을 결정 카드로. 형식이 맞지 않으면 `null`(일반 도구 카드로 보여 준다). */
export function decisionOf(input: unknown): Decision | null {
  if (typeof input !== 'object' || input === null) return null
  const { question, options } = input as { question?: unknown; options?: unknown }
  if (typeof question !== 'string' || !Array.isArray(options)) return null
  const parsed = options
    .map((option: unknown) => {
      if (typeof option === 'string') return { label: option }
      if (typeof option !== 'object' || option === null) return null
      const { label, description } = option as { label?: unknown; description?: unknown }
      if (typeof label !== 'string') return null
      return { label, description: typeof description === 'string' ? description : undefined }
    })
    .filter((option): option is Decision['options'][number] => option !== null)
  return parsed.length > 0 ? { question, options: parsed } : null
}

const ANSWER_PREFIX = '[결정] '

/** 결정 카드에서 고른 답을 에이전트에게 보내는 글. 에이전트는 이 접두사로 카드의 답임을 알아본다. */
export function answerText(question: string, answer: string): string {
  return `${ANSWER_PREFIX}${question}\n→ ${answer}`
}

/** `answerText`로 만든 글이면 질문과 답을, 아니면 `null`. */
export function answerOf(text: string): { question: string; answer: string } | null {
  if (!text.startsWith(ANSWER_PREFIX)) return null
  const at = text.lastIndexOf('\n→ ')
  if (at === -1) return null
  return { question: text.slice(ANSWER_PREFIX.length, at), answer: text.slice(at + 3) }
}
