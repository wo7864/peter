import { describe, expect, it } from 'vitest'
import type { Transaction } from './model'
import { changeRows, changeTitle, savedBatch, splitContext, withContext, type Batch } from './talk'

const item = (over: Partial<Transaction>): Transaction => ({
  id: 'a1b2c3d4e5',
  occurred_at: '2026-12-13 14:05',
  merchant: '한솔마트',
  amount: 1860,
  kind: 'approval',
  card: null,
  installment: null,
  cumulative: null,
  suspect: null,
  category: null,
  memo: null,
  ...over,
})
const batch = (edits: Batch['edits']): Batch => ({ id: 'b', created_at: '', actor: 'agent', undone: false, delta: 0, edits })

describe('ledger talk', () => {
  it('shows amount fixes and groups confirmed rows', () => {
    const flagged = item({ suspect: '안 맞음' })
    const rows = changeRows(
      batch([
        { before: flagged, after: item({ amount: 18600 }), reason: '누적 금액으로 계산' },
        { before: flagged, after: item({}), reason: '누적 금액과 일치' },
        { before: flagged, after: item({}), reason: '누적 금액과 일치' },
      ]),
    )
    expect(rows).toEqual([
      { title: '한솔마트', sub: '12/13 · 누적 금액으로 계산', from: '1,860원', to: '18,600원' },
      { title: '금액이 맞는 내역 2건', sub: '확인 표시 · 누적 금액과 일치', from: '확인 필요', to: '맞음' },
    ])
  })

  it('groups many labels by category', () => {
    const edits = Array.from({ length: 7 }, (_, index) => {
      const before = item({ merchant: `가게${index}` })
      return { before, after: { ...before, category: index < 5 ? '식비' : '카페' }, reason: null }
    })
    expect(changeTitle(batch(edits))).toBe('7건 분류했어요')
    expect(changeRows(batch(edits))).toEqual([
      { title: '식비', sub: '가게0 외 4곳', from: null, to: '5건' },
      { title: '카페', sub: '가게5 외 1곳', from: null, to: '2건' },
    ])
  })

  it('hides the screen context from the bubble', () => {
    const sent = withContext('이거 식비야', '2026-12', item({ merchant: '한솔 [본점]\n마트' }))
    expect(sent.split('\n')).toHaveLength(2)
    expect(splitContext(sent)).toEqual({ text: '이거 식비야', picked: '한솔  본점  마트 1,860원' })
    expect(splitContext(withContext('정리해줘', '2026-12', null))).toEqual({ text: '정리해줘', picked: null })
  })

  it('reads the batch id only when rows changed', () => {
    expect(savedBatch('저장함. batch 1a2b3c4d · 내역 3건 바뀜')).toBe('1a2b3c4d')
    expect(savedBatch('저장함. batch 1a2b3c4d · 내역 0건 바뀜')).toBeNull()
    expect(savedBatch('저장하지 않았다.')).toBeNull()
  })
})
