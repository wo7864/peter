import { Icon } from '../../shared/ui/icons'
import { confirmDialog } from '../../shared/ui/confirmStore'
import { useState, type FormEvent } from 'react'
import type { ScheduleDraft } from '../../shared/types/ScheduleDraft'
import type { ScheduleInfo } from '../../shared/types/ScheduleInfo'
import { intervalLabel, MORNING_MAIL_PRESET, parseTime, repeatLabel, scheduleStatus, timeLabel } from './model'
import type { useSchedules } from './useSchedules'
import './schedules.css'

interface Props {
  schedules: ReturnType<typeof useSchedules>
  /** 예약이 만든 세션을 연다. */
  onOpenSession: (id: string) => void
}

const DEFAULT_INTERVAL = 240
const DEFAULT_TIME = 9 * 60
const MINUTES_PER_DAY = 24 * 60

/**
 * 예약 실행 목록. 방치형 게임처럼 몇 시간마다 들어가 보상을 받는 일이나
 * 매일 아침 메일 정리처럼 정해진 시각에 할 일을 지시문과 함께 등록해 두면
 * 서버가 때마다 새 세션으로 실행한다.
 */
export function SchedulePanel({ schedules, onOpenSession }: Props) {
  const [adding, setAdding] = useState(false)
  const [pending, setPending] = useState<string | null>(null)

  const run = async (schedule: ScheduleInfo) => {
    setPending(schedule.id)
    const session = await schedules.run(schedule.id)
    setPending(null)
    if (session) onOpenSession(session)
  }

  const pause = async (schedule: ScheduleInfo) => {
    setPending(schedule.id)
    await schedules.pause(schedule)
    setPending(null)
  }

  const confirmDelete = async (schedule: ScheduleInfo) => {
    if (await confirmDialog(`"${schedule.name}" 예약을 삭제할까요? 이미 실행한 대화는 남습니다.`, '삭제')) {
      void schedules.remove(schedule.id)
    }
  }

  return (
    <section className="schedule-panel" aria-label="예약 실행">
      <header>
        <span className="schedule-count">{schedules.list.length > 0 ? `예약 ${schedules.list.length}개` : ''}</span>
        <button type="button" className="btn-sm" aria-label="예약 추가" aria-expanded={adding} onClick={() => setAdding((value) => !value)}>
          {adding ? '닫기' : '+ 예약 추가'}
        </button>
      </header>
      {adding && (
        <ScheduleForm
          onSubmit={async (draft) => {
            if (await schedules.create(draft)) setAdding(false)
          }}
        />
      )}
      {schedules.error && <p className="schedule-error">{schedules.error}</p>}
      {schedules.list.length === 0 && !adding ? (
        <p className="schedule-empty">게임 보상 수령이나 아침 메일 정리처럼 반복할 일을 등록하세요.</p>
      ) : (
        <ul className="set-group">
          {schedules.list.map((schedule) => (
            <li key={schedule.id} data-enabled={schedule.enabled}>
              <button
                type="button"
                className="open"
                title={schedule.prompt}
                disabled={!schedule.last_session_id}
                onClick={() => schedule.last_session_id && onOpenSession(schedule.last_session_id)}
              >
                <span className="name">
                  {schedule.running && <span className="running-dot" aria-hidden="true" />}
                  <span className="name-text">{schedule.name}</span>
                </span>
                <span className="meta">
                  {repeatLabel(schedule)} · {scheduleStatus(schedule)}
                </span>
              </button>
              <div className="actions">
                <input
                  type="checkbox"
                  className="switch"
                  title={schedule.enabled ? '끄기' : '켜기'}
                  checked={schedule.enabled}
                  aria-label={`${schedule.name} 켜기`}
                  onChange={(event) => void schedules.update(schedule.id, { enabled: event.target.checked })}
                />
                {schedule.running ? (
                  <button
                    type="button"
                    className="icon"
                    aria-label="일시정지"
                    title="일시정지(실행 중 세션 중단)"
                    disabled={pending === schedule.id}
                    onClick={() => void pause(schedule)}
                  >
                    <svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
                      <path d="M6 5h4v14H6zm8 0h4v14h-4z" />
                    </svg>
                  </button>
                ) : (
                  <button
                    type="button"
                    className="icon"
                    aria-label="지금 실행"
                    title="지금 실행"
                    disabled={pending === schedule.id}
                    onClick={() => void run(schedule)}
                  >
                    <svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
                      <path d="M7 4.5v15l13-7.5z" />
                    </svg>
                  </button>
                )}
                <button
                  type="button"
                  className="icon delete"
                  aria-label="삭제"
                  title="삭제"
                  onClick={() => confirmDelete(schedule)}
                >
                  <Icon name="close" size={16} />
                </button>
              </div>
            </li>
          ))}
        </ul>
      )}
    </section>
  )
}

interface FormProps {
  onSubmit: (draft: ScheduleDraft) => Promise<void>
}

function ScheduleForm({ onSubmit }: FormProps) {
  const [name, setName] = useState('')
  const [prompt, setPrompt] = useState('')
  const [daily, setDaily] = useState(false)
  const [minutes, setMinutes] = useState(DEFAULT_INTERVAL)
  const [time, setTime] = useState(timeLabel(DEFAULT_TIME))
  const [saving, setSaving] = useState(false)
  const dailyAt = parseTime(time)
  const valid = name.trim() !== '' && prompt.trim() !== '' && (daily ? dailyAt !== null : minutes >= 1)

  const usePreset = () => {
    setName(MORNING_MAIL_PRESET.name)
    setPrompt(MORNING_MAIL_PRESET.prompt)
    setDaily(true)
    setTime(timeLabel(MORNING_MAIL_PRESET.daily_at))
  }

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (!valid) return
    setSaving(true)
    await onSubmit(
      daily
        ? { name, prompt, interval_minutes: MINUTES_PER_DAY, daily_at: dailyAt, enabled: true }
        : { name, prompt, interval_minutes: minutes, enabled: true },
    )
    setSaving(false)
  }

  return (
    <form className="schedule-form" onSubmit={(event) => void submit(event)}>
      <button type="button" className="preset" onClick={usePreset}>
        예시: 매일 9시 Gmail 정리·브리핑
      </button>
      <input
        value={name}
        placeholder="이름 (예: 보상 수령)"
        aria-label="예약 이름"
        onChange={(event) => setName(event.target.value)}
      />
      <textarea
        value={prompt}
        rows={4}
        placeholder="에이전트에게 보낼 지시 (예: 에뮬레이터에서 게임을 열고 방치 보상과 일일 보상을 받아줘)"
        aria-label="지시문"
        onChange={(event) => setPrompt(event.target.value)}
      />
      <div className="interval">
        <select
          value={daily ? 'daily' : 'interval'}
          aria-label="반복 방식"
          onChange={(event) => setDaily(event.target.value === 'daily')}
        >
          <option value="interval">간격</option>
          <option value="daily">매일</option>
        </select>
        {daily ? (
          <>
            <input
              type="time"
              required
              value={time}
              aria-label="실행 시각"
              onChange={(event) => setTime(event.target.value)}
            />
            에
          </>
        ) : (
          <>
            <input
              type="number"
              min={1}
              value={minutes}
              aria-label="실행 간격(분)"
              onChange={(event) => setMinutes(Math.max(0, Math.floor(Number(event.target.value) || 0)))}
            />
            분마다
            <span className="interval-hint">{minutes >= 1 ? intervalLabel(minutes) : ''}</span>
          </>
        )}
      </div>
      <button type="submit" disabled={!valid || saving}>
        추가
      </button>
    </form>
  )
}
