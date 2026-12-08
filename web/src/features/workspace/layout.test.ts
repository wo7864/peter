import { describe, expect, it } from 'vitest'
import { arrange, type Group } from './layout'

const thread = (id: string) => ({ id, title: id, kind: { type: 'thread' as const, session: id } })

describe('arrange', () => {
  const columns = [{ project: 'a' }, { project: 'b' }, { project: 'c' }, { project: 'd' }, { project: 'e' }]

  it('keeps the most recently seen columns in front, in their own order', () => {
    const seen = { a: 5, b: 1, c: 4, d: 3, e: 2 }
    const { front, back } = arrange(columns, {}, seen, 4)
    expect(front.map((column) => column.project)).toEqual(['a', 'c', 'd', 'e'])
    expect(back.map((column) => column.project)).toEqual(['b'])
  })

  it('counts a project with attached tabs as two columns', () => {
    const groups: Record<string, Group> = { a: { tabs: [thread('t')], active: 't', detached: [] } }
    const seen = { a: 5, b: 4, c: 3, d: 2, e: 1 }
    const { front, back } = arrange(columns, groups, seen, 4)
    expect(front.map((column) => column.project)).toEqual(['a', 'b', 'c'])
    expect(back.map((column) => column.project)).toEqual(['d', 'e'])
  })

  it('always shows the latest column even when it is wider than the screen', () => {
    const groups: Record<string, Group> = { a: { tabs: [thread('t')], active: 't', detached: [] } }
    const { front } = arrange([{ project: 'a' }], groups, { a: 1 }, 1)
    expect(front).toHaveLength(1)
  })
})
