import { useEffect, useState, type CSSProperties, type ReactNode } from 'react'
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
import { Icon } from '../../shared/ui/icons'
import type { CalendarView } from '../../shared/types/CalendarView'
import type { SyncStatus } from '../../shared/types/SyncStatus'
import { formatAgo, todayKey } from './dates'

interface Props {
  calendars: CalendarView[]
  sync: SyncStatus | null
  showSchedules: boolean
  onToggleCalendar: (calendar: CalendarView) => void
  onToggleSchedules: () => void
  onSyncNow: () => void
  onOpenSettings: () => void
}

/** 휴대폰 ⚙ 시트: 보이는 캘린더, Google 동기화, 예약 실행 겹쳐 보기. */
export function CalendarSidebar(props: Props) {
  const { calendars, sync } = props
  const local = calendars.filter((calendar) => calendar.source === 'local')
  const google = calendars.filter((calendar) => calendar.source === 'google' && calendar.enabled)
  return (
    <aside className="cal-side">
      <h4 className="set-title">Peter</h4>
      <div className="set-group">
        {local.map((calendar) => (
          <Layer key={calendar.id} calendar={calendar} onToggle={props.onToggleCalendar} />
        ))}
      </div>
      <h4 className="set-title">Google</h4>
      <div className="set-group">
        {google.map((calendar) => (
          <Layer key={calendar.id} calendar={calendar} onToggle={props.onToggleCalendar} />
        ))}
        {google.length === 0 && (
          <div className="set-row">
            <span className="set-row-main"><small>{googleHint(sync)}</small></span>
          </div>
        )}
        <SyncLine sync={sync} onSyncNow={props.onSyncNow} />
        <button type="button" className="set-row" onClick={props.onOpenSettings}>
          <span className="set-row-main"><b>캘린더 설정</b></span>
          <span className="set-chev"><Icon name="chevron" size={16} /></span>
        </button>
      </div>
      <h4 className="set-title">겹쳐 보기</h4>
      <div className="set-group">
        <label className="set-row">
          <span className="set-row-main"><b>예약 실행</b></span>
          <input type="checkbox" className="switch" checked={props.showSchedules} onChange={props.onToggleSchedules} />
        </label>
      </div>
    </aside>
  )
}

/** 비서 알림 설정(Web Push 또는 브라우저·데스크톱 알림). 휴대폰은 더보기 > 알림에서도 연다. */
export function NotificationSettings() {
  return pushSupported() || isPushInstallable() ? <PushNotice /> : <BrowserNotice />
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
  const text =
    permission === 'granted'
      ? desktop ? '켜짐 · 창을 닫아 트레이에 두어도 OS 알림으로 알려요' : '켜짐 · 다른 탭에 있어도 알려요'
      : permission === 'denied'
        ? desktop ? '차단됨 · Windows 알림 설정에서 Peter를 허용하세요' : '차단됨 · 주소창 왼쪽 사이트 설정에서 알림을 허용하세요'
        : '꺼짐'
  return (
    <NoticeRow title={desktop ? '데스크톱 알림' : '브라우저 알림'} text={text} tone={permission === 'granted' ? 'ok' : permission === 'denied' ? 'error' : undefined}>
      {permission === 'granted' && desktop && (
        <button type="button" className="btn-sm" onClick={() => void sendTestNotification(todayKey())}>
          테스트 알림 보내기
        </button>
      )}
      {permission === 'default' && (
        <button type="button" className="btn-sm btn-pri" onClick={() => void requestNotificationPermission().then(setPermission)}>
          {desktop ? '데스크톱 알림 켜기' : '브라우저 알림 켜기'}
        </button>
      )}
    </NoticeRow>
  )
}

/** 알림 상태 한 줄: 제목과 상태, 오른쪽에 동작 버튼. */
function NoticeRow({ title, text, tone, note, children }: { title: string; text: string; tone?: 'ok' | 'error'; note?: string | null; children?: ReactNode }) {
  return (
    <>
      <div className="set-group notice-group">
        <div className="set-row">
          <span className="set-lead"><Icon name="bell" size={16} /></span>
          <span className="set-row-main">
            <b>{title}</b>
            <small>{tone && <span className="set-dot" data-tone={tone} />}{text}</small>
          </span>
          {children && <span className="notice-actions">{children}</span>}
        </div>
      </div>
      {note && <p className="set-note">{note}</p>}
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
function PushNotice() {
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
  const text = {
    'needs-install': '공유 → 홈 화면에 추가로 설치한 Peter 앱에서 켤 수 있어요',
    off: '꺼짐 · 켜면 앱을 닫아도 제안과 일정 알림을 받아요',
    on: '켜짐 · 이 기기로 제안과 일정 알림을 보내요',
    denied: '차단됨 · 설정 → 알림 → Peter에서 허용하세요',
  }[state]
  return (
    <NoticeRow title="푸시 알림" text={text} tone={state === 'on' ? 'ok' : state === 'denied' ? 'error' : undefined} note={message}>
      {state === 'off' && (
        <button type="button" className="btn-sm btn-pri" disabled={busy} onClick={() => void run(async () => setState(await enablePush()))}>
          알림 켜기
        </button>
      )}
      {state === 'on' && (
        <>
          <button
            type="button"
            className="btn-sm"
            disabled={busy}
            onClick={() =>
              void run(async () => {
                const sent = await sendTestPush()
                setMessage(sent > 0 ? '테스트 알림을 보냈습니다.' : '보내지 못했습니다. 알림을 껐다 다시 켜 보세요.')
              })
            }
          >
            테스트
          </button>
          <button type="button" className="btn-sm" disabled={busy} onClick={() => void run(async () => setState(await disablePush()))}>
            끄기
          </button>
        </>
      )}
    </NoticeRow>
  )
}

function googleHint(sync: SyncStatus | null): string {
  if (sync?.state === 'not_configured') return 'Google 캘린더가 연결되지 않았습니다. 설정에서 연결 방법을 확인하세요.'
  if (sync?.state === 'needs_reconnect') return '다시 연결이 필요합니다.'
  return '가져온 캘린더가 없습니다.'
}

function Layer({ calendar, onToggle }: { calendar: CalendarView; onToggle: (calendar: CalendarView) => void }) {
  const tags = [calendar.agent_default && '에이전트 기본', calendar.read_only && '읽기 전용'].filter(Boolean).join(' · ')
  return (
    <label className="set-row" style={{ '--c': calendar.color } as CSSProperties}>
      <span className="set-dot cal-layer-dot" />
      <span className="set-row-main">
        <b>{calendar.name}</b>
        {tags && <small>{tags}</small>}
      </span>
      <input type="checkbox" className="switch" checked={calendar.visible} onChange={() => onToggle(calendar)} />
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
    <div className="set-row" title={sync.message ?? undefined}>
      <span className="set-row-main">
        <b>동기화</b>
        <small>
          <span className="set-dot" data-tone={sync.state === 'idle' ? 'ok' : sync.state === 'syncing' ? 'warn' : 'error'} />
          {text}
        </small>
      </span>
      <button type="button" className="btn-sm" onClick={onSyncNow} disabled={sync.state === 'syncing'}>
        지금 동기화
      </button>
    </div>
  )
}
