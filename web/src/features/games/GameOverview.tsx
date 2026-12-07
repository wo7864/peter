import { useCallback, useEffect, useState } from 'react'
import { getJson, postJson } from '../../shared/api/http'
import type { GameInfo } from '../../shared/types/GameInfo'
import type { ScheduleInfo } from '../../shared/types/ScheduleInfo'
import type { ToolsetInfo } from '../../shared/types/ToolsetInfo'
import { repeatLabel, scheduleStatus } from '../schedules/model'
import type { useSchedules } from '../schedules/useSchedules'
import { sessionTime } from '../sessions/model'
import { gamePlayState, gameSchedules } from './gameSchedules'
import { milestoneDone } from './journal'
import { useGameJournal, useGameStatus } from './useGuide'

const number = (value: number | null) => (value === null ? '?' : value.toLocaleString('ko-KR'))

interface BaselineMetricsView {
  sample_runs: number
  avg_level: number
  max_level: number
  avg_gold: number
  purchase_runs: number
  nav_timeout_rate: number
}

interface IncidentHistoryView {
  id: string
  key: string
  category?: string
  tier: string | null
  status: string
  summary: string
  changes?: string[]
  metrics_before?: BaselineMetricsView | null
  metrics_after?: BaselineMetricsView | null
  created_at_ms: number
}

interface SelfHealStatusResponse {
  enabled: boolean
  busy: boolean
  draining: boolean
  state: {
    active_verification: {
      incident_id: string
      incident_key: string
      category?: string
      passed_runs: number
      target_runs: number
      tier: string
    } | null
    circuit_breakers: Record<
      string,
      {
        attempts: number
        max_attempts: number
        open: boolean
        last_error: string | null
      }
    >
    history?: IncidentHistoryView[]
  }
}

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
      <SelfHealBanner token={token} />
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

function SelfHealBanner({ token }: { token: string }) {
  const [status, setStatus] = useState<SelfHealStatusResponse | null>(null)
  const [resetting, setResetting] = useState(false)

  const load = useCallback(() => {
    void getJson<SelfHealStatusResponse>('/api/self-heal/status', token)
      .then(setStatus)
      .catch(() => {})
  }, [token])

  useEffect(() => {
    load()
    const timer = window.setInterval(load, 15_000)
    return () => window.clearInterval(timer)
  }, [load])

  if (!status) return null
  const openCircuits = Object.entries(status.state.circuit_breakers).filter(([, entry]) => entry.open)
  const verifying = status.state.active_verification
  const recentHistory = (status.state.history ?? []).slice(0, 4)
  if (!status.busy && !verifying && openCircuits.length === 0 && recentHistory.length === 0) return null

  const resetCircuit = async (key: string) => {
    setResetting(true)
    try {
      await postJson('/api/self-heal/reset', token, { incident_key: key })
      load()
    } finally {
      setResetting(false)
    }
  }

  const categoryLabel = (cat?: string) => {
    if (cat === 'plateau') return '성장 정체'
    if (cat === 'bottleneck') return '병목'
    if (cat === 'agent_requested') return '자율 요청'
    if (cat === 'stall') return '진행 중단'
    if (cat === 'manual') return '수동'
    return '오류'
  }

  return (
    <section className={`overview-card self-heal-banner ${openCircuits.length > 0 ? 'warn' : ''}`}>
      <div className="overview-card-head">
        <h3>자기개선 · 셀프힐링</h3>
        {status.busy && <span className="screen-pill">진단·개선 중</span>}
        {verifying && (
          <span className="screen-pill">
            검증 중 ({verifying.passed_runs}/{verifying.target_runs} · {categoryLabel(verifying.category)} ·{' '}
            {verifying.tier})
          </span>
        )}
        {openCircuits.length > 0 && <span className="screen-pill warn">서킷브레이커 열림</span>}
      </div>
      {openCircuits.map(([key, entry]) => (
        <div key={key} className="self-heal-row">
          <p className="overview-line">
            반복 실패({entry.attempts}/{entry.max_attempts}회)로 자동 진행이 중지됐습니다: {entry.last_error ?? key}
          </p>
          <button type="button" disabled={resetting} onClick={() => void resetCircuit(key)}>
            {resetting ? '해제 중…' : '서킷 해제'}
          </button>
        </div>
      ))}
      {recentHistory.length > 0 && (
        <ul className="self-heal-history">
          {recentHistory.map((item) => {
            const b = item.metrics_before
            const a = item.metrics_after
            const metricsText =
              b && a
                ? `Lv ${Math.round(b.avg_level)}→${Math.round(a.avg_level)} · ${Math.round(b.avg_gold).toLocaleString('ko-KR')}G→${Math.round(a.avg_gold).toLocaleString('ko-KR')}G`
                : b
                  ? `기준선 Lv ${Math.round(b.avg_level)} · ${Math.round(b.avg_gold).toLocaleString('ko-KR')}G`
                  : null
            return (
              <li key={item.id} className="overview-line">
                <strong>
                  [{categoryLabel(item.category)} · {item.status}
                  {item.tier ? ` · ${item.tier}` : ''}]
                </strong>{' '}
                {item.summary.slice(0, 140)}
                {metricsText && <span> ({metricsText})</span>}
              </li>
            )
          })}
        </ul>
      )}
    </section>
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

  const handleStart = async (schedule: ScheduleInfo) => {
    setPending(schedule.id)
    await schedules.start(schedule)
    setPending(null)
  }

  const handlePause = async (schedule: ScheduleInfo) => {
    setPending(schedule.id)
    await schedules.pause(schedule)
    setPending(null)
  }

  const runOnce = async (schedule: ScheduleInfo) => {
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
      {list.map((schedule) => {
        const state = gamePlayState(schedule)
        const isPending = pending === schedule.id
        return (
          <div key={schedule.id} className="autoplay">
            <div className="autoplay-head">
              <span className="autoplay-name">
                {schedule.running && <span className="running-dot" aria-hidden="true" />}
                {schedule.name}
                <span className={`play-pill ${state.phase}`}>{state.label}</span>
              </span>
              <label className="toggle" title={schedule.enabled ? '자동 반복 끄기' : '자동 반복 켜기'}>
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
              {state.active ? (
                <button
                  type="button"
                  className="btn-pause"
                  disabled={isPending}
                  onClick={() => void handlePause(schedule)}
                >
                  {isPending ? '일시정지 중…' : '⏸ 일시정지'}
                </button>
              ) : (
                <button
                  type="button"
                  className="btn-start"
                  disabled={isPending}
                  onClick={() => void handleStart(schedule)}
                >
                  {isPending ? '시작하는 중…' : '▶ 진행 시작'}
                </button>
              )}
              {!state.active && (
                <button
                  type="button"
                  disabled={schedule.running || isPending}
                  onClick={() => void runOnce(schedule)}
                >
                  한 번만 진행
                </button>
              )}
              <button
                type="button"
                disabled={!schedule.last_session_id}
                onClick={() => schedule.last_session_id && onOpenSession(schedule.last_session_id)}
              >
                마지막 세션 열기
              </button>
            </div>
          </div>
        )
      })}
    </section>
  )
}
