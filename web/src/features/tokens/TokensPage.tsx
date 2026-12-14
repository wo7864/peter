import { useCallback, useEffect, useRef, useState } from 'react'
import { getJson } from '../../shared/api/http'
import { usePolled } from '../../shared/api/usePolled'
import { useNarrowScreen } from '../../shared/platform/viewport'
import { Icon } from '../../shared/ui/icons'
import { niceTicks } from '../a2ui/catalog'
import { TokenTalk } from './TokenTalk'
import {
  CHUNKS,
  RANGES,
  agoLabel,
  chunkShares,
  compact,
  costLabel,
  man,
  modelLabel,
  percent,
  roleColor,
  roleLabel,
  seconds,
  type DailyRow,
  type Insight,
  type ModelRow,
  type Picked,
  type Range,
  type RoleRow,
  type TokenReport,
} from './model'
import './tokens.css'

const POLL_MS = 5 * 60_000
const RANGE_KEY = 'peter.tokens.range'

function storedRange(): Range {
  const value = localStorage.getItem(RANGE_KEY)
  return RANGES.some((item) => item.id === value) ? (value as Range) : '7d'
}

/** 토큰: Langfuse에 쌓인 Peter의 모델 호출·턴을 기간별로 모아 보여 주고, 오른쪽 대화로 원인과 줄일 방법을 묻는다. */
export function TokensPage() {
  const [range, setRange] = useState<Range>(storedRange)
  const [talking, setTalking] = useState(false)
  const [request, setRequest] = useState<string | null>(null)
  const [picked, setPicked] = useState<Picked | null>(null)
  const [refreshing, setRefreshing] = useState(false)
  const [refreshError, setRefreshError] = useState<string | null>(null)
  const path = `/api/tokens/summary?range=${range}`
  const view = usePolled<TokenReport>(path, { intervalMs: POLL_MS, errorLabel: '토큰 집계를 불러올 수 없습니다' })
  const openTalk = useTalkHistory(talking, setTalking)
  const narrow = useNarrowScreen()
  const now = useNow()

  const choose = (next: Range) => {
    setRange(next)
    localStorage.setItem(RANGE_KEY, next)
  }

  // Langfuse에서 다시 받는다(서버가 간직한 5분짜리 집계를 건너뛴다).
  const refresh = async () => {
    setRefreshing(true)
    setRefreshError(null)
    try {
      const fresh = await getJson<TokenReport>(`${path}&refresh=true`)
      view.setData(() => fresh)
    } catch (cause) {
      setRefreshError(`새로 받지 못했습니다: ${cause instanceof Error ? cause.message : String(cause)}`)
    }
    setRefreshing(false)
  }

  const ask = (text: string, about: Picked | null = null) => {
    setPicked(about)
    setRequest(text)
    openTalk()
  }
  const pick = (about: Picked | null) => {
    setPicked(about)
    if (about && !narrow) openTalk()
  }
  const unpick = useCallback(() => setPicked(null), [])
  const requestSent = useCallback(() => setRequest(null), [])

  const data = view.data
  const error = refreshError ?? view.error
  return (
    <div className="tk-page">
      <div className="tk">
        <header className="tk-head">
          <h1>토큰</h1>
          <div className="tk-seg" role="group" aria-label="기간">
            {RANGES.map((item) => (
              <button key={item.id} type="button" aria-pressed={item.id === range} onClick={() => choose(item.id)}>
                {item.label}
              </button>
            ))}
          </div>
          <span className="tk-upd">{data ? `Langfuse · ${agoLabel(data.generated_at_ms, now)}` : ''}</span>
          <div className="tk-actions">
            <button type="button" className="tk-icon tk-talk-toggle" aria-label="토큰 상담" title="토큰 상담" aria-pressed={talking} onClick={() => (talking ? setTalking(false) : openTalk())}>
              <Icon name="chat" size={18} />
            </button>
            <MoreMenu refreshing={refreshing} link={data?.link ?? null} onRefresh={() => void refresh()} />
          </div>
        </header>
        {error && <p className="hint error">{error}</p>}
        {!error && data?.api_problem && <p className="hint error">{data.api_problem}</p>}
        <div className="tk-body">
          {!data && !view.error && <p className="tk-empty">불러오는 중…</p>}
          {data && data.totals.calls === 0 && <p className="tk-empty">이 기간에 기록된 모델 호출이 없습니다.</p>}
          {data && data.totals.calls > 0 && <Dashboard data={data} picked={picked} onAsk={ask} onPick={pick} />}
        </div>
        {!talking && (
          <button type="button" className="tk-ask" onClick={() => openTalk()}>
            <Icon name="chat" size={18} />
            {picked ? `${picked.label}에 대해 물어보기` : '토큰에 대해 물어보기'}
          </button>
        )}
      </div>
      {talking && <TokenTalk range={range} picked={picked} onUnpick={unpick} request={request} onRequestSent={requestSent} onClose={() => setTalking(false)} />}
    </div>
  )
}

