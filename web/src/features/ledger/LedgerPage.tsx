import { useCallback, useEffect, useRef, useState } from 'react'
import { deleteRequest, patchJson, postJson } from '../../shared/api/http'
import { usePolled } from '../../shared/api/usePolled'
import { useNarrowScreen } from '../../shared/platform/viewport'
import { Icon } from '../../shared/ui/icons'
import { confirmDialog } from '../../shared/ui/confirmStore'
import { dayLabel, money, monthLabel, shiftMonth, statusLine, thisMonth, type LedgerStatus, type MonthView, type ScanReport, type SettlementReport, type Transaction } from './model'
import { Settlements } from './Settlements'
import { LedgerTalk } from './LedgerTalk'
import { useLedgerRev } from './talk'
import { LedgerMail } from '../mail/LedgerMail'
import './ledger.css'

const POLL_MS = 15_000

/** 가계부: 삼성카드 카카오톡 알림을 읽어 쌓은 월별 결제 내역. 오른쪽 대화로 고치고 정리한다. */
export function LedgerPage() {
  const [month, setMonth] = useState(thisMonth())
  const [scanning, setScanning] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [talking, setTalking] = useState(false)
  const [request, setRequest] = useState<string | null>(null)
  const [pickedId, setPickedId] = useState<string | null>(null)
  const rev = useLedgerRev((state) => state.rev)
  const bump = useLedgerRev((state) => state.bump)
  const view = usePolled<MonthView>(`/api/ledger?month=${month}`, { intervalMs: POLL_MS, errorLabel: '가계부를 불러올 수 없습니다', reloadKey: rev })
  const status = usePolled<LedgerStatus>('/api/ledger/status', { intervalMs: POLL_MS })
  const reports = usePolled<SettlementReport[]>('/api/ledger/reports?limit=14', { intervalMs: 60_000, reloadKey: rev })
  const [generating, setGenerating] = useState(false)
  const [opening, setOpening] = useState(false)
  const line = statusLine(status.data)
  const refresh = async () => {
    bump()
    await Promise.all([view.refresh(), status.refresh()])
  }
  const openTalk = useTalkHistory(talking, setTalking)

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

  // 사용자가 누를 때만 연다. 카카오톡이 새 창을 앞으로 가져와 포커스가 카카오톡으로 넘어간다.
  const openChat = async () => {
    setOpening(true)
    setError(null)
    try {
      await postJson('/api/ledger/open-chat')
      await scan(1)
    } catch (cause) {
      setError(String(cause))
    }
    setOpening(false)
  }

  const generate = async () => {
    setGenerating(true)
    setError(null)
    try {
      await postJson('/api/ledger/reports/generate')
    } catch (cause) {
      setError(String(cause))
    }
    setGenerating(false)
    await reports.refresh()
  }

  const data = view.data
  const picked = data?.days.flatMap((day) => day.items).find((item) => item.id === pickedId) ?? null
  const unpick = useCallback(() => setPickedId(null), [])
  const requestSent = useCallback(() => setRequest(null), [])
  return (
    <div className="ledger-page">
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
            <span className="ledger-total-label">{month === thisMonth() ? '이번 달 지출' : '한 달 지출'}</span>
            <strong>{money(data?.spent ?? 0)}</strong>
            <span className="ledger-total-sub">{data?.count ?? 0}건</span>
          </div>
          <div className="ledger-actions">
            {data && data.suspect_count > 0 && (
              <button
                type="button"
                className="ledger-chip"
                title="대화로 정리합니다"
                onClick={() => {
                  setPickedId(null)
                setRequest(`${monthLabel(month)} 확인 필요한 것부터 정리해줘`)
                  openTalk()
                }}
              >
                확인 필요 {data.suspect_count}건
              </button>
            )}
            <button type="button" className="ledger-icon ledger-talk-toggle" aria-label="가계부 대화" title="가계부 대화" aria-pressed={talking} onClick={() => (talking ? setTalking(false) : openTalk())}>
              <Icon name="chat" size={18} />
            </button>
            <ScanMenu scanning={scanning} generating={generating} onScan={(pages) => void scan(pages)} onGenerate={() => void generate()} />
          </div>
        </header>
        {(line.warn || scanning) && <p className="ledger-status">{scanning ? '채팅방을 읽는 중…' : line.text}</p>}
        {!scanning && status.data?.last_result === 'not_found' && (
          <p className="ledger-status">
            <button type="button" className="ledger-chip" disabled={opening} onClick={() => void openChat()}>
              {opening ? '여는 중…' : '열기'}
            </button>{' '}
            눌러야만 엽니다. 카카오톡이 앞으로 나옵니다
          </p>
        )}
        {data?.unread && data.unread.length > 0 && (
          <p className="ledger-status warn">
            삼성카드 채팅방을 읽지 못한 시간이 있어 결제가 빠졌을 수 있어요: {data.unread.slice(0, 3).join(', ')}
            {data.unread.length > 3 && ` 외 ${data.unread.length - 3}곳`}
          </p>
        )}
        {(error || view.error) && <p className="hint error">{error ?? view.error}</p>}
        <div className="ledger-body">
          <LedgerMail />
          {month === thisMonth() && reports.data && <Settlements reports={reports.data} />}
          {data && data.days.length === 0 && (
            <p className="ledger-empty">
              {data.unread?.length ? '읽은 내역이 없습니다. 결제가 없었다고 확신할 수 없어요.' : '이 달 내역이 없습니다.'}
              {month === thisMonth() && ` 카카오톡에서 '${status.data?.chat_title ?? '삼성카드'}' 채팅방을 열어 두면 결제 알림을 읽어 옵니다.`}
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
                  <Row key={item.id} item={item} picked={item.id === pickedId} onPick={() => setPickedId(item.id === pickedId ? null : item.id)} onChanged={refresh} onError={setError} />
                ))}
              </ul>
            </section>
          ))}
        </div>
        {!talking && (
          <button type="button" className="ledger-ask" onClick={openTalk}>
            <Icon name="chat" size={18} />
            {picked ? `${picked.merchant || '고른 내역'}에 대해 말하기` : '가계부에 대해 말하기'}
          </button>
        )}
      </div>
      {talking && <LedgerTalk month={month} picked={picked} onUnpick={unpick} request={request} onRequestSent={requestSent} onClose={() => setTalking(false)} />}
    </div>
  )
}

