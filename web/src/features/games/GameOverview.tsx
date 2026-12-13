import { useMemo, useState } from 'react'
import type { Polled } from '../../shared/api/usePolled'
import type { GameInfo } from '../../shared/types/GameInfo'
import type { GameStrategy } from '../../shared/types/GameStrategy'
import type { ScheduleInfo } from '../../shared/types/ScheduleInfo'
import type { ToolsetInfo } from '../../shared/types/ToolsetInfo'
import { scrollBehavior } from '../../shared/ui/motion'
import { repeatLabel, scheduleStatus } from '../schedules/model'
import type { useSchedules } from '../schedules/useSchedules'
import { sessionTime } from '../sessions/model'
import { parseDirection } from './direction'
import { gamePlayState, gameSchedules } from './gameSchedules'
import { EndingProgress, GrowthChart } from './GrowthChart'
import { Icon } from './icons'
import {
  buildTimeline,
  chartPoints,
  endingProgress,
  levelSummary,
  parseRuns,
  type TimelineFilter,
} from './model'
import { GameRecords } from './GameRecords'
import type { GamePanel } from './route'
import { SelfHealCallout } from './SelfHealCallout'
import { useSelfHeal } from './selfHeal'
import { useGameJournal, useGameSessions, useGameStatus } from './useGuide'

const num = (value: number) => Math.round(value).toLocaleString('ko-KR')

