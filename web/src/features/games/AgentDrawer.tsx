import { useRef, type CSSProperties, type ReactNode } from 'react'
import { useLeave } from '../../shared/ui/motion'
import { SideGrip } from '../../shared/ui/SideGrip'
import { useSideWidth } from '../../shared/ui/sideWidth'
import type { GameInfo } from '../../shared/types/GameInfo'
import type { PlaybookSummary } from '../../shared/types/PlaybookSummary'
import type { ToolInfo } from '../../shared/types/ToolInfo'
import type { ToolsetInfo } from '../../shared/types/ToolsetInfo'
import { DevicePanel } from '../devices/DevicePanel'
import { Icon } from './icons'
import { PlaybookBody } from './PlaybookBody'
import type { GamePanel } from './route'
import { DRAWER_WIDTH } from './drawer'
import { usePlaybook, useGameStatus } from './useGuide'

const SECTIONS: { id: Exclude<GamePanel, 'screen'>; label: string }[] = [
  { id: 'guide', label: '가이드' },
  { id: 'tools', label: '도구' },
  { id: 'rules', label: '지침' },
]

/** 오른쪽에서 열리는 서랍. 좁은 화면에서는 전체 화면 시트가 된다. */
function Drawer({ title, onClose, children }: { title: string; onClose: () => void; children: ReactNode }) {
  const ref = useRef<HTMLElement>(null)
  useLeave(ref, 'drawer')
  const resize = useSideWidth(DRAWER_WIDTH, { initial: 420 })
  return (
    <aside ref={ref} className="game-drawer" aria-label={title} style={{ '--drawer-w': `${resize.width}px` } as CSSProperties}>
      <SideGrip side={resize} label={title} />
      <div className="game-drawer-head">
        <b>{title}</b>
        <button type="button" className="gz-btn ghost icon" aria-label="닫기" onClick={onClose}>
          <Icon name="x" />
        </button>
      </div>
      <div className="game-drawer-body">{children}</div>
    </aside>
  )
}

const count = (value: number | null) => (value === null ? '?' : value.toLocaleString('ko-KR'))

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

