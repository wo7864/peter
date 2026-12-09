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