/** 게임 한 페이지: 머리글 → (멈췄을 때만) 알림 → 감독관의 지금 방향 → 성장 곡선·엔딩 진행 → 수치 → 기록. */
export function GameOverview({
  game,
  toolset,
  schedules,
  strategy,
  panel,
  onPanel,
  onOpenScreen,
  onOpenSession,
}: {
  game: GameInfo
  toolset: ToolsetInfo | undefined
  schedules: ReturnType<typeof useSchedules>
  strategy: Polled<GameStrategy>
  panel: GamePanel | null
  onPanel: (panel: GamePanel | null) => void
  /** 휴대폰: 화면 서랍 대신 전체 화면 뷰어를 연다. */
  onOpenScreen?: () => void
  onOpenSession: (id: string) => void
}) {
  const heal = useSelfHeal()
  const journal = useGameJournal(game.id)
  const sessions = useGameSessions(game.id)
  const { status } = useGameStatus(game.id)
  const [filter, setFilter] = useState<TimelineFilter>('all')
  const [selectedRun, setSelectedRun] = useState<number | null>(null)

  const schedule = gameSchedules(schedules.list, toolset)[0] ?? null
  const state = schedule ? gamePlayState(schedule) : null
  const history = useMemo(() => heal.status?.state.history ?? [], [heal.status])
  const text = journal.data?.text ?? ''
  const runs = useMemo(() => parseRuns(text), [text])
  const points = useMemo(() => chartPoints(runs, history), [runs, history])
  const items = useMemo(
    () => buildTimeline({ journal: text, sessions: sessions.data ?? [], history }),
    [text, sessions.data, history],
  )
  const ending = useMemo(() => endingProgress(game.milestones, text), [game.milestones, text])
  const summary = levelSummary(points)
  const openCircuits = Object.entries(heal.status?.state.circuit_breakers ?? {}).filter(([, entry]) => entry.open)
  const verifying = heal.status?.state.active_verification ?? null
  const latestRun = runs.at(-1)
  const hud = status?.hud_read_at != null ? status : null

  const pickRun = (run: number) => {
    setFilter('all')
    setSelectedRun(run)
  }
  const showRecords = () => {
    setFilter('heal')
    document.getElementById('gz-records')?.scrollIntoView({ behavior: scrollBehavior(), block: 'start' })
  }
  const agentOpen = panel === 'guide' || panel === 'tools' || panel === 'rules'

  return (
    <div className="gz-page">
      <header className="gz-head">
        <span className="gz-icon-tile" aria-hidden="true">
          {game.id
            .split('-')
            .map((part) => part[0]?.toUpperCase() ?? '')
            .join('')
            .slice(0, 2)}
        </span>
        <div className="gz-head-title">
          <h2>{game.name}</h2>
          <p>
            {game.platform} · 목표: {game.goal}
          </p>
        </div>
        <div className="gz-head-actions">
          {state && (
            <span className="gz-badge" data-tone={stateTone(state.phase)}>
              {state.label}
            </span>
          )}
          <button
            type="button"
            className="gz-btn"
            aria-pressed={panel === 'screen'}
            onClick={() => (onOpenScreen ? onOpenScreen() : onPanel(panel === 'screen' ? null : 'screen'))}
          >
            <Icon name="screen" />
            화면
          </button>
          <button
            type="button"
            className="gz-btn"
            aria-pressed={agentOpen}
            onClick={() => onPanel(agentOpen ? null : 'guide')}
          >
            <Icon name="book" />
            에이전트
          </button>
          {schedule && <PlayControl schedule={schedule} schedules={schedules} onOpenSession={onOpenSession} />}
        </div>
      </header>

      <div className="gz-statusline" aria-label="상태 요약">
        {state && (
          <span className="gz-badge" data-tone={stateTone(state.phase)}>
            {state.label}
          </span>
        )}
        {openCircuits.length > 0 && (
          <span className="gz-badge" data-tone="wait">
            서킷 열림
          </span>
        )}
        {game.milestones.length > 0 && (
          <span className="gz-statusline-boss">
            보스 {ending.done}/{game.milestones.length}
          </span>
        )}
      </div>

      {openCircuits.map(([key, circuit]) => (
        <SelfHealCallout
          key={key}
          circuitKey={key}
          circuit={circuit}
          history={history}
          onReset={heal.reload}
          onShowRecords={showRecords}
        />
      ))}

      <DirectionCard strategy={strategy} talking={panel === 'talk'} onTalk={() => onPanel(panel === 'talk' ? null : 'talk')} />

      <section className="gz-card">
        <div className="gz-card-head">
          <h3>
            성장 곡선 <span className="gz-dim">판별 레벨{summary ? ` · ${num(summary.avg)}` : ''}</span>
          </h3>
          {heal.status?.busy && <span className="gz-badge" data-tone="run">진단·개선 중</span>}
          {verifying && (
            <span className="gz-badge" data-tone="run">
              검증 {verifying.passed_runs}/{verifying.target_runs}
            </span>
          )}
        </div>
        {journal.error && <p className="gz-error">{journal.error}</p>}
        <GrowthChart points={points} selectedRun={selectedRun} onPick={pickRun} />
        <EndingProgress milestones={game.milestones} done={ending.done} flags={ending.flags} next={ending.next} />
      </section>

      <div className="gz-stats">
        <Stat
          label="평균 레벨"
          value={summary ? num(summary.avg) : '—'}
          sub={
            summary?.delta != null
              ? `${summary.delta >= 0 ? '▲' : '▼'} ${num(Math.abs(summary.delta))} (직전 3판 대비)`
              : '최근 3판 평균'
          }
        />
        <Stat
          label="골드"
          value={
            hud?.money != null ? `${hud.money.toLocaleString('ko-KR')}G` : latestRun?.gold != null ? `${num(latestRun.gold)}G` : '—'
          }
          sub={hud?.money != null ? (hud.level != null ? `지금 판 Lv ${num(hud.level)}` : '지금 판') : latestRun ? `${latestRun.run}판 기준` : ''}
        />
        <Stat
          label="마지막 실행"
          value={schedule?.last_run_at != null ? sessionTime(schedule.last_run_at) : '—'}
          sub={schedule?.last_run_at != null ? '' : '실행한 적 없음'}
        />
        <Stat
          label="주기 · 상태"
          value={schedule ? repeatLabel(schedule) : '예약 없음'}
          sub={schedule ? scheduleStatus(schedule) : '작업 공간의 예약 실행에서 만든다'}
        />
      </div>

      <GameRecords
        items={items}
        history={history}
        filter={filter}
        onFilter={setFilter}
        selectedRun={selectedRun}
        onSelectRun={setSelectedRun}
        onOpenSession={onOpenSession}
        loading={!journal.data && !journal.error}
        error={sessions.error}
      />
    </div>
  )
}

