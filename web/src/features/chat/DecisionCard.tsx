import { showToast } from '../../shared/ui/toastStore'
import { useState } from 'react'
import { postJson } from '../../shared/api/http'
import type { Decision } from './decision'

const answered = new Map<string, string>()

/** 에이전트가 사용자에게 고르라고 띄운 카드. 고른 답은 `[결정] …` 메시지로 보낸다. */
export function DecisionCard({
  decision,
  token,
  sessionId,
  cardKey,
}: {
  decision: Decision
  token: string
  sessionId: string
  cardKey: string
}) {
  const memoKey = `${sessionId}:${cardKey}`
  const [choice, setChoice] = useState<string | null>(() => answered.get(memoKey) ?? null)
  const [other, setOther] = useState('')
  const [busy, setBusy] = useState(false)

  const pick = async (answer: string) => {
    setBusy(true)
    try {
      await postJson(`/api/sessions/${sessionId}/messages`, token, {
        text: `[결정] ${decision.question}\n→ ${answer}`,
      })
      answered.set(memoKey, answer)
      setChoice(answer)
    } catch (cause) {
      showToast(`보내지 못했습니다: ${String(cause)}`, 'error')
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="item decision-card" data-answered={choice !== null}>
      <p className="decision-question">{decision.question}</p>
      <div className="decision-options">
        {decision.options.map((option) => (
          <button
            key={option.label}
            type="button"
            disabled={busy || choice !== null}
            data-chosen={choice === option.label}
            onClick={() => void pick(option.label)}
          >
            <span className="decision-label">{option.label}</span>
            {option.description && <span className="decision-desc">{option.description}</span>}
          </button>
        ))}
      </div>
      {choice === null && (
        <form
          className="decision-other"
          onSubmit={(event) => {
            event.preventDefault()
            if (other.trim()) void pick(other.trim())
          }}
        >
          <input value={other} onChange={(event) => setOther(event.target.value)} placeholder="직접 답하기" disabled={busy} />
          <button type="submit" disabled={busy || !other.trim()}>
            보내기
          </button>
        </form>
      )}
      {choice !== null && <p className="decision-done">고른 답: {choice}</p>}
    </div>
  )
}