/** 지금 시각. 몇 분 전 표시가 멈춰 있지 않게 30초마다 갱신한다. */
function useNow(): number {
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 30_000)
    return () => window.clearInterval(timer)
  }, [])
  return now
}

/** 휴대폰에서는 대화가 화면을 다 덮으므로 뒤로 가기로 닫히게 한다. */
function useTalkHistory(open: boolean, setOpen: (open: boolean) => void): () => void {
  const narrow = useNarrowScreen()
  const pushed = open && narrow
  useEffect(() => {
    if (!pushed) return
    let popped = false
    window.history.pushState({ tokensTalk: true }, '')
    const onPop = () => {
      popped = true
      setOpen(false)
    }
    window.addEventListener('popstate', onPop)
    return () => {
      window.removeEventListener('popstate', onPop)
      if (!popped && (window.history.state as { tokensTalk?: boolean } | null)?.tokensTalk) window.history.back()
    }
  }, [pushed, setOpen])
  return useCallback(() => setOpen(true), [setOpen])
}

function MoreMenu({ refreshing, link, onRefresh }: { refreshing: boolean; link: string | null; onRefresh: () => void }) {
  const [open, setOpen] = useState(false)
  const root = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!open) return
    const onDown = (event: PointerEvent) => {
      if (!root.current?.contains(event.target as Node)) setOpen(false)
    }
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setOpen(false)
    }
    window.addEventListener('pointerdown', onDown)
    window.addEventListener('keydown', onKey)
    return () => {
      window.removeEventListener('pointerdown', onDown)
      window.removeEventListener('keydown', onKey)
    }
  }, [open])
  return (
    <div className="tk-menu" ref={root}>
      <button type="button" className="tk-icon" aria-label="더 보기" aria-haspopup="menu" aria-expanded={open} onClick={() => setOpen(!open)}>
        <Icon name="more" size={18} />
      </button>
      {open && (
        <div role="menu">
          <button
            type="button"
            role="menuitem"
            disabled={refreshing}
            onClick={() => {
              setOpen(false)
              onRefresh()
            }}
          >
            {refreshing ? '받는 중…' : '새로 고침'}
            <i>Langfuse에서 지금 다시 받아요</i>
          </button>
          {link && (
            <a role="menuitem" href={link} target="_blank" rel="noreferrer" onClick={() => setOpen(false)}>
              Langfuse 열기
              <i>호출 하나하나를 거기서 볼 수 있어요</i>
            </a>
          )}
        </div>
      )}
    </div>
  )
}

interface DashboardProps {
  data: TokenReport
  picked: Picked | null
  onAsk: (text: string, about?: Picked | null) => void
  onPick: (about: Picked | null) => void
}

