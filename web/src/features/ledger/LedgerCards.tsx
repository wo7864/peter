import { useState } from 'react'
import { postJson } from '../../shared/api/http'
import { usePolled } from '../../shared/api/usePolled'
import { Icon } from '../../shared/ui/icons'
import { dayLabel, money, type Transaction } from './model'
import { changeRows, changeTitle, signedMoney, useLedgerRev, type Batch, type Summary } from './talk'
import './talk.css'

// 가계부 대화의 A2UI 카드. 모델은 묶음 id·달·내역 id만 보내고, 이름과 숫자는 서버에서 읽어 채운다.

const CARD_POLL_MS = 5 * 60_000
/** 처음에 보이는 줄 수. */
const SHOWN = 6

function useLedger<T>(path: string | null) {
  const rev = useLedgerRev((state) => state.rev)
  return usePolled<T>(path, { intervalMs: CARD_POLL_MS, errorLabel: '불러오지 못했습니다', reloadKey: rev })
}

function Placeholder({ error }: { error: string | null }) {
  return <div className="lc-card">{error ? <p className="lc-note">{error}</p> : <p className="lc-note">불러오는 중…</p>}</div>
}

function More({ rest, onClick }: { rest: number; onClick: () => void }) {
  return (
    <button type="button" className="lc-more" onClick={onClick}>
      {rest}줄 더 보기
    </button>
  )
}

/** 바뀐 내역과 되돌리기. */
export function LedgerChanges({ batch: id }: { batch: string }) {
  const { data, error, refresh } = useLedger<Batch>(id ? `/api/ledger/batches/${encodeURIComponent(id)}` : null)
  const bump = useLedgerRev((state) => state.bump)
  const [all, setAll] = useState(false)
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState<string | null>(null)
  if (!data) return <Placeholder error={error} />
  const rows = changeRows(data)
  const shown = all ? rows : rows.slice(0, SHOWN)

  const undo = async () => {
    setBusy(true)
    setFailed(null)
    try {
      const result = await postJson<{ restored: number; kept: number }>(`/api/ledger/batches/${encodeURIComponent(id)}/undo`)
      if (result && result.kept > 0) setFailed(`그 뒤에 또 바뀐 ${result.kept}건은 그대로 뒀어요`)
      await refresh()
      bump()
    } catch (cause) {
      setFailed(cause instanceof Error ? cause.message : String(cause))
    }
    setBusy(false)
  }

  return (
    <div className={data.undone ? 'lc-card undone' : 'lc-card'}>
      <div className="lc-head">
        <b>{changeTitle(data)}</b>
        {data.delta !== 0 && <span>지출 {signedMoney(data.delta)}</span>}
      </div>
      {shown.map((row, index) => (
        <div key={index} className="lc-change">
          <span className="lc-name">
            <b>{row.title}</b>
            <i>{row.sub}</i>
          </span>
          <span className="lc-value">
            {row.from !== null && <s>{row.from}</s>}
            <span>{row.to}</span>
          </span>
        </div>
      ))}
      {rows.length > shown.length && <More rest={rows.length - shown.length} onClick={() => setAll(true)} />}
      <div className="lc-foot">
        {data.undone ? (
          <span>되돌렸어요</span>
        ) : (
          <span className="ok">
            <Icon name="check" size={14} />
            저장됨
          </span>
        )}
        {failed && <span className="lc-failed">{failed}</span>}
        {!data.undone && (
          <button type="button" disabled={busy} onClick={() => void undo()}>
            되돌리기
          </button>
        )}
      </div>
    </div>
  )
}

/** 한 달 요약: 분류별 막대와 지난달 비교. */
export function LedgerSummary({ month }: { month: string }) {
  const { data, error } = useLedger<Summary>(/^\d{4}-\d{2}$/.test(month) ? `/api/ledger/summary?month=${month}` : null)
  if (!data) return <Placeholder error={error} />
  const most = Math.max(1, ...data.categories.map((item) => item.spent))
  const number = Number(data.month.slice(5))
  return (
    <div className="lc-card">
      <div className="lc-head">
        <b>
          {number}월 1일~{data.through}일
        </b>
        {data.has_previous && (
          <span>
            {data.partial ? '지난달 같은 기간보다' : '지난달보다'} {signedMoney(data.spent - data.previous)}
          </span>
        )}
      </div>
      {data.categories.length === 0 && <p className="lc-note">이 달 내역이 없어요.</p>}
      {data.categories.map((item) => {
        const change = item.spent - item.previous
        return (
          <div key={item.category ?? ''} className={data.has_previous ? 'lc-cat' : 'lc-cat alone'}>
            <span>{item.category ?? '미분류'}</span>
            <span className="lc-bar">
              <span style={{ width: `${Math.max(0, (item.spent / most) * 100)}%` }} />
            </span>
            <span className="lc-num">{money(item.spent)}</span>
            {data.has_previous && <span className="lc-diff">{change === 0 ? '같음' : signedMoney(change).replace('원', '')}</span>}
          </div>
        )
      })}
      <div className="lc-total">
        <span>합계 {data.count}건</span>
        <b>{money(data.spent)}</b>
      </div>
    </div>
  )
}

/** 근거 내역. */
export function LedgerList({ title, ids }: { title: string; ids: string[] }) {
  const wanted = ids.filter((id) => /^#?[0-9a-f]{6,40}$/.test(id)).slice(0, 200)
  const { data, error } = useLedger<Transaction[]>(
    wanted.length > 0 ? `/api/ledger/transactions?ids=${wanted.map((id) => id.replace('#', '')).join(',')}` : null,
  )
  const [all, setAll] = useState(false)
  if (!data) return wanted.length > 0 ? <Placeholder error={error} /> : null
  const shown = all ? data : data.slice(0, SHOWN)
  const total = data.reduce((sum, item) => sum + (item.kind === 'cancel' ? -item.amount : item.amount), 0)
  return (
    <div className="lc-card">
      <div className="lc-head">
        <b>{title || `내역 ${data.length}건`}</b>
        <span>{money(total)}</span>
      </div>
      {shown.map((item) => (
        <div key={item.id} className="lc-change">
          <span className="lc-name">
            <b>{item.merchant || '(이름 없음)'}</b>
            <i>{[dayLabel(item.occurred_at.slice(0, 10)), item.category].filter(Boolean).join(' · ')}</i>
          </span>
          <span className="lc-value">
            <span>
              {item.kind === 'cancel' ? '−' : ''}
              {money(item.amount)}
            </span>
          </span>
        </div>
      ))}
      {data.length > shown.length && <More rest={data.length - shown.length} onClick={() => setAll(true)} />}
    </div>
  )
}
