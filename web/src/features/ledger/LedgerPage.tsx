import { useState } from 'react'
import { deleteRequest, patchJson, postJson } from '../../shared/api/http'
import { usePolled } from '../../shared/api/usePolled'
import { Icon } from '../../shared/ui/icons'
import { confirmDialog } from '../../shared/ui/confirmStore'
import { dayLabel, money, monthLabel, shiftMonth, statusLine, thisMonth, type LedgerStatus, type MonthView, type ScanReport, type Transaction } from './model'
import './ledger.css'

const POLL_MS = 15_000

/** 가계부: 삼성카드 카카오톡 알림을 읽어 쌓은 월별 결제 내역. */
export function LedgerPage() {
  const [month, setMonth] = useState(thisMonth())
  const [scanning, setScanning] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const view = usePolled<MonthView>(`/api/ledger?month=${month}`, { intervalMs: POLL_MS, errorLabel: '가계부를 불러올 수 없습니다' })
  const status = usePolled<LedgerStatus>('/api/ledger/status', { intervalMs: POLL_MS })
  const line = statusLine(status.data)
  const refresh = () => Promise.all([view.refresh(), status.refresh()])

  const scan = async (pages = 1) => {
    setScanning(true)
    setError(null)
    try {
      const report = await postJson<ScanReport>(`/api/ledger/scan?pages=${pages}`)
      if (report && report.result !== 'ok') setError(report.message ?? '읽지 못했습니다')
    } catch (cause) {
      setError(String(cause))
    }
    setScanning(false)
    await refresh()
  }

  const data = view.data
  return (
    <div className="ledger">
      <header className="ledger-head">
        <div className="ledger-month">
          <button type="button" className="ledger-nav" aria-label="이전 달" onClick={() => setMonth(shiftMonth(month, -1))}>
            <Icon name="back" size={16} />
          </button>
          <h1>{monthLabel(month)}</h1>
          <button type="button" className="ledger-nav ledger-next" aria-label="다음 달" disabled={month >= thisMonth()} onClick={() => setMonth(shiftMonth(month, 1))}>
            <Icon name="back" size={16} />
          </button>
        </div>
        <div className="ledger-total">
          <span className="ledger-total-label">이번 달 지출</span>
          <strong>{money(data?.spent ?? 0)}</strong>
          <span className="ledger-total-sub">{data?.count ?? 0}건{data && data.suspect_count > 0 ? ` · 확인 필요 ${data.suspect_count}건` : ''}</span>
        </div>
        <div className="ledger-actions">
          <span className={line.warn ? 'ledger-status warn' : 'ledger-status'}>{line.text}</span>
          <button type="button" className="ghost" onClick={() => void scan(300)} disabled={scanning} title="채팅방을 위로 스크롤하며 지난 알림까지 읽습니다(포커스는 옮기지 않습니다)">
            지난 기록 읽기
          </button>
          <button type="button" onClick={() => void scan()} disabled={scanning}>
            {scanning ? '읽는 중…' : '지금 읽기'}
          </button>
        </div>
      </header>
      {(error || view.error) && <p className="hint error">{error ?? view.error}</p>}
      <div className="ledger-body">
        {data && data.days.length === 0 && (
          <p className="ledger-empty">
            이 달 내역이 없습니다.
            {month === thisMonth() && ` 카카오톡에서 '${status.data?.chat_title ?? '삼성카드'}' 채팅방을 열어 두면 결제 알림을 읽어 옵니다(최소화는 안 됩니다).`}
          </p>
        )}
        {data?.days.map((day) => (
          <section key={day.date} className="ledger-day">
            <h2>
              <span>{dayLabel(day.date)}</span>
              <span>{money(day.spent)}</span>
            </h2>
            <ul>
              {day.items.map((item) => (
                <Row key={item.id} item={item} onChanged={refresh} onError={setError} />
              ))}
            </ul>
          </section>
        ))}
      </div>
    </div>
  )
}

function Row({ item, onChanged, onError }: { item: Transaction; onChanged: () => Promise<unknown>; onError: (message: string) => void }) {
  const [editing, setEditing] = useState(false)
  const [amount, setAmount] = useState(String(item.amount))
  const cancel = item.kind === 'cancel'

  const save = async () => {
    const value = Number(amount.replace(/[^0-9]/g, ''))
    if (!value) return onError('금액을 숫자로 입력해 주세요')
    try {
      await patchJson(`/api/ledger/transactions/${item.id}`, { amount: value })
      setEditing(false)
      await onChanged()
    } catch (cause) {
      onError(String(cause))
    }
  }

  /** 금액이 맞다고 확인한다(확인 필요 표시를 푼다). */
  const confirmAmount = async () => {
    try {
      await patchJson(`/api/ledger/transactions/${item.id}`, { amount: item.amount })
      await onChanged()
    } catch (cause) {
      onError(String(cause))
    }
  }

  const remove = async () => {
    if (!(await confirmDialog(`${item.merchant || '이 내역'} ${money(item.amount)}을(를) 지울까요?`, '지우기'))) return
    try {
      await deleteRequest(`/api/ledger/transactions/${item.id}`)
      await onChanged()
    } catch (cause) {
      onError(String(cause))
    }
  }

  return (
    <li className={item.suspect ? 'ledger-row suspect' : 'ledger-row'}>
      <span className="ledger-time">{item.occurred_at.slice(11)}</span>
      <span className="ledger-merchant">
        <span>{item.merchant || '(가맹점 미확인)'}</span>
        <span className="ledger-meta">
          {[cancel ? '취소' : null, item.installment && item.installment !== '일시불' ? item.installment : null, item.card ? `카드 ${item.card}` : null].filter(Boolean).join(' · ')}
          {item.suspect && <span className="ledger-flag" title={item.suspect}> 확인 필요 — {item.suspect}</span>}
        </span>
      </span>
      {editing ? (
        <span className="ledger-edit">
          <input aria-label="금액" inputMode="numeric" value={amount} onChange={(event) => setAmount(event.target.value)} onKeyDown={(event) => event.key === 'Enter' && void save()} autoFocus />
          <button type="button" onClick={() => void save()}>저장</button>
          <button type="button" className="ghost" onClick={() => setEditing(false)}>취소</button>
        </span>
      ) : (
        <span className="ledger-amount-wrap">
          <span className={cancel ? 'ledger-amount cancel' : 'ledger-amount'}>{cancel ? '−' : ''}{money(item.amount)}</span>
          <span className="ledger-row-actions">
            {item.suspect && <button type="button" className="ghost" onClick={() => void confirmAmount()}>맞아요</button>}
            <button type="button" className="ghost" onClick={() => { setAmount(String(item.amount)); setEditing(true) }}>금액 고치기</button>
            <button type="button" className="ghost" onClick={() => void remove()}>지우기</button>
          </span>
        </span>
      )}
    </li>
  )
}
