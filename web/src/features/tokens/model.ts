import { create } from 'zustand'

/** 서버 `GET /api/tokens/summary`의 응답. */
export type Range = 'today' | '7d' | '30d'

export const RANGES: { id: Range; label: string }[] = [
  { id: 'today', label: '오늘' },
  { id: '7d', label: '7일' },
  { id: '30d', label: '30일' },
]

export interface Totals {
  turns: number
  calls: number
  prompt: number
  fresh: number
  cache_read: number
  cache_write: number
  output: number
  cost: number | null
  retry_calls: number
  failover_calls: number
  error_calls: number
  latency_p50: number | null
  latency_p95: number | null
}

export interface PerTurn {
  turns: number
  avg_prompt: number
  avg_output: number
}

export interface RoleRow extends Totals {
  role: string
  share: number
  fresh_turns: PerTurn
  resumed_turns: PerTurn
  sections: Record<string, number>
}

export interface ModelRow extends Totals {
  model: string
}

export interface DailyRow {
  key: string
  label: string
  by_role: Record<string, number>
}

export interface Insight {
  tone: 'wait' | 'ok' | 'err'
  text: string
  detail: string | null
  ask: string | null
}

export interface TokenReport {
  range: Range
  /** Langfuse API가 바뀌어 못 읽을 때의 안내. */
  api_problem?: string | null
  generated_at_ms: number
  from_ms: number
  to_ms: number
  bucket: 'hour' | 'day'
  totals: Totals
  roles: RoleRow[]
  models: ModelRow[]
  daily: DailyRow[]
  insights: Insight[]
  corrected: number
  /** Langfuse 화면 주소. 없으면 "Langfuse 열기"를 보이지 않는다. */
  link: string | null
}

export interface Models {
  choice: string
  options: { id: string; label: string }[]
}

// ── 이름과 색 ──

const ROLE_LABEL: Record<string, string> = {
  coordinator: '코디네이터',
  thread: '스레드',
  game_zone: '게임존',
  ledger: '가계부 대화',
  scheduled: '예약 실행',
  chat: '대화',
  self_heal: '자가 수정',
  tokens: '토큰 상담',
}

export const roleLabel = (role: string): string => ROLE_LABEL[role] ?? role

/** 역할마다 늘 같은 색. 표의 점, 하루 막대, 범례가 같은 색을 쓴다. */
const ROLE_SLOT: Record<string, number> = { ledger: 1, thread: 2, coordinator: 3, game_zone: 4, scheduled: 5, chat: 6, self_heal: 7, tokens: 8 }

export const roleColor = (role: string): string => `var(--tk-${ROLE_SLOT[role] ?? 9})`

/** 프롬프트 덩어리(`est_tokens_*`)를 화면의 다섯 묶음으로. */
export const CHUNKS: { id: string; label: string; keys: string[]; color: string }[] = [
  { id: 'instructions', label: '지침', keys: ['instructions'], color: 'var(--tk-5)' },
  { id: 'memory', label: '메모리·검색', keys: ['memory', 'search'], color: 'var(--tk-3)' },
  { id: 'history', label: '대화 기록', keys: ['recap', 'session_base', 'history'], color: 'var(--tk-1)' },
  { id: 'tools', label: '도구 결과', keys: ['tool_results'], color: 'var(--tk-2)' },
  { id: 'message', label: '메시지', keys: ['message'], color: 'var(--tk-4)' },
]

/** 한 역할의 덩어리별 비중(0~1). 합이 0이면 null. */
export function chunkShares(sections: Record<string, number>): { id: string; share: number }[] | null {
  const known = new Set(CHUNKS.flatMap((chunk) => chunk.keys))
  const total = Object.values(sections).reduce((sum, value) => sum + value, 0)
  if (total <= 0) return null
  return CHUNKS.map((chunk) => {
    let value = chunk.keys.reduce((sum, key) => sum + (sections[key] ?? 0), 0)
    // 모르는 덩어리는 메시지·기타 쪽에 합친다.
    if (chunk.id === 'message') value += Object.entries(sections).reduce((sum, [key, amount]) => sum + (known.has(key) ? 0 : amount), 0)
    return { id: chunk.id, share: value / total }
  })
}

