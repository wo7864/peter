// Peter가 A2UI에 더한 표시용 컴포넌트(Stat, Badge, Progress, Table, Steps, Callout)의 값 정리.
// 에이전트가 보낸 값은 모양이 제각각일 수 있어, 그리기 전에 여기서 안전한 형태로 바꾼다.
import { isObject, type Json } from './protocol'

export type Tone = 'ok' | 'wait' | 'err' | 'run' | 'neutral'

const TONES: Tone[] = ['ok', 'wait', 'err', 'run', 'neutral']
const TONE_ALIASES: Record<string, Tone> = {
  success: 'ok',
  good: 'ok',
  warn: 'wait',
  warning: 'wait',
  attention: 'wait',
  error: 'err',
  danger: 'err',
  fail: 'err',
  info: 'run',
  active: 'run',
}

export function toneOf(value: unknown): Tone {
  const key = typeof value === 'string' ? value.trim().toLowerCase() : ''
  return TONES.find((tone) => tone === key) ?? TONE_ALIASES[key] ?? 'neutral'
}

export function cellText(value: Json | undefined): string {
  if (value === undefined || value === null) return ''
  return typeof value === 'object' ? JSON.stringify(value) : String(value)
}

export interface ProgressModel {
  value: number
  total: number
  /** 0~100. */
  percent: number
  /** 칸 나눔 막대일 때 칸마다 채웠는지. 아니면 null. */
  segments: boolean[] | null
}

const MAX_SEGMENTS = 40

export function progressModel(value: unknown, total: unknown, segmented: unknown): ProgressModel {
  const rawTotal = Number(total)
  const safeTotal = Number.isFinite(rawTotal) && rawTotal > 0 ? rawTotal : 100
  const rawValue = Number(value)
  const safeValue = Math.min(Math.max(Number.isFinite(rawValue) ? rawValue : 0, 0), safeTotal)
  const count = Math.min(Math.round(safeTotal), MAX_SEGMENTS)
  const wanted = segmented === true || segmented === 'true'
  return {
    value: safeValue,
    total: safeTotal,
    percent: (safeValue / safeTotal) * 100,
    segments:
      wanted && Number.isInteger(safeTotal) && count >= 1
        ? Array.from({ length: count }, (_, index) => index < Math.floor(safeValue))
        : null,
  }
}

export interface TableModel {
  head: string[]
  body: string[][]
}

/** `columns`는 글자 배열이거나 `{label, key}` 배열. 행은 배열이거나 `key`로 값을 찾는 객체. */
export function tableModel(columns: unknown, rows: unknown): TableModel {
  const cols = (Array.isArray(columns) ? columns : []).map((column, index) => {
    if (isObject(column)) {
      const label = cellText(column.label as Json) || cellText(column.title as Json) || cellText(column.key as Json)
      return { label, key: typeof column.key === 'string' ? column.key : label }
    }
    return { label: cellText(column as Json), key: String(index) }
  })
  const body = (Array.isArray(rows) ? rows : []).map((row) => {
    if (Array.isArray(row)) return row.map((cell) => cellText(cell as Json))
    if (isObject(row)) return cols.map((col) => cellText((row[col.key] ?? row[col.label]) as Json))
    return [cellText(row as Json)]
  })
  const width = Math.max(cols.length, ...body.map((row) => row.length), 0)
  const head = Array.from({ length: width }, (_, index) => cols[index]?.label ?? '')
  return { head, body: body.map((row) => Array.from({ length: width }, (_, index) => row[index] ?? '')) }
}

export interface StepModel {
  title: string
  detail: string
  done: boolean
}

export function stepsModel(items: unknown): StepModel[] {
  return (Array.isArray(items) ? items : []).map((item) => {
    if (isObject(item)) {
      return {
        title: cellText((item.title ?? item.text ?? item.label) as Json),
        detail: cellText((item.detail ?? item.sub ?? item.description) as Json),
        done: item.done === true || item.done === 'true',
      }
    }
    return { title: cellText(item as Json), detail: '', done: false }
  })
}

// ── 차트 ──

export type ChartKind = 'bar' | 'stacked' | 'line' | 'area' | 'pie' | 'donut'

export interface ChartSeries {
  name: string
  values: number[]
}

export interface ChartModel {
  kind: ChartKind
  labels: string[]
  series: ChartSeries[]
  /** 값 뒤에 붙일 단위. 예: "원". */
  unit: string
}

const CHART_KIND_ALIASES: Record<string, ChartKind> = {
  bar: 'bar',
  column: 'bar',
  stacked: 'stacked',
  stackedbar: 'stacked',
  'stacked-bar': 'stacked',
  stacked_bar: 'stacked',
  line: 'line',
  area: 'area',
  pie: 'pie',
  donut: 'donut',
  doughnut: 'donut',
  ring: 'donut',
}

