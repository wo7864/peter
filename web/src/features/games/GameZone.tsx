import { useEffect } from 'react'
import type { useSchedules } from '../schedules/useSchedules'
import { AgentDrawer, ScreenDrawer } from './AgentDrawer'
import { gameSchedules } from './gameSchedules'
import { GameOverview } from './GameOverview'
import type { GamePanel, Route } from './route'
import { SupervisorTalk } from './SupervisorTalk'
import { useGameStrategy, useGuide } from './useGuide'
import './games.css'

type GamesRoute = Extract<Route, { page: 'games' }>

/** 에이전트가 플레이하는 게임을 모아 보는 페이지. 한 게임은 탭 없이 한 페이지이고, 화면·에이전트 지식은 서랍으로 연다. */
export function GameZone({
  route,
  onNavigate,
  schedules,
  onOpenSession,
  onOpenScreen,
}: {
  route: GamesRoute
  onNavigate: (next: Route) => void
  schedules: ReturnType<typeof useSchedules>
  /** 작업 공간으로 가서 그 세션을 연다. */
  onOpenSession: (id: string) => void
  /** 휴대폰: 화면 서랍 대신 전체 화면 뷰어를 연다. */
  onOpenScreen?: () => void
}) {
  const guide = useGuide()
  const game = guide.games.find((item) => item.id === route.game) ?? guide.games[0] ?? null
  const toolset = game ? guide.toolsets.find((item) => item.id === game.toolset) : undefined
  const panel = route.panel
  const strategy = useGameStrategy(game?.id ?? null)
  const schedule = gameSchedules(schedules.list, toolset)[0] ?? null
  const open = (next: GamePanel | null, doc: string | null = null) =>
    onNavigate({ page: 'games', game: game?.id ?? null, panel: next, doc })

  useEffect(() => {
    if (!panel) return
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') open(null)
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  })

  // 휴대폰에는 화면 서랍이 없다. 그 주소로 들어와도 서랍 없이 보인다.
  const screenOpen = panel === 'screen' && !onOpenScreen
  const agentPanel = panel === 'guide' || panel === 'tools' || panel === 'rules' ? panel : null

  return (
    <div className="game-zone">
      {guide.games.length !== 1 && (
        <nav className="game-rail" aria-label="게임">
          <h2>게임</h2>
          {guide.games.map((item) => (
            <button
              key={item.id}
              type="button"
              className="game-item"
              aria-current={item.id === game?.id}
              onClick={() => onNavigate({ page: 'games', game: item.id, panel: null, doc: null })}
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
      )}

      <div className="game-main">
        {guide.error && <p className="hint error game-error">{guide.error}</p>}
        {game && (
          <GameOverview
            key={game.id}
            game={game}
            toolset={toolset}
            schedules={schedules}
            strategy={strategy}
            panel={panel}
            onPanel={(next) => open(next)}
            onOpenScreen={onOpenScreen}
            onOpenSession={onOpenSession}
          />
        )}
      </div>

      {game && screenOpen && <ScreenDrawer gameId={game.id} onClose={() => open(null)} />}
      {game && panel === 'talk' && (
        <SupervisorTalk
          game={game}
          schedule={schedule}
          strategy={strategy}
          onRestarted={() => void schedules.refresh()}
          onClose={() => open(null)}
        />
      )}
      {game && agentPanel && (
        <AgentDrawer
          game={game}
          toolsets={guide.toolsets}
          playbooks={guide.playbooks.filter((playbook) => playbook.name.startsWith(game.playbook_prefix))}
          panel={agentPanel}
          doc={route.doc}
          onPanel={(next, doc) => open(next, doc ?? null)}
          onClose={() => open(null)}
        />
      )}
    </div>
  )
}
