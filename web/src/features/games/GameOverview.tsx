import { useState } from 'react'
import type { GameInfo } from '../../shared/types/GameInfo'
import type { ScheduleInfo } from '../../shared/types/ScheduleInfo'
import type { ToolsetInfo } from '../../shared/types/ToolsetInfo'
import { repeatLabel, scheduleStatus } from '../schedules/model'
import type { useSchedules } from '../schedules/useSchedules'
import { sessionTime } from '../sessions/model'
import { milestoneDone } from './journal'
import { useGameJournal, useGameStatus } from './useGuide'

/** 이 게임의 도구를 부르라고 지시하는 예약. 예약에는 게임 표시가 없어 지시문으로 고른다. */
function gameSchedules(schedules: ScheduleInfo[], toolset: ToolsetInfo | undefined): ScheduleInfo[] {
  const tools = toolset?.tools.map((tool) => tool.name) ?? []
  return schedules.filter((schedule) => tools.some((name) => schedule.prompt.includes(name)))
}

const number = (value: number | null) => (value === null ? '?' : value.toLocaleString('ko-KR'))

/** 지금 판과 자동 플레이. 실시간 화면은 오른쪽 기기 패널이 보여 준다. */
export function GameOverview({
  token,
  game,
  toolset,
  schedules,
  onOpenSession,
}: {
  token: string
  game: GameInfo
  toolset: ToolsetInfo | undefined
  schedules: ReturnType<typeof useSchedules>
  onOpenSession: (id: string) => void
}) {
  return (
    <div className="overview-tab">
      <StatusCard token={token} game={game} />
      <EndingCard token={token} game={game} />
      <AutoPlayCard
        list={gameSchedules(schedules.list, toolset)}
        error={schedules.error}
        schedules={schedules}
        onOpenSession={onOpenSession}
      />
    </div>
  )
}

/** `화면: 상점` 다음 줄 `화면 글: a / b` 요약에서 화면 글 줄만 꺼낸다. */
function screenTexts(summary: string): string[] {
  const marker = '화면 글: '
  const at = summary.indexOf(marker)
  if (at < 0) return []
  return summary
    .slice(at + marker.length)
    .split(' / ')
    .map((text) => text.trim())
    .filter(Boolean)
}

function StatusCard({ token, game }: { token: string; game: GameInfo }) {
  const { status, error, loading, refresh } = useGameStatus(token, game.id)
  const live = status?.hud_live ?? false
  // 서버가 기억한 마지막 정보칸 값. 상점·게임 오버 화면에서도 보인다.
  const hud = status?.hud_read_at != null ? status : null
  const texts = status && !live ? screenTexts(status.summary) : []

  return (
    <section className="overview-card">
      <div className="overview-card-head">
        <h3>지금 판</h3>
        {status && <span className="screen-pill">{status.screen}</span>}
        {hud?.warning && live && <span className="screen-pill warn">경고 지역</span>}
        <button type="button" className="overview-refresh" disabled={loading} onClick={refresh}>
          {loading ? '읽는 중…' : '다시 읽기'}
        </button>
      </div>
      {error && <p className="overview-error">{error}</p>}
      <dl className="stat-grid" data-stale={!live}>
        <div>
          <dt>레벨</dt>
          <dd>{hud ? number(hud.level) : '—'}</dd>
        </div>
        <div>
          <dt>BP</dt>
          <dd>{hud ? number(hud.battle_points) : '—'}</dd>
        </div>
        <div>
          <dt>돈</dt>
          <dd>{hud ? (hud.money === null ? '?' : `${number(hud.money)}G`) : '—'}</dd>
        </div>
        <div>
          <dt>적정 LV</dt>
          <dd>{hud ? number(hud.area_level) : '—'}</dd>
        </div>
      </dl>
      {hud?.bonus && <p className="overview-line">지역 보너스: {hud.bonus}</p>}
      <p className="overview-meta">
        {hud?.hud_read_at != null
          ? live
            ? `${sessionTime(hud.hud_read_at)}에 읽음`
            : `${sessionTime(hud.hud_read_at)} 지도 화면에서 읽은 값 · 지금은 ${status?.screen ?? ''} 화면`
          : status
            ? '서버가 켜진 뒤 아직 지도 화면을 읽지 못했습니다. 게임이 지도로 돌아오면 채워집니다.'
            : '화면을 읽는 중…'}
      </p>
      {texts.length > 0 && (
        <details className="screen-texts">
          <summary>화면 글 {texts.length}줄 보기</summary>
          <ul>
            {texts.map((text, index) => (
              <li key={index}>{text}</li>
            ))}
          </ul>
        </details>
      )}
    </section>
  )
}

