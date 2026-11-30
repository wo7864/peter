import { useState } from 'react'
import type { GameInfo } from '../../shared/types/GameInfo'
import type { PlaybookSummary } from '../../shared/types/PlaybookSummary'
import type { ScheduleInfo } from '../../shared/types/ScheduleInfo'
import type { ToolInfo } from '../../shared/types/ToolInfo'
import type { ToolsetInfo } from '../../shared/types/ToolsetInfo'
import { DevicePanel } from '../devices/DevicePanel'
import type { useSchedules } from '../schedules/useSchedules'
import { GameOverview } from './GameOverview'
import { JournalTab, SessionsTab } from './GameRecords'
import { gamePlayState, gameSchedules } from './gameSchedules'
import { PlaybookBody } from './PlaybookBody'
import type { GameTab, Route } from './route'
import { usePlaybook, useGuide } from './useGuide'
import './games.css'

type GamesRoute = Extract<Route, { page: 'games' }>

const TABS: { id: GameTab; label: string }[] = [
  { id: 'overview', label: '개요' },
  { id: 'journal', label: '진행 기록' },
  { id: 'sessions', label: '플레이 세션' },
  { id: 'guide', label: '가이드' },
  { id: 'tools', label: '도구와 지침' },
]

/** 에이전트가 플레이하는 게임을 모아 보는 페이지. */
export function GameZone({
  token,
  route,
  onNavigate,
  schedules,
  onOpenSession,
  onOpenScreen,
}: {
  token: string
  route: GamesRoute
  onNavigate: (next: Route) => void
  schedules: ReturnType<typeof useSchedules>
  /** 작업 공간으로 가서 그 세션을 연다. */
  onOpenSession: (id: string) => void
  /** 휴대폰: 옆 디바이스 패널 대신 전체 화면 뷰어를 연다. 있으면 옆 패널을 그리지 않는다. */
  onOpenScreen?: () => void
}) {
  const guide = useGuide(token)
  const game = guide.games.find((item) => item.id === route.game) ?? guide.games[0] ?? null
  const toolset = game ? guide.toolsets.find((item) => item.id === game.toolset) : undefined
  const linkedSchedules = gameSchedules(schedules.list, toolset)
  const primarySchedule = linkedSchedules[0] ?? null
  const go = (change: Partial<GamesRoute>) => onNavigate({ ...route, game: game?.id ?? null, ...change })

  return (
    <div className="game-zone">
      <nav className="game-rail" aria-label="게임">
        <h2>게임</h2>
        {guide.games.map((item) => (
          <button
            key={item.id}
            type="button"
            className="game-item"
            aria-current={item.id === game?.id}
            onClick={() => onNavigate({ page: 'games', game: item.id, tab: route.tab, doc: null })}
          >
            <span className="game-item-name">{item.name}</span>
            <span className="game-item-meta">{item.platform}</span>
          </button>
        ))}
        {!guide.loading && guide.games.length === 0 && (
          <p className="hint">
            켜진 게임 툴셋이 없습니다. 서버의 <code>AGENT_TOOLSETS</code>에 <code>inflation_rpg</code>를 넣으세요.
          </p>
        )}
      </nav>

      <div className="game-main">
        {guide.error && <p className="hint error game-error">{guide.error}</p>}
        {game && (
          <>
            <header className="game-head">
              <div className="game-head-row">
                <div className="game-head-title">
                  <h2>{game.name}</h2>
                  <p>
                    {game.platform} · 목표: {game.goal}
                  </p>
                </div>
                {primarySchedule && (
                  <GamePlayControls
                    schedule={primarySchedule}
                    schedules={schedules}
                    onOpenSession={onOpenSession}
                  />
                )}
                {onOpenScreen && (
                  <button type="button" className="game-screen-btn" onClick={onOpenScreen}>
                    화면 보기
                  </button>
                )}
              </div>
            </header>
            <div className="game-tabs" role="tablist" aria-label="게임 탭">
              {TABS.map((tab) => (
                <button
                  key={tab.id}
                  type="button"
                  role="tab"
                  aria-selected={route.tab === tab.id}
                  onClick={() => go({ tab: tab.id, doc: null })}
                >
                  {tab.label}
                </button>
              ))}
            </div>
            {route.tab === 'overview' ? (
              <GameOverview
                key={game.id}
                token={token}
                game={game}
                toolset={guide.toolsets.find((toolset) => toolset.id === game.toolset)}
                schedules={schedules}
                onOpenSession={onOpenSession}
              />
            ) : route.tab === 'journal' ? (
              <JournalTab key={game.id} token={token} game={game} />
            ) : route.tab === 'sessions' ? (
              <SessionsTab key={game.id} token={token} game={game} onOpenSession={onOpenSession} />
            ) : route.tab === 'guide' ? (
              <GuideTab
                token={token}
                playbooks={guide.playbooks.filter((playbook) =>
                  playbook.name.startsWith(game.playbook_prefix),
                )}
                doc={route.doc}
                onOpen={(name) => go({ tab: 'guide', doc: name })}
              />
            ) : (
              <ToolsTab game={game} toolsets={guide.toolsets} />
            )}
          </>
        )}
      </div>

      {!onOpenScreen && <DevicePanel token={token} />}
    </div>
  )
}

