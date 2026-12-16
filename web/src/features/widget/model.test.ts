import { describe, expect, it } from 'vitest'
import { elapsed, plainReply } from './model'

describe('위젯', () => {
  it('지난 시간을 짧게 쓴다', () => {
    const now = 10_000_000
    expect(elapsed(null, now)).toBe('')
    expect(elapsed(now - 30_000, now)).toBe('방금')
    expect(elapsed(now - 4 * 60_000, now)).toBe('4분')
    expect(elapsed(now - 60 * 60_000, now)).toBe('1시간')
    expect(elapsed(now - 65 * 60_000, now)).toBe('1시간 5분')
  })

  it('답에서 카드와 마크다운 기호를 뺀다', () => {
    expect(plainReply('## 이번 달\n**41만 원** 썼어요.\n\n```a2ui\n{"a":1}\n```')).toBe('이번 달\n41만 원 썼어요.')
    expect(plainReply('```a2ui\n{"a":1}')).toBe('답은 큰 창에서 볼 수 있어요.')
  })
})