/** 감독관의 지금 방향. 대화로 고치면 바로 바뀐다. */
function DirectionCard({
  strategy,
  talking,
  onTalk,
}: {
  strategy: Polled<GameStrategy>
  talking: boolean
  onTalk: () => void
}) {
  const data = strategy.data
  const direction = data ? parseDirection(data.text) : null
  const when = data?.updated_at != null ? sessionTime(data.updated_at) : null
  const by = data?.source === 'user' ? '대화로 정함' : data?.source === 'supervisor' ? '감독관이 고침' : null
  return (
    <section className="gz-card gz-direction">
      <div className="gz-card-head">
        <h3>감독관의 지금 방향</h3>
        {(by || when) && <span className="gz-direction-meta">{[by, when].filter(Boolean).join(' · ')}</span>}
      </div>
      {strategy.error && <p className="gz-error">{strategy.error}</p>}
      {direction ? (
        <>
          <p className="gz-direction-focus">{direction.focus}</p>
          {direction.why && <p className="gz-direction-why">{direction.why}</p>}
          {direction.items.length > 0 && (
            <ul className="gz-direction-items">
              {direction.items.map((item, index) => (
                <li key={index}>{item}</li>
              ))}
            </ul>
          )}
        </>
      ) : (
        data && <p className="gz-empty">아직 정한 방향이 없어요. 감독관과 대화해서 정해 보세요.</p>
      )}
      <div className="gz-direction-acts">
        <button type="button" className="gz-btn" aria-pressed={talking} onClick={onTalk}>
          <Icon name="chat" />
          감독관과 대화
        </button>
      </div>
    </section>
  )
}

function stateTone(phase: ReturnType<typeof gamePlayState>['phase']) {
  return phase === 'running' || phase === 'waiting' ? 'run' : 'wait'
}

function Stat({ label, value, sub }: { label: string; value: string; sub: string }) {
  return (
    <div className="gz-stat">
      <div className="gz-stat-k">{label}</div>
      <div className="gz-stat-v">{value}</div>
      {sub && <div className="gz-stat-s">{sub}</div>}
    </div>
  )
}

/** 진행 시작 / 일시정지. 멈춰 있으면 한 번만 진행하거나 마지막 세션을 연다. */
function PlayControl({
  schedule,
  schedules,
  onOpenSession,
}: {
  schedule: ScheduleInfo
  schedules: ReturnType<typeof useSchedules>
  onOpenSession: (id: string) => void
}) {
  const [busy, setBusy] = useState<'starting' | 'pausing' | 'once' | null>(null)
  const state = gamePlayState(schedule)
  const run = async (kind: 'starting' | 'pausing' | 'once') => {
    setBusy(kind)
    try {
      if (kind === 'starting') await schedules.start(schedule)
      else if (kind === 'pausing') await schedules.pause(schedule)
      else await schedules.run(schedule.id)
    } finally {
      setBusy(null)
    }
  }
  return (
    <>
      {!state.active && (
        <button type="button" className="gz-btn ghost" disabled={schedule.running || busy !== null} onClick={() => void run('once')}>
          한 번만
        </button>
      )}
      {schedule.last_session_id && (
        <button
          type="button"
          className="gz-btn ghost"
          onClick={() => schedule.last_session_id && onOpenSession(schedule.last_session_id)}
        >
          세션 보기
        </button>
      )}
      {state.active ? (
        <button type="button" className="gz-btn" disabled={busy !== null} onClick={() => void run('pausing')}>
          <Icon name="pause" />
          {busy === 'pausing' ? '일시정지 중…' : '일시정지'}
        </button>
      ) : (
        <button type="button" className="gz-btn primary" disabled={busy !== null} onClick={() => void run('starting')}>
          <Icon name="play" />
          {busy === 'starting' ? '시작하는 중…' : '진행 시작'}
        </button>
      )}
    </>
  )
}