/** 헤더 상단의 게임 진행 시작 / 일시정지 컨트롤. 어느 탭에서나 바로 조작할 수 있다. */
function GamePlayControls({
  schedule,
  schedules,
  onOpenSession,
}: {
  schedule: ScheduleInfo
  schedules: ReturnType<typeof useSchedules>
  onOpenSession: (id: string) => void
}) {
  const [busy, setBusy] = useState<'starting' | 'pausing' | null>(null)
  const state = gamePlayState(schedule)

  const handleStart = async () => {
    setBusy('starting')
    await schedules.start(schedule)
    setBusy(null)
  }

  const handlePause = async () => {
    setBusy('pausing')
    await schedules.pause(schedule)
    setBusy(null)
  }

  return (
    <div className="game-play-controls" aria-label="게임 진행 제어">
      <span className={`play-pill ${state.phase}`}>
        {state.phase === 'running' && <span className="running-dot" aria-hidden="true" />}
        {state.label}
      </span>
      {state.active ? (
        <button
          type="button"
          className="btn-pause"
          disabled={busy !== null}
          onClick={() => void handlePause()}
        >
          {busy === 'pausing' ? '일시정지 중…' : '⏸ 일시정지'}
        </button>
      ) : (
        <button
          type="button"
          className="btn-start"
          disabled={busy !== null}
          onClick={() => void handleStart()}
        >
          {busy === 'starting' ? '시작하는 중…' : '▶ 진행 시작'}
        </button>
      )}
      {schedule.last_session_id && (
        <button
          type="button"
          className="btn-session"
          onClick={() => schedule.last_session_id && onOpenSession(schedule.last_session_id)}
        >
          세션 보기
        </button>
      )}
    </div>
  )
}

/** `인플레이션 RPG 조작법 — 화면별 좌표…`를 제목과 설명으로 나눈다. */
function splitDescription(playbook: PlaybookSummary): { title: string; detail: string } {
  const [title, ...rest] = playbook.description.split(' — ')
  return { title: title || playbook.name, detail: rest.join(' — ') }
}

function GuideTab({
  token,
  playbooks,
  doc,
  onOpen,
}: {
  token: string
  playbooks: PlaybookSummary[]
  doc: string | null
  onOpen: (name: string) => void
}) {
  const current = playbooks.find((playbook) => playbook.name === doc)?.name ?? playbooks[0]?.name ?? null
  const state = usePlaybook(token, current)

  if (playbooks.length === 0) {
    return <p className="hint game-empty">이 게임의 플레이북이 없습니다.</p>
  }

  return (
    <div className="guide-tab">
      <div className="doc-list">
        {playbooks.map((playbook) => {
          const { title, detail } = splitDescription(playbook)
          return (
            <button
              key={playbook.name}
              type="button"
              aria-current={playbook.name === current}
              onClick={() => onOpen(playbook.name)}
            >
              <span className="doc-title">{title}</span>
              {detail && <span className="doc-detail">{detail}</span>}
            </button>
          )
        })}
      </div>
      <article className="doc-view">
        {current && <p className="doc-file">{current}.md · 에이전트가 읽는 원문</p>}
        {state?.status === 'loading' && <p className="hint">불러오는 중…</p>}
        {state?.status === 'error' && <p className="hint error">{state.message}</p>}
        {state?.status === 'ready' && <PlaybookBody text={state.playbook.body} />}
      </article>
    </div>
  )
}

function ToolsTab({ game, toolsets }: { game: GameInfo; toolsets: ToolsetInfo[] }) {
  const own = toolsets.find((toolset) => toolset.id === game.toolset)
  const others = toolsets.filter((toolset) => toolset.id !== game.toolset)

  return (
    <div className="tools-tab">
      {own ? (
        <ToolsetSection toolset={own} />
      ) : (
        <p className="hint">이 게임의 툴셋({game.toolset})이 켜져 있지 않습니다.</p>
      )}
      {others.length > 0 && (
        <section className="toolset-others">
          <h3>함께 켜진 툴셋</h3>
          <p className="hint">에이전트는 이 지침과 도구도 같이 받는다.</p>
          {others.map((toolset) => (
            <details key={toolset.id} className="toolset-fold">
              <summary>
                <span>{toolset.title}</span>
                <span className="hint">
                  {toolset.id} · 도구 {toolset.tools.length}개
                </span>
              </summary>
              <ToolsetSection toolset={toolset} />
            </details>
          ))}
        </section>
      )}
    </div>
  )
}

function ToolsetSection({ toolset }: { toolset: ToolsetInfo }) {
  return (
    <section className="toolset">
      <div className="toolset-head">
        <h3>{toolset.title}</h3>
        <span className="hint">{toolset.description}</span>
      </div>
      {toolset.instructions && (
        <div className="instructions">
          <span className="label">에이전트가 받는 지침</span>
          <pre>{toolset.instructions}</pre>
        </div>
      )}
      <div className="tool-grid">
        {toolset.tools.map((tool) => (
          <ToolCard key={tool.name} tool={tool} />
        ))}
      </div>
    </section>
  )
}

/** 입력 스키마의 인자 이름. 필수가 아닌 인자는 `?`를 붙인다. */
function toolArguments(tool: ToolInfo): string[] {
  const schema = tool.input_schema as { properties?: Record<string, unknown>; required?: string[] }
  const required = new Set(schema.required ?? [])
  return Object.keys(schema.properties ?? {})
    .filter((name) => name !== 'device')
    .map((name) => (required.has(name) ? name : `${name}?`))
}

function ToolCard({ tool }: { tool: ToolInfo }) {
  const args = toolArguments(tool)
  return (
    <div className="tool-card">
      <div className="tool-card-head">
        <code>{tool.name}</code>
        <span className={tool.observe ? 'tool-kind observe' : 'tool-kind'}>{tool.observe ? '관찰' : '행동'}</span>
      </div>
      <p>{tool.description}</p>
      {args.length > 0 && (
        <div className="tool-args">
          {args.map((arg) => (
            <span key={arg}>{arg}</span>
          ))}
        </div>
      )}
    </div>
  )
}