function Dashboard({ data, picked, onAsk, onPick }: DashboardProps) {
  const { totals } = data
  const cached = percent(totals.cache_read, totals.prompt)
  const outShare = totals.prompt > 0 ? ((totals.output * 100) / totals.prompt).toFixed(1) : '0'
  const hasCost = totals.cost !== null
  return (
    <>
      <div className={hasCost ? 'tk-kpis cost' : 'tk-kpis'}>
        <Kpi label="입력 토큰" value={compact(totals.prompt)} sub={`캐시 읽기 ${cached}%`} />
        <Kpi label="출력 토큰" value={compact(totals.output)} sub={`입력의 ${outShare}%`} />
        <Kpi label="턴 · 모델 호출" value={totals.turns.toLocaleString('ko')} sub={`호출 ${totals.calls.toLocaleString('ko')} · 재시도 ${totals.retry_calls}`} />
        <Kpi label="응답 시간" value={seconds(totals.latency_p50)} sub={`p95 ${seconds(totals.latency_p95)}`} />
        {hasCost && <Kpi label="비용" value={costLabel(totals.cost ?? 0)} sub="Langfuse 비용이 잡힌 호출" />}
      </div>
      {!hasCost && <p className="tk-note">모두 구독 CLI 호출이라 Langfuse에 비용이 없습니다. 토큰으로 봅니다.</p>}
      {data.corrected > 0 && <p className="tk-note">Gemini가 대화 누적으로 남긴 옛 기록 {data.corrected}건은 턴 몫으로 고쳐 셌습니다.</p>}

      {data.insights.length > 0 && (
        <section className="tk-sec">
          <h2>눈에 띄는 것</h2>
          <div className="tk-insights">
            {data.insights.map((item) => (
              <InsightRow key={item.text} item={item} onAsk={() => onAsk(item.ask ?? item.text, { label: item.text, note: item.text })} />
            ))}
          </div>
        </section>
      )}

      <section className="tk-sec">
        <h2>
          {data.bucket === 'hour' ? '시간별 입력 토큰' : '하루 입력 토큰'}
          <span>역할별</span>
        </h2>
        <div className="tk-card">
          <DailyChart rows={data.daily} roles={data.roles.map((row) => row.role)} />
        </div>
      </section>

      <section className="tk-sec">
        <h2>역할별</h2>
        <RoleTable data={data} picked={picked} onPick={onPick} />
      </section>

      <div className="tk-sec tk-grid2">
        <div>
          <h2>
            프롬프트 구성<span>추정</span>
          </h2>
          <div className="tk-card">
            <Composition roles={data.roles} onPick={onPick} />
          </div>
        </div>
        <div>
          <h2>모델별</h2>
          <div className="tk-card">
            <Models models={data.models} />
          </div>
        </div>
      </div>
    </>
  )
}

function Kpi({ label, value, sub }: { label: string; value: string; sub: string }) {
  return (
    <div className="tk-kpi">
      <span>{label}</span>
      <strong>{value}</strong>
      <em>{sub}</em>
    </div>
  )
}

function InsightRow({ item, onAsk }: { item: Insight; onAsk: () => void }) {
  return (
    <div className="tk-ins">
      <span className="tk-dot" data-tone={item.tone} aria-hidden="true" />
      <p>
        {item.text}
        {item.detail && <small>{item.detail}</small>}
      </p>
      {item.ask && (
        <button type="button" className="tk-ask-chip" onClick={onAsk}>
          물어보기
        </button>
      )}
    </div>
  )
}

// ── 하루 입력 토큰 ──

const H = 210
const PAD = { left: 38, bottom: 22, top: 8 }

