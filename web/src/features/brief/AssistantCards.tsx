import { useState } from 'react'
import { usePolled } from '../../shared/api/usePolled'
import { postJson } from '../../shared/api/http'
import { Icon, type IconName } from '../../shared/ui/icons'
import { showToast } from '../../shared/ui/toastStore'
import { pushSupported, resetPush } from '../../shared/platform/push'
import { clock, type Suggestion, type WakeSummary } from './model'
import { ReportStatus } from './ReportStatus'
import './assistantCards.css'

interface Delivery {
  kind: 'report' | 'suggestion'
  at: number
  accepted: number | null
  retry: boolean
  /** 휴대폰 서비스 워커가 알림을 띄웠다고 알려 온 시각 */
  received?: number | null
}

function deliveryLabel(item: Delivery) {
  if (item.accepted === null) return '서버 푸시 꺼짐'
  if (!item.accepted) return '접수 실패'
  if (item.received) return `휴대폰 표시 확인 ${clock(item.received)}`
  // 보낸 지 2분이 지나도 표시 기록이 없으면 휴대폰에 안 떴을 수 있다.
  if (Date.now() - item.at > 2 * 60_000) return `접수 ${item.accepted}건 · 표시 기록 없음`
  return `구독 ${item.accepted}건 접수`
}

/** 최근 접수된 푸시가 둘 이상인데 하나도 표시 기록이 없으면 구독이 죽은 것으로 본다. */
function looksDead(list: Delivery[]) {
  const old = list.filter((item) => item.accepted && Date.now() - item.at > 2 * 60_000)
  return old.length >= 2 && old.every((item) => !item.received)
}

function ResetPush({ refresh }: { refresh: () => Promise<void> }) {
  const [busy, setBusy] = useState(false)
  if (!pushSupported()) return <p>휴대폰의 Peter 앱에서 이 설정을 열면 알림을 다시 등록할 수 있어요.</p>
  return (
    <p>
      <button
        type="button"
        disabled={busy}
        onClick={() => {
          setBusy(true)
          void resetPush()
            .then((state) => showToast(state === 'on' ? '이 기기 알림을 새로 등록했어요.' : '알림 권한을 허용해 주세요.', state === 'on' ? 'info' : 'error'))
            .catch((cause) => showToast(`다시 등록하지 못했어요: ${cause instanceof Error ? cause.message : String(cause)}`, 'error'))
            .finally(() => {
              setBusy(false)
              void refresh()
            })
        }}
      >
        이 기기 알림 다시 등록
      </button>
    </p>
  )
}

export function DeliveryHistory() {
  const { data, error, refresh } = usePolled<Delivery[]>('/api/brief/deliveries', { intervalMs: 30_000, errorLabel: '푸시 기록을 읽지 못했어요' })
  const latest = data?.[0]
  const status = error && <ReportStatus label="푸시 기록" cached={!!latest} error={error} refresh={refresh} />
  if (!latest) return status
  return (
    <details className="pt-history">
      <summary>
        <span>최근 푸시 기록</span>
        {latest && <small data-failed={!latest.accepted || undefined}>{deliveryLabel(latest)}</small>}
      </summary>
      {status}
      <ul>
        {data?.map((item, i) => (
          <li key={item.at + ':' + i}>
            <time>{new Date(item.at).toLocaleDateString('ko-KR', { month: 'numeric', day: 'numeric' })} {clock(item.at)}</time>
            <span>{item.kind === 'report' ? '아침 보고' : '제안'}{item.retry && ' 재시도'}</span>
            <span>{deliveryLabel(item)}</span>
          </li>
        ))}
      </ul>
      <small>‘접수’는 푸시 서비스가 받았다는 뜻이고, ‘휴대폰 표시 확인’은 휴대폰 앱이 알림을 띄웠다고 알려 온 경우예요.</small>
      {data && looksDead(data) && (
        <>
          <p>최근 알림이 접수됐지만 휴대폰에 표시됐다는 기록이 없어요. 구독이 끊겼을 수 있으니 휴대폰의 Peter 앱에서 다시 등록해 주세요. 그래도 안 되면 설정 → 알림 → Peter와 집중 모드를 확인해 주세요.</p>
          <ResetPush refresh={refresh} />
        </>
      )}
      {latest?.accepted === 0 && <p>아래 푸시 알림 설정에서 기기 구독을 확인해 주세요. 접수된 기기가 없으면 2분 뒤 유효한 알림만 한 번 더 보내요.</p>}
    </details>
  )
}

type Refresh = () => Promise<void>
type WakeAction = 'awake' | 'rest' | 'resume'

function wakeText(wake: WakeSummary, reported: number | null) {
  if (wake.paused_until) return `${clock(wake.paused_until)}까지 쉬는 중`
  if (wake.at) return `${clock(wake.at)} ${wake.manual ? '기상 기록' : '기상 추정'}`
  if (wake.pending) return 'PC 활동을 확인하고 있어요'
  if (reported) return `${clock(reported)} 아침 보고`
  if (wake.quiet_until) return `${wake.quiet_until}까지 조용한 시간`
  return '첫 PC 활동을 기다리고 있어요'
}

function wakeDetail(wake: WakeSummary, reported: number | null) {
  if (wake.paused_until) return '오늘 기상 기록을 지웠어요. 그동안 아침 보고와 새 제안을 미뤄요.'
  if (reported) return '오늘 아침 보고를 작성했어요. 시각을 고쳐도 다시 보내지 않아요.'
  if (wake.quiet_until) return '조용한 시간이 끝난 뒤 보고해요.'
  if (wake.waiting_for_return) return `다시 PC를 사용하거나 ${wake.fallback}이 되면 보고해요.`
  if (wake.at) return '곧 아침 보고를 준비할게요.'
  if (wake.pending) return '2분간 활동이 이어지면 첫 입력 시각을 기록해요.'
  return `${wake.from}부터 감지하고, 활동이 없어도 ${wake.fallback}에 보고해요.`
}

