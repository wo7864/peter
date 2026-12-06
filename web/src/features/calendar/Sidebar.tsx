import { useEffect, useState, type CSSProperties } from 'react'
import {
  getNotificationPermission,
  requestNotificationPermission,
  sendTestNotification,
  type NotificationPermissionState,
} from '../../shared/platform/notify'
import {
  disablePush,
  enablePush,
  getPushState,
  pushSupported,
  sendTestPush,
  type PushState,
} from '../../shared/platform/push'
import { isTauri } from '../../shared/platform/runtime'
import type { CalendarView } from '../../shared/types/CalendarView'
import type { SyncStatus } from '../../shared/types/SyncStatus'
import { WEEKDAYS, addMonths, formatAgo, fromKey, monthWeeks, todayKey } from './dates'

interface Props {
  token: string
  date: string
  calendars: CalendarView[]
  sync: SyncStatus | null
  showSchedules: boolean
  onAdd: () => void
  onPickDate: (day: string) => void
  onToggleCalendar: (calendar: CalendarView) => void
  onToggleSchedules: () => void
  onSyncNow: () => void
  onOpenSettings: () => void
}

export function CalendarSidebar(props: Props) {
  const { calendars, sync } = props
  const local = calendars.filter((calendar) => calendar.source === 'local')
  const google = calendars.filter((calendar) => calendar.source === 'google' && calendar.enabled)
  return (
    <aside className="cal-side">
      <button type="button" className="cal-add" onClick={props.onAdd}>
        + 일정 추가
      </button>
      <MiniMonth date={props.date} onPick={props.onPickDate} />
      <h4>Peter</h4>
      {local.map((calendar) => (
        <Layer key={calendar.id} calendar={calendar} onToggle={props.onToggleCalendar} />
      ))}
      <h4>
        <span>
          <span className="g" aria-hidden="true">
            G
          </span>{' '}
          Google
        </span>
        <button type="button" className="tiny" onClick={props.onOpenSettings}>
          설정
        </button>
      </h4>
      {google.map((calendar) => (
        <Layer key={calendar.id} calendar={calendar} onToggle={props.onToggleCalendar} />
      ))}
      {google.length === 0 && <p className="cal-note">{googleHint(sync)}</p>}
      <SyncLine sync={sync} onSyncNow={props.onSyncNow} />
      <h4>겹쳐 보기</h4>
      <label className="layer">
        <input type="checkbox" checked={props.showSchedules} onChange={props.onToggleSchedules} />
        <span className="chk dashed" />
        예약 실행
      </label>
      <NotificationSettings token={props.token} />
    </aside>
  )
}

/** 비서 알림 설정(Web Push 또는 브라우저·데스크톱 알림). 휴대폰은 더보기 > 알림에서도 연다. */
export function NotificationSettings({ token }: { token: string }) {
  return pushSupported() || isPushInstallable() ? <PushNotice token={token} /> : <BrowserNotice />
}

/**
 * 백그라운드 탭·트레이 상주 시 비서 알림에 쓰는 OS/브라우저 알림 상태.
 * Chrome은 클릭 없이 한 권한 요청을 조용히 넘기는 일이 많아 버튼으로 켠다.
 */
function BrowserNotice() {
  const desktop = isTauri()
  const [permission, setPermission] = useState<NotificationPermissionState>(() =>
    desktop ? 'granted' : 'Notification' in window ? Notification.permission : 'unsupported',
  )

  useEffect(() => {
    let cancelled = false
    void getNotificationPermission().then((state) => {
      if (!cancelled) setPermission(state)
    })
    return () => {
      cancelled = true
    }
  }, [])

  if (permission === 'unsupported') return null
  return (
    <>
      <h4>{desktop ? '데스크톱 알림' : '브라우저 알림'}</h4>
      {permission === 'granted' && (
        <>
          <p className="cal-note">
            {desktop
              ? '켜짐 · 창을 닫아 트레이에 두어도 OS 알림으로 알려 드립니다.'
              : '켜짐 · 다른 탭에 있어도 알려 드립니다.'}
          </p>
          {desktop && (
            <button type="button" onClick={() => void sendTestNotification(todayKey())}>
              테스트 알림 보내기
            </button>
          )}
        </>
      )}
      {permission === 'default' && (
        <button type="button" onClick={() => void requestNotificationPermission().then(setPermission)}>
          {desktop ? '데스크톱 알림 켜기' : '브라우저 알림 켜기'}
        </button>
      )}
      {permission === 'denied' && (
        <p className="cal-note">
          {desktop
            ? '차단됨 · Windows 알림 설정에서 Peter 알림을 허용하세요.'
            : '차단됨 · 주소창 왼쪽의 사이트 설정에서 알림을 허용하세요.'}
        </p>
      )}
    </>
  )
}

/** iOS Safari 탭처럼 홈 화면에 추가하면 푸시를 받을 수 있는 경우. */
function isPushInstallable(): boolean {
  return !isTauri() && typeof window !== 'undefined' && !('PushManager' in window) && /iPhone|iPad|iPod/.test(navigator.userAgent)
}

/**
 * 홈 화면 앱(아이폰 PWA)·Web Push를 지원하는 브라우저의 알림. 서버가 비서 알림을 푸시로 보내
 * 앱을 닫아 두거나 잠금화면이어도 OS 알림으로 받는다.
 */
