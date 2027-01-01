import type { CSSProperties, ReactNode } from 'react'
import type { EventView } from '../../shared/types/EventView'
import type { ScheduleRun } from '../../shared/types/ScheduleRun'
import { Icon } from '../../shared/ui/icons'
import { formatDay, formatReminder, formatTime, formatWhen } from './dates'
import { CREATOR_LABEL, describeRecurrence, startDay } from './model'

interface Props {
  event: EventView
  onEdit: () => void
  onDelete: () => void
  onOpenSession: (id: string) => void
  onClose: () => void
}

/** 일정 상세(PC 팝오버, 휴대폰 하위 화면). */
export function EventDetail({ event, onEdit, onDelete, onOpenSession, onClose }: Props) {
  const reminders = event.reminders.length
    ? event.reminders.map(formatReminder).join(', ') + (event.default_reminders ? ' (캘린더 기본값)' : '')
    : '없음'
  const repeat = describeRecurrence(event.recurrence, startDay(event))
  return (
    <aside className="cal-det" style={{ '--c': event.color } as CSSProperties} aria-label="일정 상세">
      <div className="det-head">
        <div className="ttl">{event.title}</div>
        <button type="button" className="tiny" onClick={onClose} aria-label="닫기">
          <Icon name="close" size={16} />
        </button>
      </div>
      <Row label="일시">{formatWhen(event)}</Row>
      {event.location && <Row label="장소">{event.location}</Row>}
      <Row label="캘린더">
        <span className="chk" />
        {event.source === 'google' ? `Google · ${event.calendar_name}` : event.calendar_name}
        {event.source === 'google' &&
          (event.synced ? <span className="ok-t">✓ 동기화됨</span> : <span className="muted">동기화 대기</span>)}
      </Row>
      <Row label="알림">{reminders}</Row>
      {repeat && <Row label="반복">{repeat}</Row>}
      {event.notes && (
        <Row label="메모">
          <span className="notes">{event.notes}</span>
        </Row>
      )}
      {event.attendees.length > 0 && <Row label="참석자">{event.attendees.join(', ')}</Row>}
      <Origin event={event} onOpenSession={onOpenSession} />
      {event.read_only && <p className="cal-note">읽기 전용 캘린더의 일정이라 고칠 수 없습니다.</p>}
      <div className="acts">
        <button type="button" onClick={onEdit} disabled={event.read_only}>
          수정
        </button>
        <button type="button" onClick={onDelete} disabled={event.read_only}>
          삭제
        </button>
      </div>
    </aside>
  )
}

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="row">
      <span className="k">{label}</span>
      <span className="v">{children}</span>
    </div>
  )
}

function Origin({ event, onOpenSession }: { event: EventView; onOpenSession: (id: string) => void }) {
  const created = new Date(event.created_at)
  const when = `${created.getMonth() + 1}월 ${created.getDate()}일 ${formatTime(created)}`
  const google = event.html_link && (
    <a href={event.html_link} target="_blank" rel="noreferrer">
      Google 캘린더에서 열기 ↗
    </a>
  )
  if (event.created_by !== 'agent') {
    return (
      <div className="src plain">
        <span className="muted">
          {CREATOR_LABEL[event.created_by]} · {when}
        </span>
        {google && <div>{google}</div>}
      </div>
    )
  }
  const session = event.origin_session_id
  return (
    <div className="src">
      <b>✦ 에이전트가 추가</b>
      {session && (
        <>
          {' · '}
          {event.origin_deleted ? (
            <span className="muted">삭제된 대화</span>
          ) : (
            <>세션 “{event.origin_title || '제목 없는 대화'}”</>
          )}
        </>
      )}
      <br />
      <span className="muted">
        {when}
        {event.origin_note ? ` · ${event.origin_note}` : ''}
      </span>
      <div className="src-links">
        {session && !event.origin_deleted && (
          <button type="button" className="link" onClick={() => onOpenSession(session)}>
            → 대화로 이동
          </button>
        )}
        {google}
      </div>
    </div>
  )
}

/** 예약 실행 회차 상세(읽기 전용). 하루에 여러 번 돈 예약은 첫·마지막 시각과 횟수를 보인다. */
export function RunDetail({ runs, onClose }: { runs: ScheduleRun[]; onClose: () => void }) {
  const run = runs[0]
  const last = runs[runs.length - 1]
  const done = runs.filter((item) => item.past).length
  return (
    <aside className="cal-det" aria-label="예약 실행">
      <div className="det-head">
        <div className="ttl">⟳ {run.name}</div>
        <button type="button" className="tiny" onClick={onClose} aria-label="닫기">
          <Icon name="close" size={16} />
        </button>
      </div>
      <Row label="시각">
        {formatDay(new Date(run.at))} {formatTime(new Date(run.at))}
        {runs.length > 1 && ` – ${formatTime(new Date(last.at))}`}
      </Row>
      {runs.length > 1 ? (
        <Row label="횟수">
          {runs.length}번 (실행함 {done}, 실행 예정 {runs.length - done})
        </Row>
      ) : (
        <Row label="상태">{run.past ? '실행함' : '실행 예정'}</Row>
      )}
      <p className="cal-note">예약 실행은 캘린더에 겹쳐 보이기만 합니다. 바꾸려면 작업 공간의 예약 패널을 쓰세요.</p>
    </aside>
  )
}