interface WakeProps {
  wake: WakeSummary
  now: number
  reported: number | null
  refresh: Refresh
  settings: () => void
}

export function WakeCard({ wake, now, reported, refresh, settings }: WakeProps) {
  const [open, setOpen] = useState(false)
  const [time, setTime] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const update = async (action: WakeAction, value?: string) => {
    if (busy) return
    setBusy(true)
    setError('')
    try {
      await postJson('/api/brief/wake', { date: wake.date, action, time: value })
      setTime(null)
      setOpen(false)
      showToast(action === 'rest' ? '두 시간 뒤부터 다시 확인할게요.' : action === 'resume' ? '기상 감지를 재개했어요.' : '기상 시각을 기록했어요.')
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : '기록하지 못했어요. 다시 시도해 주세요.')
    } finally {
      await refresh()
      setBusy(false)
    }
  }
  return (
    <section className="pt-wake" aria-label="기상과 아침 보고">
      <div className="pt-wake-row">
        <button type="button" className="pt-wake-toggle" aria-expanded={open} onClick={() => setOpen(!open)}>
          <Icon name="clock" size={16} />
          <span>{wakeText(wake, reported)}</span>
          <Icon name="caret" size={14} />
        </button>
        {wake.paused_until ? (
          <button className="pt-wake-link" type="button" disabled={busy} onClick={() => void update('resume')}>다시 켜기</button>
        ) : !wake.at && !reported ? (
          <button className="pt-wake-link" type="button" disabled={busy} onClick={() => void update('awake')}>일어났어요</button>
        ) : (
          <button className="pt-wake-link" type="button" onClick={() => setOpen(!open)}>{open ? '접기' : '시각 수정'}</button>
        )}
      </div>
      {open && (
        <div className="pt-wake-body">
          <p>{wakeDetail(wake, reported)}</p>
          {wake.typical && <p>지난 7일 중 {wake.days}일의 기상 기록 중앙값은 <strong>{wake.typical}</strong>예요.</p>}
          <form onSubmit={(event) => { event.preventDefault(); void update('awake', time ?? clock(wake.at ?? now)) }}>
            <label>오늘 기상 <input type="time" max={clock(now)} required disabled={busy} value={time ?? clock(wake.at ?? now)} onChange={(e) => setTime(e.target.value)} /></label>
            <button type="submit" disabled={busy}>저장</button>
          </form>
          <div className="pt-wake-actions">
            {!wake.paused_until && <button type="button" disabled={busy} onClick={() => void update('rest')}>{wake.at ? '기록 취소 · 2시간 더 쉬기' : '2시간 더 쉬기'}</button>}
            <button type="button" onClick={settings}>알림 설정</button>
          </div>
        </div>
      )}
      {error && <p className="pt-error" role="alert">{error}</p>}
    </section>
  )
}

const LINKS: Partial<Record<Suggestion['topic'], [string, string, IconName]>> = {
  interview: ['#calendar', '일정 보기', 'calendar'],
  jobs: ['#jobs', '지원 현황', 'jobs'],
  quota: ['#tokens', '토큰 보기', 'tokens'],
}

type ResponseAction = 'accept' | 'skip' | 'snooze'

interface SuggestionProps {
  item: Suggestion
  now: number
  refresh: Refresh
  onOpen: (href: string) => void
  onAccept: () => void
  connected: boolean
}

export function SuggestionCard({ item, now, refresh, onOpen, onAccept, connected }: SuggestionProps) {
  const [busy, setBusy] = useState(false)
  const link = LINKS[item.topic]
  const respond = async (action: ResponseAction) => {
    if (busy) return
    setBusy(true)
    try {
      await postJson('/api/brief/dismiss', { id: item.id, action })
      if (action === 'accept') onAccept()
      if (action === 'skip') showToast('오늘은 같은 종류의 제안을 쉬어 갈게요.')
      if (action === 'snooze') showToast('30분 뒤에 한 번 더 알려드릴게요.')
    } catch (cause) {
      showToast(cause instanceof Error ? cause.message : '제안을 처리하지 못했어요.', 'error')
    } finally {
      await refresh()
      setBusy(false)
    }
  }
  return (
    <section className="pt-ask pt-suggestion" aria-label="Peter의 제안" aria-busy={busy}>
      <div className="pt-advice">
        <small><Icon name={link?.[2] ?? 'chat'} size={15} /> {item.reminded ? '다시 알림' : 'Peter의 제안'} · {clock(item.at)}</small>
        <strong>{item.question}</strong>
        <div className="pt-advice-detail">
          <small>{item.detail}</small>
          {link && <button type="button" onClick={() => onOpen(link[0])}>{link[1]} <Icon name="chevron" size={13} /></button>}
        </div>
      </div>
      <div className="pt-options">
        <button type="button" className="pt-first" disabled={busy || !connected} onClick={() => void respond('accept')}>{item.label || '좋아요'}</button>
        {!item.reminded && item.until > now + 30 * 60_000 && (
          <button type="button" disabled={busy} onClick={() => void respond('snooze')}>30분 뒤</button>
        )}
        <button type="button" disabled={busy} onClick={() => void respond('skip')}>건너뛰기</button>
      </div>
    </section>
  )
}