function PushNotice({ token }: { token: string }) {
  const [state, setState] = useState<PushState | null>(null)
  const [busy, setBusy] = useState(false)
  const [message, setMessage] = useState<string | null>(null)

  useEffect(() => {
    let cancelled = false
    void getPushState().then((next) => {
      if (!cancelled) setState(next)
    })
    return () => {
      cancelled = true
    }
  }, [])

  const run = async (action: () => Promise<void>) => {
    setBusy(true)
    setMessage(null)
    try {
      await action()
    } catch (cause) {
      setMessage(`실패했습니다: ${cause instanceof Error ? cause.message : String(cause)}`)
    } finally {
      setBusy(false)
    }
  }

  if (state === null) return null
  // 서비스 워커가 없는 환경(개발 서버 등)은 기존 브라우저 알림을 쓴다.
  if (state === 'unsupported') return <BrowserNotice />
  return (
    <>
      <h4>푸시 알림</h4>
      {state === 'needs-install' && (
        <p className="cal-note">
          공유 버튼 → <b>홈 화면에 추가</b>로 설치한 Peter 앱에서 알림을 켤 수 있어요.
        </p>
      )}
      {state === 'off' && (
        <>
          <p className="cal-note">앱을 닫아 두거나 잠금화면이어도 일정 알림을 받습니다.</p>
          <button type="button" disabled={busy} onClick={() => void run(async () => setState(await enablePush(token)))}>
            알림 켜기
          </button>
        </>
      )}
      {state === 'on' && (
        <>
          <p className="cal-note">켜짐 · 이 기기로 일정 알림을 보냅니다.</p>
          <button
            type="button"
            disabled={busy}
            onClick={() =>
              void run(async () => {
                const sent = await sendTestPush(token)
                setMessage(sent > 0 ? '테스트 알림을 보냈습니다.' : '보내지 못했습니다. 알림을 껐다 다시 켜 보세요.')
              })
            }
          >
            테스트 알림 보내기
          </button>
          <button type="button" disabled={busy} onClick={() => void run(async () => setState(await disablePush(token)))}>
            알림 끄기
          </button>
        </>
      )}
      {state === 'denied' && <p className="cal-note">차단됨 · 설정 → 알림 → Peter에서 알림을 허용하세요.</p>}
      {message && <p className="cal-note">{message}</p>}
    </>
  )
}

function googleHint(sync: SyncStatus | null): string {
  if (sync?.state === 'not_configured') return 'Google 캘린더가 연결되지 않았습니다. 설정에서 연결 방법을 확인하세요.'
  if (sync?.state === 'needs_reconnect') return '다시 연결이 필요합니다.'
  return '가져온 캘린더가 없습니다.'
}

function Layer({ calendar, onToggle }: { calendar: CalendarView; onToggle: (calendar: CalendarView) => void }) {
  return (
    <label className="layer" style={{ '--c': calendar.color } as CSSProperties}>
      <input type="checkbox" checked={calendar.visible} onChange={() => onToggle(calendar)} />
      <span className="chk" />
      <span className="layer-name">{calendar.name}</span>
      {calendar.agent_default && <span className="pill">에이전트 기본</span>}
      {calendar.read_only && <span className="pill">읽기 전용</span>}
    </label>
  )
}

function SyncLine({ sync, onSyncNow }: { sync: SyncStatus | null; onSyncNow: () => void }) {
  if (!sync || sync.state === 'not_configured') return null
  const text = {
    idle: sync.last_synced_at ? `${formatAgo(sync.last_synced_at)} 동기화` : '동기화 대기',
    syncing: '동기화 중…',
    error: '동기화 실패',
    needs_reconnect: '다시 연결 필요',
  }[sync.state]
  return (
    <div className={`sync ${sync.state}`} title={sync.message ?? undefined}>
      <span className="dot" />
      {text} ·{' '}
      <button type="button" className="link" onClick={onSyncNow} disabled={sync.state === 'syncing'}>
        지금 동기화
      </button>
    </div>
  )
}

function MiniMonth({ date, onPick }: { date: string; onPick: (day: string) => void }) {
  const month = date.slice(0, 7)
  const today = todayKey()
  const first = fromKey(`${month}-01`)
  return (
    <div className="mini-wrap">
      <div className="mini-head">
        <button type="button" className="tiny" onClick={() => onPick(addMonths(date, -1))} aria-label="이전 달">
          ‹
        </button>
        <span>
          {first.getFullYear()}년 {first.getMonth() + 1}월
        </span>
        <button type="button" className="tiny" onClick={() => onPick(addMonths(date, 1))} aria-label="다음 달">
          ›
        </button>
      </div>
      <div className="mini">
        {WEEKDAYS.map((day) => (
          <span key={day} className="w">
            {day}
          </span>
        ))}
        {monthWeeks(date)
          .flat()
          .map((day) => (
            <button
              type="button"
              key={day}
              className={[
                day.slice(0, 7) !== month ? 'o' : '',
                day === today ? 'td' : '',
                day === date ? 'sel' : '',
              ].join(' ')}
              onClick={() => onPick(day)}
            >
              {fromKey(day).getDate()}
            </button>
          ))}
      </div>
    </div>
  )
}