// ── 숫자 ──

/** 18.4M, 486K처럼 짧게. */
export function compact(value: number): string {
  if (value >= 1e9) return `${trim(value / 1e9)}B`
  if (value >= 1e6) return `${trim(value / 1e6)}M`
  if (value >= 1e3) return `${trim(value / 1e3, value >= 1e5 ? 0 : 1)}K`
  return String(Math.round(value))
}

function trim(value: number, digits = 1): string {
  return value.toFixed(digits).replace(/\.0+$/, '')
}

/** 2.6만, 11.8만처럼 한국어 단위로. */
export function man(value: number): string {
  if (value >= 1e8) return `${trim(value / 1e8)}억`
  if (value >= 1e4) return `${trim(value / 1e4)}만`
  return Math.round(value).toLocaleString('ko')
}

export const percent = (part: number, whole: number): number => (whole > 0 ? Math.round((part * 100) / whole) : 0)

export const seconds = (value: number | null): string => (value === null ? '—' : `${value.toFixed(1)}s`)

/** 모델 id를 사람이 읽는 이름으로. 모르면 그대로. */
export function modelLabel(model: string): string {
  const gemini = /^gemini-\d+-([a-z]+)/.exec(model)
  if (gemini) return gemini[1][0].toUpperCase() + gemini[1].slice(1)
  const claude = /^claude-([a-z]+)-(\d+)(?:-(\d+))?/.exec(model)
  if (claude) return `${claude[1][0].toUpperCase()}${claude[1].slice(1)} ${claude[2]}${claude[3] ? `.${claude[3]}` : ''}`
  return model
}

export function agoLabel(at: number, now: number): string {
  const minutes = Math.floor((now - at) / 60_000)
  if (minutes < 1) return '방금'
  if (minutes < 60) return `${minutes}분 전`
  return `${Math.floor(minutes / 60)}시간 전`
}

/** 비용이 잡힌 호출이 있을 때만 보이는 비용 칸. */
export const costLabel = (cost: number): string => `$${cost.toFixed(2)}`

// ── 상담에 붙이는 화면 정보 ──

/** 사용자가 고른 것. 상담 입력칸에 붙고 메시지 앞에 줄로 실려 간다. */
export interface Picked {
  /** 입력칸 위에 보일 이름. 예: `스레드 · 프롬프트 구성`. */
  label: string
  /** 모델이 읽을 말. */
  note: string
}

const CONTEXT = /^\[화면: [^\n]*\]\n/

/** 보고 있는 기간과 고른 것을 메시지 앞에 붙인다(모델만 보고, 화면에서는 뗀다). */
export function withContext(text: string, range: Range, picked: Picked | null): string {
  const clean = (value: string) => value.replace(/[[\]\r\n]/g, ' ')
  const span = RANGES.find((item) => item.id === range)?.label ?? range
  const item = picked ? `, 고른 것: ${clean(picked.note)} <${clean(picked.label)}>` : ''
  return `[화면: 기간 ${span}(${range})${item}]\n${text}`
}

export function splitContext(text: string): { text: string; picked: string | null } {
  const head = CONTEXT.exec(text)?.[0]
  if (!head) return { text, picked: null }
  const picked = /<([^>]*)>\]\n$/.exec(head)?.[1] ?? null
  return { text: text.slice(head.length), picked }
}

/** 대화가 열렸는지 알리는 번호. 다른 화면이 필요할 때 쓴다. */
export const useTokenRev = create<{ rev: number; bump: () => void }>((set) => ({
  rev: 0,
  bump: () => set((state) => ({ rev: state.rev + 1 })),
}))

/** 어느 회사로 질문이 가는지. */
export function companyOf(model: string): string {
  if (model === 'auto' || model.startsWith('gemini')) return 'Google'
  return model.startsWith('claude') ? 'Anthropic' : 'OpenAI'
}
