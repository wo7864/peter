import { useState } from 'react'
import { usePolled } from '../../shared/api/usePolled'
import { showToast } from '../../shared/ui/toastStore'
import { ACTION_LABELS, act } from './actions'
import { shortAt, type Suggestion } from './model'
import './mail.css'

/** 가계부 위에 뜨는 카드 명세서 비교. 메일에는 항목이 없어 내역을 더하지 않는다. */
export function LedgerMail() {
  const view = usePolled<Suggestion[]>('/api/mail/suggestions?state=suggested', { intervalMs: 60_000 })
  const [busy, setBusy] = useState(false)
  const list = (Array.isArray(view.data) ? view.data : []).filter((item) => item.target === 'ledger')
  if (list.length === 0) return null
  const run = async (job: () => Promise<unknown>, done?: string) => {
    setBusy(true)
    try {
      await job()
      await view.refresh()
      if (done) showToast(done)
      return true
    } catch (cause) {
      showToast(cause instanceof Error ? cause.message : String(cause), 'error')
      return false
    } finally {
      setBusy(false)
    }
  }
  return (
    <ul className="ml-list ml-ledger">
      {list.map((item) => (
        <li key={item.id} className="ml-row">
          <a className="ml-main" href={item.url} target="_blank" rel="noreferrer" title="Gmail에서 열기">
            <b>{item.title}</b>
            <small>
              {item.body}
              {item.ledger_month ? ` (${Number(item.ledger_month.slice(5))}월 가계부 기준, 결제 기간과 다를 수 있어요)` : ''} · {shortAt(item.received_at)}
            </small>
          </a>
          <div className="ml-actions">
            {(['ok', 'reject'] as const).map((action) => (
              <button key={action} type="button" className="ml-chip" disabled={busy} onClick={() => void act(run, item, action)}>
                {ACTION_LABELS[action]}
              </button>
            ))}
          </div>
        </li>
      ))}
    </ul>
  )
}
