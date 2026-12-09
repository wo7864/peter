import { useState } from 'react'
import { sessionTime } from '../sessions/model'
import { Icon } from './icons'
import {
  categoryLabel,
  failureReasons,
  healBadge,
  isRollback,
  parseHealSummary,
  truncate,
} from './model'
import { resetCircuit, type CircuitView, type IncidentHistoryView } from './selfHeal'

/** 실패 원인별 시도 수를 가로 막대로. */
export function ReasonBars({ history }: { history: IncidentHistoryView[] }) {
  const reasons = failureReasons(history)
  if (reasons.length === 0) return null
  const peak = Math.max(...reasons.map((reason) => reason.count))
  return (
    <div className="gz-reasons" aria-label="실패 원인">
      {reasons.map((reason) => (
        <div key={reason.label} className="gz-reason">
          <span>{reason.label}</span>
          <i>
            <b style={{ width: `${(reason.count / peak) * 100}%` }} />
          </i>
          <span className="gz-num">{reason.count}</span>
        </div>
      ))}
    </div>
  )
}

/** 자기개선 시도를 표로. 긴 요약은 줄이고 원문은 펼쳐 본다. */
export function AttemptsTable({ history, limit = 8 }: { history: IncidentHistoryView[]; limit?: number }) {
  if (history.length === 0) return null
  return (
    <div className="gz-table-wrap">
      <table className="gz-table">
        <thead>
          <tr>
            <th>시각</th>
            <th>분류</th>
            <th>내용</th>
            <th>결과</th>
          </tr>
        </thead>
        <tbody>
          {history.slice(0, limit).map((item) => {
            const badge = healBadge(item.status)
            const parts = parseHealSummary(item.summary)
            return (
              <tr key={item.id}>
                <td className="gz-nowrap">{sessionTime(item.created_at_ms)}</td>
                <td className="gz-nowrap">{categoryLabel(item.category)}</td>
                <td>
                  {truncate(parts.cause || item.summary, 60)}
                  {item.summary.length > 60 && (
                    <details>
                      <summary>원문</summary>
                      <p>{item.summary}</p>
                    </details>
                  )}
                </td>
                <td>
                  <span className="gz-badge" data-tone={badge.tone}>
                    {badge.text}
                  </span>
                </td>
              </tr>
            )
          })}
        </tbody>
      </table>
    </div>
  )
}

/** 서킷브레이커가 열려 자동 진행이 멈췄을 때만 나온다. 원인 / 조치 / 다음을 한 줄씩 보여 준다. */
export function SelfHealCallout({
  circuitKey,
  circuit,
  history,
  onReset,
  onShowRecords,
}: {
  circuitKey: string
  circuit: CircuitView
  history: IncidentHistoryView[]
  onReset: () => void
  onShowRecords: () => void
}) {
  const [busy, setBusy] = useState(false)
  const related = history.filter((item) => item.key === circuitKey)
  const latest = related[0] ?? history[0]
  const parts = latest ? parseHealSummary(latest.summary) : { cause: '', action: '', next: '' }
  const cause = circuit.last_error || parts.cause || circuitKey
  const rolledBack = latest ? isRollback(latest.status) : false

  const reset = async () => {
    setBusy(true)
    try {
      await resetCircuit(circuitKey)
      onReset()
    } finally {
      setBusy(false)
    }
  }

  return (
    <section className="gz-callout" role="alert">
      <div className="gz-callout-title">
        <Icon name="alert" />
        <span>자동 진행이 멈췄어요</span>
        <span className="gz-badge" data-tone="wait">
          서킷 열림
        </span>
      </div>
      <dl className="gz-kv">
        <dt>원인</dt>
        <dd>
          {truncate(cause, 140)} <span className="gz-dim">({circuit.attempts}/{circuit.max_attempts}회 실패)</span>
        </dd>
        <dt>조치</dt>
        <dd>{truncate(parts.action || (rolledBack ? '이전 상태로 되돌렸습니다(롤백).' : '진단·개선을 시도했습니다.'), 140)}</dd>
        <dt>다음</dt>
        <dd>{truncate(parts.next || '서킷을 해제하면 다시 자동 진행합니다.', 140)}</dd>
      </dl>
      <div className="gz-actions">
        <button type="button" className="gz-btn primary" disabled={busy} onClick={() => void reset()}>
          <Icon name="refresh" />
          {busy ? '해제 중…' : '서킷 해제'}
        </button>
        <button type="button" className="gz-btn ghost" onClick={onShowRecords}>
          원인 기록 보기
        </button>
      </div>
      {history.length > 0 && (
        <details className="gz-callout-more">
          <summary>시도 {history.length}건 · 실패 원인</summary>
          <ReasonBars history={history} />
          <AttemptsTable history={history} />
        </details>
      )}
    </section>
  )
}