/** 지금 판: 서버가 읽은 정보칸 값과 화면 글을 작게 보여 준다. */
function BoardCard({ gameId }: { gameId: string }) {
  const { status, error, loading, refresh } = useGameStatus(gameId)
  const live = status?.hud_live ?? false
  const hud = status?.hud_read_at != null ? status : null
  const texts = status && !live ? screenTexts(status.summary) : []
  const cells: [string, string][] = hud
    ? [
        ['LV', count(hud.level)],
        ['BP', count(hud.battle_points)],
        ['돈', hud.money === null ? '?' : `${count(hud.money)}G`],
        ['적정', count(hud.area_level)],
      ]
    : []
  return (
    <section className="gz-board">
      <div className="gz-board-head">
        <strong>지금 판</strong>
        {status && <span className="gz-badge">{status.screen}</span>}
        <button type="button" className="gz-btn ghost" disabled={loading} onClick={refresh}>
          {loading ? '읽는 중…' : '다시 읽기'}
        </button>
      </div>
      {error && <p className="hint error">{error}</p>}
      {cells.length > 0 && (
        <p className="gz-board-cells" data-stale={!live}>
          {cells.map(([label, value]) => (
            <span key={label}>
              {label} <b>{value}</b>
            </span>
          ))}
        </p>
      )}
      {hud?.bonus && <p className="hint">지역 보너스: {hud.bonus}</p>}
      {!hud && status && <p className="hint">아직 지도 화면을 읽지 못했습니다.</p>}
      {hud && !live && <p className="hint">지도에서 읽은 값 · 지금은 {status?.screen} 화면</p>}
      {texts.length > 0 && (
        <details className="screen-texts">
          <summary>화면 글 {texts.length}줄</summary>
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

export function ScreenDrawer({ gameId, onClose }: { gameId: string; onClose: () => void }) {
  return (
    <Drawer title="기기 화면" onClose={onClose}>
      <BoardCard gameId={gameId} />
      <DevicePanel embedded />
    </Drawer>
  )
}

/** 에이전트가 읽고 받는 것(플레이북, 도구, 지침)을 읽기 전용으로. */
export function AgentDrawer({
  game,
  toolsets,
  playbooks,
  panel,
  doc,
  onPanel,
  onClose,
}: {
  game: GameInfo
  toolsets: ToolsetInfo[]
  playbooks: PlaybookSummary[]
  panel: Exclude<GamePanel, 'screen'>
  doc: string | null
  onPanel: (panel: Exclude<GamePanel, 'screen'>, doc?: string | null) => void
  onClose: () => void
}) {
  const own = toolsets.find((toolset) => toolset.id === game.toolset)
  const others = toolsets.filter((toolset) => toolset.id !== game.toolset)
  return (
    <Drawer title="에이전트" onClose={onClose}>
      <p className="gz-dim gz-drawer-note">에이전트가 읽고 받는 것 · 읽기 전용, 고치려면 파일에서.</p>
      <div className="gz-seg" role="tablist" aria-label="에이전트 구역">
        {SECTIONS.map((section) => (
          <button
            key={section.id}
            type="button"
            role="tab"
            aria-selected={panel === section.id}
            onClick={() => onPanel(section.id)}
          >
            {section.label}
          </button>
        ))}
      </div>
      {panel === 'guide' && (
        <GuideSection playbooks={playbooks} doc={doc} onOpen={(name) => onPanel('guide', name)} />
      )}
      {panel === 'tools' && (
        <div className="tools-tab">
          {own ? <ToolGrid toolset={own} /> : <p className="hint">이 게임의 툴셋({game.toolset})이 켜져 있지 않습니다.</p>}
          {others.map((toolset) => (
            <details key={toolset.id} className="toolset-fold">
              <summary>
                <span>{toolset.title}</span>
                <span className="hint">
                  {toolset.id} · 도구 {toolset.tools.length}개
                </span>
              </summary>
              <ToolGrid toolset={toolset} />
            </details>
          ))}
        </div>
      )}
      {panel === 'rules' && (
        <div className="tools-tab">
          {own?.instructions ? <Instructions toolset={own} /> : <p className="hint">지침이 없습니다.</p>}
          {others
            .filter((toolset) => toolset.instructions)
            .map((toolset) => (
              <details key={toolset.id} className="toolset-fold">
                <summary>
                  <span>{toolset.title}</span>
                  <span className="hint">{toolset.id}</span>
                </summary>
                <Instructions toolset={toolset} />
              </details>
            ))}
        </div>
      )}
    </Drawer>
  )
}

/** `인플레이션 RPG 조작법 — 화면별 좌표…`를 제목과 설명으로 나눈다. */
function splitDescription(playbook: PlaybookSummary): { title: string; detail: string } {
  const [title, ...rest] = playbook.description.split(' — ')
  return { title: title || playbook.name, detail: rest.join(' — ') }
}

function GuideSection({
  playbooks,
  doc,
  onOpen,
}: {
  playbooks: PlaybookSummary[]
  doc: string | null
  onOpen: (name: string) => void
}) {
  const current = playbooks.find((playbook) => playbook.name === doc)?.name ?? playbooks[0]?.name ?? null
  const state = usePlaybook(current)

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

function Instructions({ toolset }: { toolset: ToolsetInfo }) {
  return (
    <section className="toolset">
      <div className="instructions">
        <span className="label">{toolset.title} · 에이전트가 받는 지침</span>
        <pre>{toolset.instructions}</pre>
      </div>
    </section>
  )
}

function ToolGrid({ toolset }: { toolset: ToolsetInfo }) {
  return (
    <section className="toolset">
      <div className="toolset-head">
        <h3>{toolset.title}</h3>
        <span className="hint">{toolset.description}</span>
      </div>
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