function DailyChart({ rows, roles }: { rows: DailyRow[]; roles: string[] }) {
  const narrow = useNarrowScreen()
  const [active, setActive] = useState<number | null>(null)
  const W = narrow ? 340 : 820
  const totals = rows.map((row) => Object.values(row.by_role).reduce((sum, value) => sum + value, 0))
  const ticks = niceTicks(Math.max(...totals, 0))
  const top = ticks[ticks.length - 1] || 1
  const plotH = H - PAD.top - PAD.bottom
  const slot = (W - PAD.left) / Math.max(rows.length, 1)
  const barW = Math.min(44, slot * 0.55)
  const every = Math.max(1, Math.ceil(rows.length / (narrow ? 6 : 12)))
  const shown = active !== null ? rows[active] : null
  return (
    <>
      <div className="tk-legend">
        {roles.map((role) => (
          <span key={role}>
            <i style={{ background: roleColor(role) }} />
            {roleLabel(role)}
          </span>
        ))}
      </div>
      <div className="tk-readout" aria-live="polite">
        {shown && (
          <>
            <b>{shown.label}</b>
            {roles
              .filter((role) => shown.by_role[role])
              .map((role) => (
                <span key={role}>
                  <i style={{ background: roleColor(role) }} />
                  {roleLabel(role)} {compact(shown.by_role[role])}
                </span>
              ))}
            <span className="tk-muted">합계 {compact(totals[active ?? 0])}</span>
          </>
        )}
      </div>
      <svg viewBox={`0 0 ${W} ${H}`} role="img" aria-label="역할별 입력 토큰 막대" onPointerLeave={(event) => event.pointerType === 'mouse' && setActive(null)}>
        {ticks.map((tick) => {
          const y = H - PAD.bottom - (plotH * tick) / top
          return (
            <g key={tick}>
              <line x1={PAD.left} x2={W} y1={y} y2={y} stroke="var(--border)" />
              <text x={PAD.left - 8} y={y + 4} textAnchor="end" fontSize={11} fill="var(--muted)">
                {compact(tick)}
              </text>
            </g>
          )
        })}
        {rows.map((row, i) => {
          const cx = PAD.left + slot * (i + 0.5)
          let y = H - PAD.bottom
          const parts = roles.filter((role) => row.by_role[role] > 0)
          return (
            <g key={row.key} opacity={active !== null && active !== i ? 0.55 : 1}>
              {parts.map((role, index) => {
                const height = (plotH * row.by_role[role]) / top
                const last = index === parts.length - 1
                const rect = <rect key={role} x={cx - barW / 2} y={y - height + (index ? 1 : 0)} width={barW} height={Math.max(height - (index ? 2 : 0), 1)} rx={last ? 4 : 1} fill={roleColor(role)} />
                y -= height
                return rect
              })}
              {i % every === 0 && (
                <text x={cx} y={H - 6} textAnchor="middle" fontSize={11} fill={i === active ? 'var(--text)' : 'var(--muted)'}>
                  {row.label}
                </text>
              )}
              <rect x={PAD.left + slot * i} y={PAD.top} width={slot} height={plotH + PAD.bottom} fill="transparent" style={{ touchAction: 'pan-y' }} onPointerEnter={() => setActive(i)} onPointerDown={() => setActive(i)} />
            </g>
          )
        })}
      </svg>
    </>
  )
}

// ── 역할별 표 ──

function RoleTable({ data, picked, onPick }: { data: TokenReport; picked: Picked | null; onPick: (about: Picked | null) => void }) {
  const top = Math.max(...data.roles.map((row) => row.prompt), 1)
  return (
    <table className="tk-table">
      <thead>
        <tr>
          <th>역할</th>
          <th>턴</th>
          <th>입력</th>
          <th className="tk-hide-p tk-left">비중</th>
          <th className="tk-hide-p">캐시</th>
          <th>턴당 새로</th>
          <th>턴당 이어</th>
        </tr>
      </thead>
      <tbody>
        {data.roles.map((row) => (
          <RoleLine key={row.role} row={row} top={top} on={picked?.note === roleNote(row)} onPick={onPick} />
        ))}
      </tbody>
    </table>
  )
}

const roleNote = (row: RoleRow) => `역할 ${row.role}(${roleLabel(row.role)})`