/** 휴대폰에서는 대화가 화면을 다 덮으므로 뒤로 가기로 닫히게 한다. */
function useTalkHistory(open: boolean, setOpen: (open: boolean) => void): () => void {
  const narrow = useNarrowScreen()
  const pushed = open && narrow
  useEffect(() => {
    if (!pushed) return
    let popped = false
    window.history.pushState({ ledgerTalk: true }, '')
    const onPop = () => {
      popped = true
      setOpen(false)
    }
    window.addEventListener('popstate', onPop)
    return () => {
      window.removeEventListener('popstate', onPop)
      if (!popped && (window.history.state as { ledgerTalk?: boolean } | null)?.ledgerTalk) window.history.back()
    }
  }, [pushed, setOpen])
  return useCallback(() => setOpen(true), [setOpen])
}

/** 채팅방 읽기 메뉴. */
function ScanMenu({ scanning, generating, onScan, onGenerate }: { scanning: boolean; generating: boolean; onScan: (pages: number) => void; onGenerate: () => void }) {
  const [open, setOpen] = useState(false)
  const root = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!open) return
    const onDown = (event: PointerEvent) => {
      if (!root.current?.contains(event.target as Node)) setOpen(false)
    }
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setOpen(false)
    }
    window.addEventListener('pointerdown', onDown)
    window.addEventListener('keydown', onKey)
    return () => {
      window.removeEventListener('pointerdown', onDown)
      window.removeEventListener('keydown', onKey)
    }
  }, [open])
  const run = (pages: number) => {
    setOpen(false)
    onScan(pages)
  }
  return (
    <div className="ledger-menu" ref={root}>
      <button type="button" className="ledger-icon" aria-label="더 보기" aria-haspopup="menu" aria-expanded={open} onClick={() => setOpen(!open)}>
        <Icon name="more" size={18} />
      </button>
      {open && (
        <div role="menu">
          <button type="button" role="menuitem" disabled={scanning} onClick={() => run(1)}>
            지금 읽기
          </button>
          <button type="button" role="menuitem" disabled={scanning} onClick={() => run(300)}>
            지난 기록 읽기
            <i>채팅방을 위로 올리며 빠진 알림까지 찾아요</i>
          </button>
          <button type="button" role="menuitem" disabled={generating} onClick={() => { setOpen(false); onGenerate() }}>
            {generating ? '정산 만드는 중…' : '어제 정산 지금 만들기'}
            <i>모델이 분석을 쓰고 푸시도 보내요(시험용)</i>
          </button>
        </div>
      )}
    </div>
  )
}

function Row({ item, picked, onPick, onChanged, onError }: { item: Transaction; picked: boolean; onPick: () => void; onChanged: () => Promise<unknown>; onError: (message: string) => void }) {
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
    <li className={['ledger-row', item.suspect && 'suspect', picked && 'picked'].filter(Boolean).join(' ')}>
      <span className="ledger-time">{item.occurred_at.slice(11)}</span>
      <button type="button" className="ledger-merchant" aria-pressed={picked} title="고르면 대화에서 이 내역을 가리킵니다" onClick={onPick}>
        <span className="ledger-name">
          <b>{item.merchant || '(가맹점 미확인)'}</b>
          {item.category && <i>{item.category}</i>}
        </span>
        <span className="ledger-meta">
          {[cancel ? '취소' : null, item.installment && item.installment !== '일시불' ? item.installment : null, item.card ? `카드 ${item.card}` : null].filter(Boolean).join(' · ')}
          {item.suspect && <span className="ledger-flag" title={item.suspect}> 확인 필요</span>}
          {item.memo && <span> {item.memo}</span>}
        </span>
      </button>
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
