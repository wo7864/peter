import { create } from 'zustand'
import { money, type Transaction } from './model'

/** 변경 묶음 하나(`/api/ledger/batches/{id}`). */
export interface Batch {
  id: string
  created_at: string
  actor: string
  undone: boolean
  delta: number
  edits: { before: Transaction | null; after: Transaction | null; reason: string | null }[]
  reports?: { date: string; analysis: boolean; charts: [number, number] | null; reason: string | null }[]
}

export interface Summary {
  month: string
  through: number
  partial: boolean
  spent: number
  count: number
  previous: number
  has_previous: boolean
  suspect_count: number
  categories: { category: string | null; spent: number; count: number; previous: number }[]
}

export interface Models {
  choice: string
  options: { id: string; label: string }[]
}

/** 대화가 가계부를 고칠 때마다 올라가는 번호. 목록과 카드가 이것을 보고 다시 읽는다. */
export const useLedgerRev = create<{ rev: number; bump: () => void }>((set) => ({
  rev: 0,
  bump: () => set((state) => ({ rev: state.rev + 1 })),
}))

/** 카드에 보일 한 줄. `from`은 지운 줄을 그어 보인다. */
export interface ChangeRow {
  title: string
  sub: string
  from: string | null
  to: string
}

const shortDay = (item: Transaction) => `${Number(item.occurred_at.slice(5, 7))}/${Number(item.occurred_at.slice(8, 10))}`
const name = (item: Transaction) => item.merchant || '(이름 없음)'
const join = (...parts: (string | null | undefined)[]) => parts.filter(Boolean).join(' · ')
const signed = (item: Transaction) => (item.kind === 'cancel' ? -item.amount : item.amount)

/** 가맹점별 분류 줄이 이보다 많으면 분류별로 묶는다. */
const LABEL_ROWS = 5

/** 고치기 전후를 카드의 줄로 바꾼다. 같은 변경은 한 줄로 묶는다. */
export function changeRows(batch: Batch): ChangeRow[] {
  const rows: ChangeRow[] = []
  const names = new Map<string, { from: string; to: string; items: Transaction[]; reason: string | null }>()
  const labels = new Map<string, { from: string; to: string; items: Transaction[]; reason: string | null }>()
  const confirmed: string[] = []
  const push = (map: typeof names, key: string, from: string, to: string, item: Transaction, reason: string | null) => {
    const entry = map.get(key)
    if (entry) entry.items.push(item)
    else map.set(key, { from, to, items: [item], reason })
  }
  for (const { before, after, reason } of batch.edits) {
    if (!before && after) {
      rows.push({ title: name(after), sub: join(shortDay(after), '새로 넣음', reason), from: null, to: money(signed(after)) })
      continue
    }
    if (before && !after) {
      rows.push({ title: name(before), sub: join(shortDay(before), reason), from: money(signed(before)), to: '지움' })
      continue
    }
    if (!before || !after) continue
    const line = (from: string, to: string) => rows.push({ title: name(after), sub: join(shortDay(after), reason), from, to })
    if (before.amount !== after.amount || before.kind !== after.kind) line(money(signed(before)), money(signed(after)))
    if (before.occurred_at !== after.occurred_at) line(before.occurred_at.slice(5), after.occurred_at.slice(5))
    if (before.memo !== after.memo) line(before.memo ?? '메모 없음', after.memo ?? '메모 지움')
    if (before.merchant !== after.merchant) push(names, `${before.merchant}→${after.merchant}`, name(before), name(after), after, reason)
    if (before.category !== after.category) {
      push(labels, `${after.merchant}|${before.category}|${after.category}`, before.category ?? '미분류', after.category ?? '미분류', after, reason)
    }
    if (before.suspect && !after.suspect && before.amount === after.amount) confirmed.push(reason ?? '')
  }
  const times = (items: Transaction[]) => (items.length > 1 ? `${items.length}건` : shortDay(items[0]))
  for (const { from, to, items, reason } of names.values()) rows.push({ title: '가맹점 이름', sub: join(times(items), reason), from, to })
  if (labels.size <= LABEL_ROWS) {
    for (const { from, to, items, reason } of labels.values()) rows.push({ title: name(items[0]), sub: join(times(items), reason), from, to })
  } else {
    const groups = new Map<string, { names: Set<string>; count: number }>()
    for (const { to, items } of labels.values()) {
      const group = groups.get(to) ?? { names: new Set<string>(), count: 0 }
      group.names.add(name(items[0]))
      group.count += items.length
      groups.set(to, group)
    }
    for (const [to, group] of [...groups].sort((a, b) => b[1].count - a[1].count)) {
      const [first] = group.names
      rows.push({ title: to, sub: group.names.size > 1 ? `${first} 외 ${group.names.size - 1}곳` : first, from: null, to: `${group.count}건` })
    }
  }
  if (confirmed.length > 0) {
    const reasons = new Set(confirmed.filter(Boolean))
    rows.push({ title: `금액이 맞는 내역 ${confirmed.length}건`, sub: join('확인 표시', reasons.size === 1 ? [...reasons][0] : null), from: '확인 필요', to: '맞음' })
  }
  for (const { date, analysis, charts, reason } of batch.reports ?? []) {
    const what = [analysis ? '글' : null, charts ? (charts[0] === charts[1] ? '차트' : `차트 ${charts[0]}→${charts[1]}개`) : null]
    rows.push({ title: `${Number(date.slice(5, 7))}/${Number(date.slice(8, 10))} 하루 정산`, sub: reason ?? '', from: null, to: join(...what) || '숫자 갱신' })
  }
  return rows
}