/** 엔딩까지의 단계. 진행 기록에 `보스 N 격파`가 있으면 체크한다. */
function EndingCard({ token, game }: { token: string; game: GameInfo }) {
  const journal = useGameJournal(token, game.id)
  if (game.milestones.length === 0) return null
  const text = journal.data?.text ?? ''
  const done = game.milestones.filter((milestone) => milestoneDone(text, milestone)).length

  return (
    <section className="overview-card">
      <div className="overview-card-head">
        <h3>엔딩까지</h3>
        <span className="overview-count">
          {done} / {game.milestones.length}
        </span>
      </div>
      {journal.error && <p className="overview-error">{journal.error}</p>}
      <ol className="milestones">
        {game.milestones.map((milestone, index) => {
          const reached = milestoneDone(text, milestone)
          return (
            <li key={milestone.title} data-done={reached} data-goal={index === game.milestones.length - 1}>
              <span className="milestone-check" aria-hidden="true">
                {reached ? '✓' : ''}
              </span>
              <span className="milestone-title">{milestone.title}</span>
              <span className="milestone-detail">{milestone.detail}</span>
            </li>
          )
        })}
      </ol>
      <p className="overview-meta">에이전트가 진행 기록에 “보스 N 격파”를 적으면 체크됩니다.</p>
    </section>
  )
}

function AutoPlayCard({
  list,
  error,
  schedules,
  onOpenSession,
}: {
  list: ScheduleInfo[]
  error: string | null
  schedules: ReturnType<typeof useSchedules>
  onOpenSession: (id: string) => void
}) {
  const [pending, setPending] = useState<string | null>(null)

  const run = async (schedule: ScheduleInfo) => {
    setPending(schedule.id)
    await schedules.run(schedule.id)
    setPending(null)
  }

  return (
    <section className="overview-card">
      <div className="overview-card-head">
        <h3>자동 플레이</h3>
      </div>
      {error && <p className="hint error">{error}</p>}
      {list.length === 0 && (
        <p className="hint">
          이 게임 도구를 쓰는 예약이 없습니다. 작업 공간의 예약 실행에서 지시문에 도구 이름(예: <code>irpg_status</code>)을
          넣어 만드세요.
        </p>
      )}
      {list.map((schedule) => (
        <div key={schedule.id} className="autoplay">
          <div className="autoplay-head">
            <span className="autoplay-name">
              {schedule.running && <span className="running-dot" aria-hidden="true" />}
              {schedule.name}
            </span>
            <label className="toggle" title={schedule.enabled ? '끄기' : '켜기'}>
              <input
                type="checkbox"
                checked={schedule.enabled}
                aria-label={`${schedule.name} 자동 플레이 켜기`}
                onChange={(event) => void schedules.update(schedule.id, { enabled: event.target.checked })}
              />
              <span aria-hidden="true" />
            </label>
          </div>
          <dl className="autoplay-facts">
            <dt>주기</dt>
            <dd>{repeatLabel(schedule)}</dd>
            <dt>상태</dt>
            <dd>{scheduleStatus(schedule)}</dd>
            <dt>마지막 실행</dt>
            <dd>{schedule.last_run_at === null ? '없음' : sessionTime(schedule.last_run_at)}</dd>
          </dl>
          <div className="autoplay-actions">
            <button
              type="button"
              disabled={schedule.running || pending === schedule.id}
              onClick={() => void run(schedule)}
            >
              지금 한 판 진행
            </button>
            <button
              type="button"
              disabled={!schedule.last_session_id}
              onClick={() => schedule.last_session_id && onOpenSession(schedule.last_session_id)}
            >
              마지막 세션 열기
            </button>
          </div>
        </div>
      ))}
    </section>
  )
}
