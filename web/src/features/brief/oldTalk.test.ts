import { describe, expect, it } from 'vitest'
import type { ChatItem } from '../chat/model'
import { COLLAPSE_AFTER_DAYS, groupTurns, isOld, summaryOf } from './oldTalk'

const DAY = 24 * 60 * 60 * 1000
const now = Date.UTC(2026, 11, 28)
const user = (key: string, at?: number): ChatItem => ({ kind: 'user', key, text: '일정 알려줘', queued: false, at })
const peter = (key: string, at?: number, text = '오늘은 회의가 두 개 있어요. 나머지는 비어 있어요.'): ChatItem => ({ kind: 'assistant', key, text, at })
const all = () => true

describe('오래된 대화 접기', () => {
  it('사흘이 지나고 앱을 본 뒤가 아니면 접는다', () => {
    const [turn] = groupTurns([user('1', now - 4 * DAY), peter('2', now - 4 * DAY)], all)
    expect(isOld(turn, now, now)).toBe(true)
    expect(isOld(turn, now, now - 5 * DAY)).toBe(false)
  })
  it('사흘 안이거나 시각을 모르면 그대로 둔다', () => {
    const [recent] = groupTurns([user('1', now - (COLLAPSE_AFTER_DAYS - 1) * DAY)], all)
    expect(isOld(recent, now, now)).toBe(false)
    const [unknown] = groupTurns([user('2'), peter('3')], all)
    expect(isOld(unknown, now, now)).toBe(false)
  })
  it('답을 기다리는 카드가 있으면 접지 않는다', () => {
    const ask: ChatItem = { kind: 'tool', key: '9', id: 'a', name: 'ask_user', input: {}, status: 'done', summary: null, at: now - 9 * DAY }
    const [turn] = groupTurns([ask], all)
    expect(isOld(turn, now, now)).toBe(false)
  })
  it('요약은 내 말과 답의 첫 문장', () => {
    const [turn] = groupTurns([user('1', 1), peter('2', 1)], all)
    expect(summaryOf(turn)).toBe('일정 알려줘 → 오늘은 회의가 두 개 있어요.')
  })
  it('요약 줄에 내부 대화 ID를 드러내지 않는다', () => {
    const text = '최근 작업 대화(9ee75ebe-c873-4a31-ba38-c72aa0786e9f, 713a4757-5ffd-4f00-8a11-0123456789ab)를 읽었어요. 끝.'
    const [turn] = groupTurns([peter('1', now, text)], all)
    expect(summaryOf(turn)).toBe('최근 작업 대화를 읽었어요.')
  })
})