function RoleLine({ row, top, on, onPick }: { row: RoleRow; top: number; on: boolean; onPick: (about: Picked | null) => void }) {
  const resumed = row.resumed_turns
  const fresh = row.fresh_turns
  const blown = resumed.turns > 0 && fresh.turns > 0 && resumed.avg_prompt >= fresh.avg_prompt * 3 && resumed.avg_prompt >= 20_000
  return (
    <tr className={on ? 'pick' : undefined} onClick={() => onPick(on ? null : { label: roleLabel(row.role), note: roleNote(row) })}>
      <td>
        <button type="button" className="tk-name" aria-pressed={on} title="상담에 붙이기">
          <i style={{ background: roleColor(row.role) }} />
          {roleLabel(row.role)}
        </button>
      </td>
      <td>{row.turns.toLocaleString('ko')}</td>
      <td>{compact(row.prompt)}</td>
      <td className="tk-hide-p tk-left">
        <div className="tk-bar">
          <b style={{ width: `${(row.prompt / top) * 100}%`, background: roleColor(row.role) }} />
        </div>
      </td>
      <td className="tk-hide-p">{percent(row.cache_read, row.prompt)}%</td>
      <td>{fresh.turns > 0 ? man(fresh.avg_prompt) : '—'}</td>
      <td className={blown ? 'tk-warn' : undefined}>{resumed.turns > 0 ? man(resumed.avg_prompt) : '—'}</td>
    </tr>
  )
}

// ── 프롬프트 구성, 모델별 ──

function Composition({ roles, onPick }: { roles: RoleRow[]; onPick: (about: Picked | null) => void }) {
  const rows = roles
    .map((row) => ({ row, shares: chunkShares(row.sections) }))
    .filter((item): item is { row: RoleRow; shares: NonNullable<ReturnType<typeof chunkShares>> } => item.shares !== null)
    .slice(0, 5)
  if (rows.length === 0) return <p className="tk-muted">이 기간에는 프롬프트 덩어리 기록이 없습니다.</p>
  return (
    <>
      <div className="tk-legend">
        {CHUNKS.map((chunk) => (
          <span key={chunk.id}>
            <i style={{ background: chunk.color }} />
            {chunk.label}
          </span>
        ))}
      </div>
      {rows.map(({ row, shares }) => {
        const main = shares.reduce((best, item) => (item.share > best.share ? item : best))
        const mainLabel = CHUNKS.find((chunk) => chunk.id === main.id)?.label ?? ''
        return (
          <button
            key={row.role}
            type="button"
            className="tk-hbar"
            title={`${mainLabel} ${Math.round(main.share * 100)}%`}
            onClick={() => onPick({ label: `${roleLabel(row.role)} · 프롬프트 구성`, note: `${roleNote(row)}의 프롬프트 구성` })}
          >
            <span>{roleLabel(row.role)}</span>
            <span className="tk-stack">
              {shares.map((item) => {
                const chunk = CHUNKS.find((entry) => entry.id === item.id)
                return item.share > 0 ? <b key={item.id} style={{ width: `${item.share * 100}%`, background: chunk?.color }} /> : null
              })}
            </span>
            <span className="tk-v">{Math.round(main.share * 100)}%</span>
          </button>
        )
      })}
    </>
  )
}

function Models({ models }: { models: ModelRow[] }) {
  const top = Math.max(...models.map((row) => row.prompt), 1)
  return (
    <>
      {models.map((row) => (
        <div key={row.model} className="tk-hbar tk-plain" title={row.model}>
          <span>{modelLabel(row.model)}</span>
          <span className="tk-stack">
            <b style={{ width: `${(row.prompt / top) * 100}%`, background: 'var(--tk-1)' }} />
          </span>
          <span className="tk-v">{compact(row.prompt)}</span>
        </div>
      ))}
      <div className="tk-lat">
        <span>응답 시간</span>
        <span>p50</span>
        <span>p95</span>
        {models.map((row) => (
          <Latency key={row.model} row={row} />
        ))}
      </div>
    </>
  )
}

function Latency({ row }: { row: ModelRow }) {
  return (
    <>
      <span>{modelLabel(row.model)}</span>
      <b>{seconds(row.latency_p50)}</b>
      <b>{seconds(row.latency_p95)}</b>
    </>
  )
}
