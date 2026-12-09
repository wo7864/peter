import { beforeEach, describe, expect, it } from 'vitest'
import { detectPaneZone } from './dragColumns'
import { arrange, collectLeaves, resolvePane, useLayout, type Group } from './layout'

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

describe('pane splitting & backward compatibility', () => {
  beforeEach(() => {
    useLayout.setState({ columns: [], groups: {}, seen: {} })
  })

  it('resolves legacy localStorage groups without a pane field into a single leaf', () => {
    const legacy: Group = {
      tabs: [thread('t1'), thread('t2'), thread('t3')],
      active: 't2',
      detached: ['t3'],
    }
    const pane = resolvePane(legacy)
    expect(pane).toEqual({
      type: 'leaf',
      id: 'pane-main',
      tabs: ['t1', 't2'],
      active: 't2',
    })
  })

  it('splits a single-column attached pane vertically (bottom and top) and horizontally (left and right)', () => {
    const store = useLayout.getState()
    store.openTab('p1', thread('t1'))
    store.openTab('p1', thread('t2'))

    const initialLeaf = resolvePane(useLayout.getState().groups.p1)!
    expect(initialLeaf.type).toBe('leaf')

    // 아래쪽 분할: t1(위) + t2(아래)
    useLayout.getState().splitPane('p1', 't2', initialLeaf.id, 'bottom')
    let pane = resolvePane(useLayout.getState().groups.p1)!
    expect(pane.type).toBe('split')
    if (pane.type === 'split') {
      expect(pane.direction).toBe('vertical')
      expect(pane.children).toHaveLength(2)
      expect(collectLeaves(pane).map((leaf) => leaf.tabs)).toEqual([['t1'], ['t2']])
    }

    // 세 번째 탭 추가 후 위쪽 분할: 같은 vertical split에 끼워 넣는다
    useLayout.getState().openTab('p1', thread('t3'))
    const topLeaf = collectLeaves(resolvePane(useLayout.getState().groups.p1))[0]
    useLayout.getState().splitPane('p1', 't3', topLeaf.id, 'top')
    pane = resolvePane(useLayout.getState().groups.p1)!
    expect(pane.type).toBe('split')
    if (pane.type === 'split') {
      expect(pane.direction).toBe('vertical')
      expect(pane.children).toHaveLength(3)
      expect(collectLeaves(pane).map((leaf) => leaf.tabs)).toEqual([['t3'], ['t1'], ['t2']])
    }

    // 좌우 분할: t2를 t1의 오른쪽으로 이동
    const leaves = collectLeaves(pane)
    useLayout.getState().splitPane('p1', 't2', leaves[1].id, 'right')
    pane = resolvePane(useLayout.getState().groups.p1)!
    expect(pane.type).toBe('split')
    if (pane.type === 'split') {
      expect(pane.direction).toBe('vertical')
      expect(pane.children).toHaveLength(2)
      const second = pane.children[1]
      expect(second.type).toBe('split')
      if (second.type === 'split') {
        expect(second.direction).toBe('horizontal')
        expect(collectLeaves(second).map((leaf) => leaf.tabs)).toEqual([['t1'], ['t2']])
      }
    }
  })

  it('merges tabs on center drop and collapses empty splits automatically', () => {
    const store = useLayout.getState()
    store.openTab('p1', thread('t1'))
    store.openTab('p1', thread('t2'))
    const mainId = resolvePane(useLayout.getState().groups.p1)!.id
    useLayout.getState().splitPane('p1', 't2', mainId, 'bottom')

    const [topLeaf, bottomLeaf] = collectLeaves(resolvePane(useLayout.getState().groups.p1))
    expect(bottomLeaf.tabs).toEqual(['t2'])

    // 중앙 드롭으로 t2를 위쪽 팬에 합치면 분할이 자동으로 합쳐진다.
    useLayout.getState().splitPane('p1', 't2', topLeaf.id, 'center')
    const merged = resolvePane(useLayout.getState().groups.p1)!
    expect(merged.type).toBe('leaf')
    if (merged.type === 'leaf') {
      expect(merged.tabs).toEqual(['t1', 't2'])
      expect(merged.active).toBe('t2')
    }
  })

  it('auto-collapses split when all tabs in a split leaf are closed or detached', () => {
    const store = useLayout.getState()
    store.openTab('p1', thread('t1'))
    store.openTab('p1', thread('t2'))
    const mainId = resolvePane(useLayout.getState().groups.p1)!.id
    useLayout.getState().splitPane('p1', 't2', mainId, 'bottom')
    expect(resolvePane(useLayout.getState().groups.p1)?.type).toBe('split')

    // 분할된 아래쪽 탭을 닫으면 자동으로 단일 팬으로 복귀
    useLayout.getState().closeTabs('p1', 't2')
    const afterClose = resolvePane(useLayout.getState().groups.p1)!
    expect(afterClose.type).toBe('leaf')
    if (afterClose.type === 'leaf') {
      expect(afterClose.tabs).toEqual(['t1'])
    }

    // 다시 분할한 뒤 꺼내기(detach)해도 자동으로 합쳐진다
    useLayout.getState().openTab('p1', thread('t3'))
    useLayout.getState().splitPane('p1', 't3', afterClose.id, 'right')
    expect(resolvePane(useLayout.getState().groups.p1)?.type).toBe('split')

    useLayout.getState().detach('p1', 't3')
    const afterDetach = resolvePane(useLayout.getState().groups.p1)!
    expect(afterDetach.type).toBe('leaf')
    expect(useLayout.getState().groups.p1.detached).toEqual(['t3'])

    // 꺼낸 탭을 다시 붙은 패널의 아래쪽으로 끌어 분할하면 detached에서 제거되고 분할된다
    useLayout.getState().splitPane('p1', 't3', afterDetach.id, 'bottom')
    expect(useLayout.getState().groups.p1.detached).toEqual([])
    expect(resolvePane(useLayout.getState().groups.p1)?.type).toBe('split')
    expect(useLayout.getState().columns.some((col) => col.tab === 't3')).toBe(false)
  })

  it('does not split a single-tab leaf with itself', () => {
    useLayout.getState().openTab('p1', thread('t1'))
    const leaf = resolvePane(useLayout.getState().groups.p1)!
    useLayout.getState().splitPane('p1', 't1', leaf.id, 'bottom')
    expect(resolvePane(useLayout.getState().groups.p1)?.type).toBe('leaf')
  })

  it('updates and clamps split sizes via resizeSplit', () => {
    const store = useLayout.getState()
    store.openTab('p1', thread('t1'))
    store.openTab('p1', thread('t2'))
    const mainId = resolvePane(useLayout.getState().groups.p1)!.id
    useLayout.getState().splitPane('p1', 't2', mainId, 'bottom')

    const split = resolvePane(useLayout.getState().groups.p1)!
    expect(split.type).toBe('split')
    if (split.type === 'split') {
      useLayout.getState().resizeSplit('p1', split.id, [1.4, 0.01])
      const updated = resolvePane(useLayout.getState().groups.p1)!
      expect(updated.type).toBe('split')
      if (updated.type === 'split') {
        expect(updated.sizes[0]).toBeCloseTo(1.4)
        expect(updated.sizes[1]).toBeGreaterThanOrEqual(0.1)
      }
    }
  })
})

describe('detectPaneZone', () => {
  const rect = { left: 0, top: 0, width: 400, height: 600 }

  it('detects top, bottom, left, right, and center zones', () => {
    expect(detectPaneZone(rect, 200, 40, true)).toBe('top')
    expect(detectPaneZone(rect, 200, 560, true)).toBe('bottom')
    expect(detectPaneZone(rect, 40, 300, true)).toBe('left')
    expect(detectPaneZone(rect, 360, 300, true)).toBe('right')
    expect(detectPaneZone(rect, 200, 300, true)).toBe('center')
  })

  it('returns null in the center when center merge is disallowed', () => {
    expect(detectPaneZone(rect, 200, 300, false)).toBeNull()
    expect(detectPaneZone(rect, 200, 560, false)).toBe('bottom')
  })
})