/** 카드 제목. 분류만 했으면 그렇게 말한다. */
export function changeTitle(batch: Batch): string {
  const count = batch.edits.length
  if (count === 0 && batch.reports?.length) return '하루 정산을 고쳤어요'
  const only = (test: (edit: Batch['edits'][number]) => boolean) => count > 0 && batch.edits.every(test)
  if (only((edit) => edit.before === null)) return `${count}건 넣었어요`
  if (only((edit) => edit.after === null)) return `${count}건 지웠어요`
  if (only(({ before, after }) => before !== null && after !== null && before.category !== after.category && before.amount === after.amount && before.merchant === after.merchant))
    return `${count}건 분류했어요`
  return `${count}건 고쳤어요`
}

export function signedMoney(value: number): string {
  return value === 0 ? '같음' : `${value > 0 ? '+' : '−'}${money(Math.abs(value))}`
}

// ── 메시지 앞의 화면 정보 ──

/** 마지막 가계부 대화를 기억하는 localStorage 열쇠. 위젯도 같은 대화를 쓴다. */
export const TALK_KEY = 'peter.ledgerTalk'

const CONTEXT = /^\[화면: [^\n]*\]\n/

/** 보고 있는 달과 고른 내역을 메시지 앞에 붙인다(모델만 보고, 화면에서는 뗀다). */
export function withContext(text: string, month: string, picked: Transaction | null): string {
  // 이름에 괄호나 줄바꿈이 있어도 이 줄을 벗어나지 않게 한다.
  const clean = (value: string) => value.replace(/[[\]\r\n]/g, ' ')
  const item = picked ? `, 고른 내역 #${picked.id.slice(0, 8)} ${picked.occurred_at} ${clean(name(picked))} ${money(signed(picked))}` : ''
  return `[화면: ${month}${item}]\n${text}`
}

export function splitContext(text: string): { text: string; picked: string | null } {
  const head = CONTEXT.exec(text)?.[0]
  if (!head) return { text, picked: null }
  const picked = /고른 내역 #\w+ \S+ \S+ (.+)\]\n$/.exec(head)?.[1] ?? null
  return { text: text.slice(head.length), picked }
}

/** `ledger_write` 결과에서 묶음 id. 저장하지 않았으면 null. */
export function savedBatch(summary: string | null): string | null {
  const found = /^저장함\. batch (\w+) · 내역 (\d+)건/.exec(summary ?? '')
  return found && found[2] !== '0' ? found[1] : null
}

/** 어느 회사로 내역이 가는지. */
export function companyOf(model: string): string {
  if (model === 'auto' || model.startsWith('gemini')) return 'Google'
  return model.startsWith('claude') ? 'Anthropic' : 'OpenAI'
}
