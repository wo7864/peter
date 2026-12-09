import { describe, expect, it } from 'vitest'
import { diffDirection, parseDirection, splitAnswer } from './direction'

describe('parseDirection', () => {
  it('splits focus, reason and items', () => {
    const d = parseDirection('보스 3 전에 DEF부터 맞춘다.\n보스 3의 1타가 아프다.\n- ATK 2 : DEF 2 : HP 1\n- 돈벌이 판 섞기\n')
    expect(d).toEqual({
      focus: '보스 3 전에 DEF부터 맞춘다.',
      why: '보스 3의 1타가 아프다.',
      items: ['ATK 2 : DEF 2 : HP 1', '돈벌이 판 섞기'],
    })
  })

  it('uses the first item as focus when there is no prose', () => {
    expect(parseDirection('- a\n- b')?.focus).toBe('a')
    expect(parseDirection('  ')).toBeNull()
  })
})

describe('splitAnswer', () => {
  it('pulls out direction blocks, even an unfinished one', () => {
    expect(splitAnswer('좋아요.\n```direction\n목표\n- x\n```\n확정해 주세요.')).toEqual([
      { kind: 'text', text: '좋아요.' },
      { kind: 'proposal', text: '목표\n- x' },
      { kind: 'text', text: '확정해 주세요.' },
    ])
    expect(splitAnswer('바꿀게요\n```direction\n목표')).toEqual([
      { kind: 'text', text: '바꿀게요' },
      { kind: 'proposal', text: '목표' },
    ])
  })
})

describe('diffDirection', () => {
  it('marks removed, added and kept lines', () => {
    expect(diffDirection('A\n- b\n- c', 'B\n- b')).toEqual([
      { sign: '-', text: 'A' },
      { sign: '-', text: 'c' },
      { sign: '+', text: 'B' },
      { sign: ' ', text: 'b' },
    ])
  })
})
