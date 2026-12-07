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
