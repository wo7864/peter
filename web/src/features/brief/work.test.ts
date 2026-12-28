import { describe, expect, it } from 'vitest'
import type { Coding, Work } from './model'
import { workRows } from './work'

const work = (session: string, at: number | null, outcome?: Work['outcome']): Work => ({ session, project_name: '가계부', title: session, activity: null, at, outcome })
const coding = (id: string, state: Coding['state'], at: number | null, tool: Coding['tool'] = 'claude'): Coding => ({ id, tool, title: id, folder: 'agent', state, at })
const titles = (rows: { title: string }[]) => rows.map((row) => row.title)

describe('workRows', () => {
  it('확인 기다림, 중단, 진행(최신순) 순이고 내 대화는 뺀다', () => {
    const { shown } = workRows({
      running: [work('peter-old', 1), work('chief', 9), work('peter-new', 5)],
      done: [work('failed', 2, 'error')],
      coding: [coding('run', 'running', 3), coding('wait', 'waiting', 1)],
      mine: 'chief',
    })
    expect(titles(shown)).toEqual(['wait', 'failed', 'peter-new', 'run', 'peter-old'])
  })

  it('완료·취소·답 나옴은 끝난 일로 접는다', () => {
    const { shown, finished } = workRows({
      running: [],
      done: [work('ok', 1, 'completed'), work('cancel', 3, 'cancelled'), work('limit', 4, 'max_tokens')],
      coding: [coding('answer', 'answered', 2, 'codex')],
    })
    expect(titles(shown)).toEqual(['limit'])
    expect(titles(finished)).toEqual(['cancel', 'answer', 'ok'])
    expect(finished[1]).toMatchObject({ place: 'agent', suffix: 'Codex', label: '답 나옴' })
  })

  it('여섯 줄을 넘으면 나머지를 접고, 제목이 없으면 이름을 붙인다', () => {
    const list = Array.from({ length: 8 }, (_, index) => coding(`c${index}`, 'running', index))
    list[7] = { ...list[7], title: null }
    const { shown, more } = workRows({ running: [], done: [], coding: list })
    expect(shown).toHaveLength(6)
    expect(shown[0].title).toBe('제목 없는 작업')
    expect(titles(more)).toEqual(['c1', 'c0'])
  })
})
