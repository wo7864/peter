import { showToast } from '../../shared/ui/toastStore'
import { useState } from 'react'
import { postJson } from '../../shared/api/http'
import { answerOf, answerText, type Decision } from './decision'
import { useChatStore } from './store'

/**
 * 에이전트가 사용자에게 고르라고 띄운 카드. 고른 답은 `[결정] …` 메시지로 보내고,
 * 그 메시지는 말풍선 대신 이 카드에 "고른 답"으로 표시한다.
 */
export function DecisionCard({
  decision,
  sessionId,
  cardKey,
}: {
  decision: Decision
  sessionId: string
  cardKey: string
}) {
  // 카드 뒤에 온 같은 질문의 답 메시지가 고른 답이다(다시 열어도 남는다).
  const saved = useChatStore((state) => {
    const start = state.items.findIndex((item) => item.key === cardKey)
    if (start === -1) return null
    for (const item of state.items.slice(start + 1)) {
      const answer = item.kind === 'user' ? answerOf(item.text) : null
      if (answer?.question === decision.question) return answer.answer
    }
    return null
  })
  const [sent, setSent] = useState<string | null>(null)
  const [other, setOther] = useState('')
  const [busy, setBusy] = useState(false)
  const choice = saved ?? sent

  const pick = async (answer: string) => {
    setBusy(true)
    try {
      await postJson(`/api/sessions/${sessionId}/messages`, { text: answerText(decision.question, answer) })
      setSent(answer)
    } catch (cause) {
      showToast(`보내지 못했습니다: ${String(cause)}`, 'error')
    } finally {
      setBusy(false)
    }
  }

  if (choice !== null) {
    const option = decision.options.find((item) => item.label === choice)
    return (
      <div className="item decision-card" data-answered="true">
        <p className="decision-question">{decision.question}</p>
        <div className="decision-chosen">
          <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.6" strokeLinecap="round" aria-hidden="true">
            <path d="M5 12l5 5 9-10" />
          </svg>
          <span className="decision-label">{choice}</span>
          {option?.description && <span className="decision-desc">{option.description}</span>}
        </div>
      </div>
    )
  }

  return (
    <div className="item decision-card">
      <p className="decision-question">{decision.question}</p>
      <div className="decision-options">
        {decision.options.map((option) => (
          <button key={option.label} type="button" disabled={busy} onClick={() => void pick(option.label)}>
            <span className="decision-label">{option.label}</span>
            {option.description && <span className="decision-desc">{option.description}</span>}
          </button>
        ))}
      </div>
      <form
        className="decision-other"
        onSubmit={(event) => {
          event.preventDefault()
          if (other.trim()) void pick(other.trim())
        }}
      >
        <input
          value={other}
          onChange={(event) => setOther(event.target.value)}
          placeholder="직접 답하기"
          aria-label="직접 답하기"
          disabled={busy}
        />
        <button type="submit" className="send" aria-label="답 보내기" disabled={busy || !other.trim()}>
          <svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" aria-hidden="true">
            <path d="M12 19V5M5 12l7-7 7 7" />
          </svg>
        </button>
      </form>
    </div>
  )
}
