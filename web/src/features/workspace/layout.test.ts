import { beforeEach, describe, expect, it } from 'vitest'
import { detectPaneZone } from './dragPane'
import { collectLeaves, migrateLayout, resolvePane, useLayout } from './layout'

const thread = (id: string) => ({ id, title: id, kind: { type: 'thread' as const, session: id } })

describe('project screen', () => {
  beforeEach(() => {
    useLayout.setState({ project: null, groups: {} })
  })

  it('shows one project at a time and keeps each project\'s tabs', () => {
    const store = useLayout.getState()
    store.openProject('a')
    store.openTab('a', thread('t1'))
    store.openProject('b')
    expect(useLayout.getState().project).toBe('b')
    expect(useLayout.getState().groups.a.tabs.map((tab) => tab.id)).toEqual(['t1'])
  })

  it('opens a tab without changing the project on screen', () => {
    const store = useLayout.getState()
    store.openProject('a')
    store.openTab('b', thread('t1'))
    expect(useLayout.getState().project).toBe('a')
  })

  it('forgets a deleted project and clears the screen if it was showing', () => {
    const store = useLayout.getState()
    store.openProject('a')
    store.openTab('a', thread('t1'))
    store.forgetProject('a')
    expect(useLayout.getState().project).toBeNull()
    expect(useLayout.getState().groups.a).toBeUndefined()
  })

  it('migrates the saved multi-column layout to the most recently seen project, keeping detached tabs attached', () => {
    const stored = {
      columns: [{ project: 'a' }, { project: 'b' }, { project: 'b', tab: 't3' }],
      seen: { a: 5, b: 9, 'b/t3': 1 },
      groups: { b: { tabs: [thread('t1'), thread('t3')], active: 't1', detached: ['t3'] } },
    }
    const state = migrateLayout(stored)
    expect(state.project).toBe('b')
    expect(state.groups.b).not.toHaveProperty('detached')
    const pane = resolvePane(state.groups.b)
    expect(pane).toMatchObject({ type: 'leaf', tabs: ['t1', 't3'] })
  })
})

describe('pane splitting', () => {
  beforeEach(() => {
    useLayout.setState({ project: null, groups: {} })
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

  it('auto-collapses split when all tabs in a split leaf are closed', () => {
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
