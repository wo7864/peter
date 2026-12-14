import { describe, expect, it } from 'vitest'
import { agoLabel, chunkShares, compact, man, modelLabel, percent, roleColor, roleLabel, splitContext, withContext } from './model'

describe('숫자 표기', () => {
  it('짧은 영문 단위와 한국어 단위', () => {
    expect(compact(486_000)).toBe('486K')
    expect(compact(18_400_000)).toBe('18.4M')
    expect(compact(950)).toBe('950')
    expect(compact(1_500)).toBe('1.5K')
    expect(man(118_000)).toBe('11.8만')
    expect(man(26_000)).toBe('2.6만')
    expect(man(9_800)).toBe('9,800')
    expect(percent(1, 4)).toBe(25)
    expect(percent(1, 0)).toBe(0)
  })

  it('모델 이름', () => {
    expect(modelLabel('gemini-4-hydrogen-medium')).toBe('Hydrogen')
    expect(modelLabel('claude-opus-5-5')).toBe('Opus 5.5')
    expect(modelLabel('claude-haiku-4')).toBe('Haiku 4')
    expect(modelLabel('gpt-x')).toBe('gpt-x')
  })

  it('역할 이름과 색', () => {
    expect(roleLabel('ledger')).toBe('가계부 대화')
    expect(roleLabel('weird')).toBe('weird')
    expect(roleColor('ledger')).toBe('var(--tk-1)')
    expect(roleColor('weird')).toBe('var(--tk-9)')
  })

  it('몇 분 전', () => {
    expect(agoLabel(1_000, 20_000)).toBe('방금')
    expect(agoLabel(0, 3 * 60_000 + 5)).toBe('3분 전')
    expect(agoLabel(0, 130 * 60_000)).toBe('2시간 전')
  })
})

describe('프롬프트 덩어리', () => {
  it('다섯 묶음으로 합치고 모르는 덩어리는 메시지에 넣는다', () => {
    const shares = chunkShares({ instructions: 10, memory: 5, search: 5, history: 20, session_base: 20, tool_results: 30, message: 5, other: 5 })
    expect(shares?.map((item) => [item.id, Math.round(item.share * 100)])).toEqual([
      ['instructions', 10],
      ['memory', 10],
      ['history', 40],
      ['tools', 30],
      ['message', 10],
    ])
    expect(chunkShares({})).toBeNull()
  })
})

describe('상담에 붙이는 화면 정보', () => {
  it('붙인 줄은 모델만 보고 화면에서는 뗀다', () => {
    const text = withContext('왜 커?', '7d', { label: '스레드 · 프롬프트 구성', note: '역할 thread의 프롬프트 구성' })
    expect(text.startsWith('[화면: 기간 7일(7d), 고른 것: 역할 thread의 프롬프트 구성 <스레드 · 프롬프트 구성>]\n')).toBe(true)
    expect(splitContext(text)).toEqual({ text: '왜 커?', picked: '스레드 · 프롬프트 구성' })
    expect(splitContext('그냥 말')).toEqual({ text: '그냥 말', picked: null })
  })

  it('고른 것이 없으면 기간만 붙는다', () => {
    const text = withContext('요약해줘', 'today', null)
    expect(text).toBe('[화면: 기간 오늘(today)]\n요약해줘')
    expect(splitContext(text)).toEqual({ text: '요약해줘', picked: null })
  })

  it('이름에 괄호나 줄바꿈이 있어도 줄을 벗어나지 않는다', () => {
    const text = withContext('x', '30d', { label: 'a]\nb', note: 'n[1]' })
    expect(text.split('\n')[0].endsWith(']')).toBe(true)
    expect(splitContext(text).text).toBe('x')
  })
})
