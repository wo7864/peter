import { useState, type FormEvent } from 'react'
import type { ScheduleDraft } from '../../shared/types/ScheduleDraft'
import type { ScheduleInfo } from '../../shared/types/ScheduleInfo'
import { intervalLabel, scheduleStatus } from './model'
import type { useSchedules } from './useSchedules'
import './schedules.css'

interface Props {
  schedules: ReturnType<typeof useSchedules>
  /** 예약이 만든 세션을 연다. */
  onOpenSession: (id: string) => void
}

const DEFAULT_INTERVAL = 240

/**
 * 예약 실행 목록. 방치형 게임처럼 몇 시간마다 들어가 보상을 받는 일을
 * 지시문과 간격으로 등록해 두면 서버가 때마다 새 세션으로 실행한다.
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

  const confirmDelete = (schedule: ScheduleInfo) => {
    if (window.confirm(`"${schedule.name}" 예약을 삭제할까요? 이미 실행한 대화는 남습니다.`)) {
      void schedules.remove(schedule.id)
    }
  }

  return (
    <section className="schedule-panel" aria-label="예약 실행">
      <header>
        <h2>예약 실행</h2>
        <button
          type="button"
          className="icon"
          aria-label="예약 추가"
          title="예약 추가"
          aria-expanded={adding}
          onClick={() => setAdding((value) => !value)}
        >
          {adding ? '×' : '+'}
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
        <p className="schedule-empty">방치형 게임 보상 수령처럼 반복할 일을 등록하세요.</p>
      ) : (
        <ul>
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
                  {intervalLabel(schedule.interval_minutes)} · {scheduleStatus(schedule)}
                </span>
              </button>
              <div className="actions">
                <label className="toggle" title={schedule.enabled ? '끄기' : '켜기'}>
                  <input
                    type="checkbox"
                    checked={schedule.enabled}
                    aria-label={`${schedule.name} 켜기`}
                    onChange={(event) => void schedules.update(schedule.id, { enabled: event.target.checked })}
                  />
                  <span aria-hidden="true" />
                </label>
                <button
                  type="button"
                  className="icon"
                  aria-label="지금 실행"
                  title="지금 실행"
                  disabled={schedule.running || pending === schedule.id}
                  onClick={() => void run(schedule)}
                >
                  <svg width="12" height="12" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true">
                    <path d="M7 4.5v15l13-7.5z" />
                  </svg>
                </button>
                <button
                  type="button"
                  className="icon delete"
                  aria-label="삭제"
                  title="삭제"
                  onClick={() => confirmDelete(schedule)}
                >
                  ×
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
  const [minutes, setMinutes] = useState(DEFAULT_INTERVAL)
  const [saving, setSaving] = useState(false)
  const valid = name.trim() !== '' && prompt.trim() !== '' && minutes >= 1

  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (!valid) return
    setSaving(true)
    await onSubmit({ name, prompt, interval_minutes: minutes, enabled: true })
    setSaving(false)
  }

  return (
    <form className="schedule-form" onSubmit={(event) => void submit(event)}>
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
      <label className="interval">
        <input
          type="number"
          min={1}
          value={minutes}
          aria-label="실행 간격(분)"
          onChange={(event) => setMinutes(Math.max(0, Math.floor(Number(event.target.value) || 0)))}
        />
        분마다
        <span className="interval-hint">{minutes >= 1 ? intervalLabel(minutes) : ''}</span>
      </label>
      <button type="submit" disabled={!valid || saving}>
        추가
      </button>
    </form>
  )
}