export function chartKindOf(value: unknown, stacked?: unknown): ChartKind {
  const key = typeof value === 'string' ? value.trim().toLowerCase() : ''
  const kind = CHART_KIND_ALIASES[key] ?? 'bar'
  return kind === 'bar' && (stacked === true || stacked === 'true') ? 'stacked' : kind
}

function chartNumber(value: unknown): number {
  const number = typeof value === 'string' ? Number(value.replace(/,/g, '')) : Number(value)
  return Number.isFinite(number) ? number : 0
}

/** 에이전트가 보낸 차트 값을 그릴 수 있는 형태로 정리한다. 음수·숫자 아닌 값은 0으로 본다. */
export function chartModel(input: { type?: unknown; stacked?: unknown; labels?: unknown; series?: unknown; values?: unknown; unit?: unknown }): ChartModel {
  const labels = Array.isArray(input.labels) ? input.labels.map((label) => String(label)) : []
  let series: ChartSeries[] = (Array.isArray(input.series) ? (input.series as unknown[]).filter(isObject) : []).map((item) => ({
    name: String(item.name ?? ''),
    values: (Array.isArray(item.values) ? item.values : []).map((value) => Math.max(0, chartNumber(value))),
  }))
  // 파이·도넛은 값 배열만 줘도 받는다.
  if (!series.length && Array.isArray(input.values)) series = [{ name: '', values: input.values.map((value) => Math.max(0, chartNumber(value))) }]
  return { kind: chartKindOf(input.type, input.stacked), labels, series, unit: typeof input.unit === 'string' ? input.unit : '' }
}

export interface ChartSlice {
  label: string
  value: number
  /** 0~100. */
  percent: number
}

const MAX_SLICES = 8

/** 첫 계열을 조각으로 바꾼다. 0인 조각은 빼고, 8개를 넘으면 작은 것들을 "기타"로 묶는다. */
export function chartSlices(model: ChartModel): ChartSlice[] {
  const values = model.series[0]?.values ?? []
  let rows = values.map((value, i) => ({ label: model.labels[i] ?? String(i + 1), value })).filter((row) => row.value > 0)
  if (rows.length > MAX_SLICES) {
    const sorted = [...rows].sort((a, b) => b.value - a.value)
    const keep = new Set(sorted.slice(0, MAX_SLICES - 1))
    const rest = rows.filter((row) => !keep.has(row)).reduce((sum, row) => sum + row.value, 0)
    rows = [...rows.filter((row) => keep.has(row)), { label: '기타', value: rest }]
  }
  const total = rows.reduce((sum, row) => sum + row.value, 0) || 1
  return rows.map((row) => ({ ...row, percent: (row.value / total) * 100 }))
}

/** 가로축 눈금용: max 이하를 덮는 보기 좋은 간격(1·2·5 × 10^n)으로 눈금 값을 만든다. */
export function niceTicks(max: number, want = 4): number[] {
  if (!(max > 0)) return [0, 1]
  const raw = max / want
  const base = 10 ** Math.floor(Math.log10(raw))
  const step = [1, 2, 5, 10].map((m) => m * base).find((s) => s >= raw) ?? raw
  const ticks: number[] = []
  for (let i = 0; i < 12; i++) {
    ticks.push(i * step)
    if (i * step >= max) break
  }
  return ticks
}

/** 눈금용 짧은 숫자: 12000 → "1.2만". */
export function compactNumber(value: number): string {
  return new Intl.NumberFormat('ko', { notation: 'compact', maximumFractionDigits: 1 }).format(value)
}

/** 도넛·파이 조각의 SVG 경로. 각도는 12시 방향에서 시계 방향, 0~1(한 바퀴 = 1). */
export function arcPath(cx: number, cy: number, outer: number, inner: number, from: number, to: number): string {
  const span = Math.min(to - from, 0.99999)
  const point = (r: number, t: number) => `${(cx + r * Math.sin(2 * Math.PI * t)).toFixed(2)} ${(cy - r * Math.cos(2 * Math.PI * t)).toFixed(2)}`
  const large = span > 0.5 ? 1 : 0
  const end = from + span
  const head = `M ${point(outer, from)} A ${outer} ${outer} 0 ${large} 1 ${point(outer, end)}`
  return inner > 0 ? `${head} L ${point(inner, end)} A ${inner} ${inner} 0 ${large} 0 ${point(inner, from)} Z` : `${head} L ${cx} ${cy} Z`
}
