import { create } from 'zustand'
import { persist } from 'zustand/middleware'
import type { WorkspaceTab } from '../../shared/types/WorkspaceTab'

/** 칸에 띄울 수 있는 것: 에이전트·사용자가 연 패널 탭과 스레드 대화. */
export type PaneTab =
  | WorkspaceTab
  | { id: string; title: string; kind: { type: 'thread'; session: string } }
  | { id: string; title: string; kind: { type: 'context'; session?: string } }

/** 분할 방향: vertical은 위아래, horizontal은 좌우. */
export type SplitDirection = 'vertical' | 'horizontal'

/** 패널 위에 탭을 끌어 놓을 위치. */
export type DropZone = 'top' | 'bottom' | 'left' | 'right' | 'center'

/** 분할 트리의 잎(실제 탭 목록과 활성 탭을 표시하는 영역). */
export interface PaneLeaf {
  type: 'leaf'
  id: string
  tabs: string[]
  active: string | null
}

/** 분할 트리의 분기(자식 영역을 위아래 또는 좌우로 나눠 배치). */
export interface PaneSplit {
  type: 'split'
  id: string
  direction: SplitDirection
  /** 각 자식 영역의 비율(flex-grow). */
  sizes: number[]
  children: PaneNode[]
}

export type PaneNode = PaneLeaf | PaneSplit

/** 프로젝트 하나의 탭들. `detached`인 탭은 따로 꺼낸 칸으로, 나머지는 프로젝트 대화 옆에 붙어 보인다. */
export interface Group {
  tabs: PaneTab[]
  /** 붙어 있는 탭 중 보이는 것(단일 팬·모바일·하위 호환용). */
  active: string | null
  detached: string[]
  /** 프로젝트 옆에 붙은 탭 칸의 분할 트리. 없으면 붙은 탭 전체를 단일 영역으로 본다. */
  pane?: PaneNode | null
}

/**
 * 화면의 칸. `tab`이 없으면 프로젝트 대화(와 붙은 탭), 있으면 따로 꺼낸 탭이다.
 * `under`가 있으면 그 칸 아래에 위아래로 나눠 붙는다(폭을 따로 차지하지 않는다).
 * 값은 칸 키, 또는 프로젝트에 붙은 탭 칸이면 `프로젝트#pane`이다.
 */
export interface Column {
  project: string
  tab?: string
  under?: string
}

interface LayoutState {
  /** 열린 칸(보이는 순서). 앞에 다 못 띄우면 오래 안 본 칸부터 뒤 칸으로 간다. */
  columns: Column[]
  groups: Record<string, Group>
  /** 칸마다 마지막으로 본 시각. */
  seen: Record<string, number>
  openProject: (project: string) => void
  openTab: (project: string, tab: PaneTab, leafId?: string) => void
  selectTab: (project: string, tab: string, leafId?: string) => void
  /** `tab`이 `null`이면 스레드를 뺀 패널 탭을 모두 닫는다(에이전트가 모두 닫을 때). */
  closeTabs: (project: string, tab: string | null) => void
  detach: (project: string, tab: string) => void
  attach: (project: string, tab: string, leafId?: string) => void
  /** 같은 프로젝트의 탭(붙은 탭 또는 꺼낸 탭)을 대상 분할 영역의 상/하/좌/우로 분할하거나 중앙에 합친다. */
  splitPane: (project: string, tab: string, targetLeafId: string, zone: DropZone) => void
  /** 분할 컨테이너의 자식 비율을 조정한다. */
  resizeSplit: (project: string, splitId: string, sizes: number[]) => void
  closeColumn: (column: Column) => void
  /** 칸을 `target` 칸의 앞이나 뒤로 옮긴다. */
  place: (column: Column, target: Column, side: 'before' | 'after') => void
  /** 꺼낸 탭 칸을 `host` 칸 아래에 붙인다(위아래로 나누기). */
  stack: (column: Column, host: string) => void
  focus: (column: Column) => void
}

export function columnKey(column: Column): string {
  return column.tab ? `${column.project}/${column.tab}` : column.project
}

const EMPTY_GROUP: Group = { tabs: [], active: null, detached: [] }
const DEFAULT_LEAF_ID = 'pane-main'
const MIN_SPLIT_SIZE = 0.1

export function groupOf(groups: Record<string, Group>, project: string): Group {
  return groups[project] ?? EMPTY_GROUP
}

/** 프로젝트 대화 옆에 붙어 있는 탭. */
export function attachedTabs(group: Group): PaneTab[] {
  return group.tabs.filter((tab) => !group.detached.includes(tab.id))
}

/** 프로젝트에 붙은 탭 칸을 가리키는 `under` 값. */
export function paneHost(project: string): string {
  return `${project}#pane`
}

/** 분할 트리에서 모든 잎 노드를 순서대로 모은다. */
export function collectLeaves(node: PaneNode | null | undefined): PaneLeaf[] {
  if (!node) return []
  if (node.type === 'leaf') return [node]
  return node.children.flatMap(collectLeaves)
}

/** 분할 트리에서 사용 중인 모든 노드 ID를 모은다. */
function collectIds(node: PaneNode | null | undefined, out = new Set<string>()): Set<string> {
  if (!node) return out
  out.add(node.id)
  if (node.type === 'split') {
    for (const child of node.children) collectIds(child, out)
  }
  return out
}

function nextNodeId(node: PaneNode | null | undefined, prefix: 'pane' | 'split'): string {
  const used = collectIds(node)
  let n = 1
  while (used.has(`${prefix}-${n}`)) n++
  return `${prefix}-${n}`
}

/** 분할 트리에서 특정 탭이 들어 있는 잎을 찾는다. */
export function findLeafWithTab(node: PaneNode | null | undefined, tabId: string): PaneLeaf | null {
  if (!node) return null
  if (node.type === 'leaf') return node.tabs.includes(tabId) ? node : null
  for (const child of node.children) {
    const found = findLeafWithTab(child, tabId)
    if (found) return found
  }
  return null
}

/** 분할 트리에서 ID로 잎을 찾는다. */
export function findLeafById(node: PaneNode | null | undefined, leafId: string): PaneLeaf | null {
  if (!node) return null
  if (node.type === 'leaf') return node.id === leafId ? node : null
  for (const child of node.children) {
    const found = findLeafById(child, leafId)
    if (found) return found
  }
  return null
}

/** 빈 잎을 제거하고 자식이 하나뿐인 분할 노드를 자동으로 합친다. */
export function prunePane(node: PaneNode | null | undefined): PaneNode | null {
  if (!node) return null
  if (node.type === 'leaf') {
    if (node.tabs.length === 0) return null
    const active = node.active && node.tabs.includes(node.active) ? node.active : node.tabs[node.tabs.length - 1]
    return { ...node, active }
  }
  const nextChildren: PaneNode[] = []
  const nextSizes: number[] = []
  for (let i = 0; i < node.children.length; i++) {
    const pruned = prunePane(node.children[i])
    if (pruned) {
      nextChildren.push(pruned)
      nextSizes.push(node.sizes[i] ?? 1)
    }
  }
  if (nextChildren.length === 0) return null
  if (nextChildren.length === 1) return nextChildren[0]
  return { ...node, children: nextChildren, sizes: nextSizes }
}

function mapLeaves(node: PaneNode, fn: (leaf: PaneLeaf) => PaneLeaf): PaneNode {
  if (node.type === 'leaf') return fn(node)
  return { ...node, children: node.children.map((child) => mapLeaves(child, fn)) }
}

/**
 * 그룹의 `attachedTabs`와 `pane`을 일관된 트리로 정규화한다.
 * 기존 localStorage(pane 없음)도 하위 호환되어 단일 잎으로 변환된다.
 */
export function resolvePane(group: Group): PaneNode | null {
  const attached = attachedTabs(group)
  if (attached.length === 0) return null
  const attachedIds = attached.map((tab) => tab.id)
  const validSet = new Set(attachedIds)
  const fallbackActive = group.active && validSet.has(group.active) ? group.active : attachedIds[attachedIds.length - 1]

  if (!group.pane) {
    return { type: 'leaf', id: DEFAULT_LEAF_ID, tabs: attachedIds, active: fallbackActive }
  }

  // 트리에 있는 탭 중 유효한 것만 중복 없이 유지
  const seen = new Set<string>()
  const filtered = mapLeaves(group.pane, (leaf) => {
    const tabs = leaf.tabs.filter((id) => {
      if (!validSet.has(id) || seen.has(id)) return false
      seen.add(id)
      return true
    })
    const active = leaf.active && tabs.includes(leaf.active) ? leaf.active : (tabs[tabs.length - 1] ?? null)
    return { ...leaf, tabs, active }
  })

  const pruned = prunePane(filtered)
  const missing = attachedIds.filter((id) => !seen.has(id))

  if (!pruned) {
    return { type: 'leaf', id: DEFAULT_LEAF_ID, tabs: attachedIds, active: fallbackActive }
  }
  if (missing.length === 0) return pruned

  // 트리에 빠진 붙은 탭은 활성 잎(또는 첫 번째 잎)에 추가
  const targetLeaf = (group.active ? findLeafWithTab(pruned, group.active) : null) ?? collectLeaves(pruned)[0]
  return mapLeaves(pruned, (leaf) => {
    if (leaf.id !== targetLeaf.id) return leaf
    const tabs = [...leaf.tabs, ...missing]
    const active = group.active && tabs.includes(group.active) ? group.active : leaf.active ?? tabs[tabs.length - 1]
    return { ...leaf, tabs, active }
  })
}

function insertTabIntoPane(
  pane: PaneNode | null,
  tabId: string,
  preferredLeafId?: string,
  fallbackActive?: string | null,
): PaneNode {
  if (!pane) {
    return { type: 'leaf', id: DEFAULT_LEAF_ID, tabs: [tabId], active: tabId }
  }
  const existing = findLeafWithTab(pane, tabId)
  if (existing) {
    return mapLeaves(pane, (leaf) => (leaf.id === existing.id ? { ...leaf, active: tabId } : leaf))
  }
  const target =
    (preferredLeafId ? findLeafById(pane, preferredLeafId) : null) ??
    (fallbackActive ? findLeafWithTab(pane, fallbackActive) : null) ??
    collectLeaves(pane)[0]
  if (!target) {
    return { type: 'leaf', id: DEFAULT_LEAF_ID, tabs: [tabId], active: tabId }
  }
  return mapLeaves(pane, (leaf) =>
    leaf.id === target.id ? { ...leaf, tabs: [...leaf.tabs, tabId], active: tabId } : leaf,
  )
}

function removeTabFromPane(pane: PaneNode | null, tabId: string): PaneNode | null {
  if (!pane) return null
  const updated = mapLeaves(pane, (leaf) => {
    if (!leaf.tabs.includes(tabId)) return leaf
    const tabs = leaf.tabs.filter((id) => id !== tabId)
    const active = leaf.active === tabId ? (tabs[tabs.length - 1] ?? null) : leaf.active
    return { ...leaf, tabs, active }
  })
  return prunePane(updated)
}

function splitTargetLeaf(
  node: PaneNode,
  targetLeafId: string,
  newLeaf: PaneLeaf,
  direction: SplitDirection,
  before: boolean,
  newSplitId: string,
): PaneNode {
  if (node.type === 'leaf') {
    if (node.id !== targetLeafId) return node
    return {
      type: 'split',
      id: newSplitId,
      direction,
      sizes: [1, 1],
      children: before ? [newLeaf, node] : [node, newLeaf],
    }
  }

  // 부모 분할과 같은 방향이면 같은 레벨에 자식으로 끼워 넣어 3단 이상 분할도 균등하게 만든다.
  const directIndex = node.children.findIndex((child) => child.type === 'leaf' && child.id === targetLeafId)
  if (directIndex !== -1 && node.direction === direction) {
    const children = [...node.children]
    const sizes = node.sizes.length === node.children.length ? [...node.sizes] : node.children.map(() => 1)
    const baseSize = sizes[directIndex] ?? 1
    const half = baseSize / 2
    sizes[directIndex] = half
    const insertAt = before ? directIndex : directIndex + 1
    children.splice(insertAt, 0, newLeaf)
    sizes.splice(insertAt, 0, half)
    return { ...node, children, sizes }
  }

  return {
    ...node,
    children: node.children.map((child) => splitTargetLeaf(child, targetLeafId, newLeaf, direction, before, newSplitId)),
  }
}

function updateSplitSizes(node: PaneNode, splitId: string, sizes: number[]): PaneNode {
  if (node.type === 'leaf') return node
  if (node.id === splitId && sizes.length === node.children.length) {
    const safe = sizes.map((value) => (Number.isFinite(value) && value > MIN_SPLIT_SIZE ? value : MIN_SPLIT_SIZE))
    return { ...node, sizes: safe }
  }
  return { ...node, children: node.children.map((child) => updateSplitSizes(child, splitId, sizes)) }
}

/** `under` 값이 가리키는 칸이 지금 있는지. */
function hostExists(host: string, columns: Column[], groups: Record<string, Group>): boolean {
  if (host.endsWith('#pane')) {
    const project = host.slice(0, -'#pane'.length)
    return columns.some((item) => item.project === project && !item.tab) && attachedTabs(groupOf(groups, project)).length > 0
  }
  return columns.some((item) => columnKey(item) === host && item.under !== host)
}

/** 다른 칸 아래에 붙어 보이는 칸인지. 붙을 칸이 없어졌으면 보통 칸으로 돌아간다. */
export function isStacked(column: Column, columns: Column[], groups: Record<string, Group>): boolean {
  return column.tab !== undefined && column.under !== undefined && hostExists(column.under, columns, groups)
}

/** 위아래로 붙은 칸을 따라 올라가 맨 위 칸(폭을 차지하는 칸)을 찾는다. */
export function rootOf(column: Column, columns: Column[], groups: Record<string, Group>): Column {
  let current = column
  for (let depth = 0; depth < 8 && isStacked(current, columns, groups); depth++) {
    const host = current.under ?? ''
    const next = host.endsWith('#pane')
      ? columns.find((item) => item.project === host.slice(0, -'#pane'.length) && !item.tab)
      : columns.find((item) => columnKey(item) === host)
    if (!next) break
    current = next
  }
  return current
}

/** 칸이 차지하는 폭(칸 수). 프로젝트 대화에 탭이 붙어 있으면 두 칸이다. */
export function columnWidth(column: Column, groups: Record<string, Group>): number {
  if (column.tab) return 1
  return attachedTabs(groupOf(groups, column.project)).length > 0 ? 2 : 1
}

/**
 * 앞에 띄울 칸과 뒤 칸. 최근에 본 칸부터 `capacity` 칸이 찰 때까지 앞에 두고(가장 최근 칸은 늘 앞),
 * 앞 칸은 원래 순서대로, 뒤 칸은 최근에 본 순서대로 돌려준다.
 */
export function arrange(
  columns: Column[],
  groups: Record<string, Group>,
  seen: Record<string, number>,
  capacity: number,
): { front: Column[]; back: Column[] } {
  // 위아래로 붙은 칸은 맨 위 칸과 함께 앞이나 뒤로 간다. 맨 위 칸의 최근 시각은 붙은 칸까지 친다.
  const top = columns.filter((column) => !isStacked(column, columns, groups))
  const last = new Map<string, number>()
  for (const column of columns) {
    const key = columnKey(rootOf(column, columns, groups))
    last.set(key, Math.max(last.get(key) ?? 0, seen[columnKey(column)] ?? 0))
  }
  const recent = [...top].sort((a, b) => (last.get(columnKey(b)) ?? 0) - (last.get(columnKey(a)) ?? 0))
  const front = new Set<string>()
  let used = 0
  for (const column of recent) {
    const width = columnWidth(column, groups)
    if (front.size > 0 && used + width > capacity) continue
    front.add(columnKey(column))
    used += width
  }
  return {
    front: top.filter((column) => front.has(columnKey(column))),
    back: recent.filter((column) => !front.has(columnKey(column))),
  }
}

/** `host` 아래에 붙어 있던 칸을 보통 칸으로 돌린다. */
function unstack(columns: Column[], host: string): Column[] {
  return columns.map((item) => (item.under === host ? { project: item.project, tab: item.tab } : item))
}

function sameColumn(a: Column, b: Column): boolean {
  return columnKey(a) === columnKey(b)
}

function withColumn(columns: Column[], column: Column): Column[] {
  return columns.some((item) => sameColumn(item, column)) ? columns : [...columns, column]
}

function touch(seen: Record<string, number>, column: Column): Record<string, number> {
  return { ...seen, [columnKey(column)]: Date.now() }
}

export const useLayout = create<LayoutState>()(
  persist(
    (set) => ({
      columns: [],
      groups: {},
      seen: {},
      openProject: (project) =>
        set((state) => {
          const column = { project }
          return { columns: withColumn(state.columns, column), seen: touch(state.seen, column) }
        }),
      openTab: (project, tab, leafId) =>
        set((state) => {
          const group = groupOf(state.groups, project)
          const exists = group.tabs.some((item) => item.id === tab.id)
          const tabs = exists ? group.tabs.map((item) => (item.id === tab.id ? tab : item)) : [...group.tabs, tab]
          const detached = group.detached.includes(tab.id)
          const column = detached ? { project, tab: tab.id } : { project }
          const currentPane = resolvePane(group)
          const pane = detached ? currentPane : insertTabIntoPane(currentPane, tab.id, leafId, group.active)
          return {
            groups: {
              ...state.groups,
              [project]: { ...group, tabs, active: detached ? group.active : tab.id, pane },
            },
            columns: withColumn(state.columns, column),
            seen: touch(state.seen, column),
          }
        }),
      selectTab: (project, tab, leafId) =>
        set((state) => {
          const group = groupOf(state.groups, project)
          const currentPane = resolvePane(group)
          const pane = currentPane
            ? mapLeaves(currentPane, (leaf) => {
                if (leafId ? leaf.id === leafId && leaf.tabs.includes(tab) : leaf.tabs.includes(tab)) {
                  return { ...leaf, active: tab }
                }
                return leaf
              })
            : null
          return { groups: { ...state.groups, [project]: { ...group, active: tab, pane } } }
        }),
      closeTabs: (project, tab) =>
        set((state) => {
          const group = groupOf(state.groups, project)
          const closing = (item: PaneTab) => (tab === null ? item.kind.type !== 'thread' : item.id === tab)
          const closedIds = group.tabs.filter(closing).map((item) => item.id)
          const tabs = group.tabs.filter((item) => !closing(item))
          const ids = new Set(tabs.map((item) => item.id))
          const detached = group.detached.filter((id) => ids.has(id))
          const attached = tabs.filter((item) => !detached.includes(item.id))
          const active =
            group.active && ids.has(group.active) && !detached.includes(group.active)
              ? group.active
              : (attached.at(-1)?.id ?? null)
          const nextGroup: Group = { tabs, active, detached, pane: group.pane }
          const pane = resolvePane(nextGroup)
          let columns = state.columns.filter((column) => column.project !== project || !column.tab || ids.has(column.tab))
          for (const closedId of closedIds) {
            columns = unstack(columns, `${project}/${closedId}`)
          }
          if (attached.length === 0) {
            columns = unstack(columns, paneHost(project))
          }
          return {
            groups: { ...state.groups, [project]: { tabs, active, detached, pane } },
            columns,
          }
        }),
      detach: (project, tab) =>
        set((state) => {
          const group = groupOf(state.groups, project)
          if (group.detached.includes(tab)) return {}
          const detached = [...group.detached, tab]
          const attached = group.tabs.filter((item) => !detached.includes(item.id))
          const pane = removeTabFromPane(resolvePane(group), tab)
          const column = { project, tab }
          // 꺼낸 칸은 프로젝트 칸 바로 오른쪽에 둔다.
          const at = state.columns.findIndex((item) => item.project === project && !item.tab)
          const columns = [...state.columns]
          columns.splice(at === -1 ? columns.length : at + 1, 0, column)
          return {
            groups: {
              ...state.groups,
              [project]: {
                ...group,
                detached,
                active: group.active === tab ? (attached.at(-1)?.id ?? null) : group.active,
                pane,
              },
            },
            columns: attached.length === 0 ? unstack(columns, paneHost(project)) : columns,
            seen: touch(state.seen, column),
          }
        }),
      attach: (project, tab, leafId) =>
        set((state) => {
          const group = groupOf(state.groups, project)
          const column = { project }
          const detachedKey = `${project}/${tab}`
          const columns = unstack(
            state.columns.filter((item) => !(item.project === project && item.tab === tab)),
            detachedKey,
          )
          const pane = insertTabIntoPane(resolvePane(group), tab, leafId, group.active)
          return {
            groups: {
              ...state.groups,
              [project]: {
                ...group,
                detached: group.detached.filter((id) => id !== tab),
                active: tab,
                pane,
              },
            },
            columns: withColumn(columns, column),
            seen: touch(state.seen, column),
          }
        }),
      splitPane: (project, tab, targetLeafId, zone) =>
        set((state) => {
          const group = groupOf(state.groups, project)
          if (!group.tabs.some((item) => item.id === tab)) return {}
          const currentPane = resolvePane(group)
          if (!currentPane) return {}
          const targetLeaf = findLeafById(currentPane, targetLeafId)
          if (!targetLeaf) return {}

          const wasDetached = group.detached.includes(tab)
          const sourceLeaf = wasDetached ? null : findLeafWithTab(currentPane, tab)

          // 같은 잎에서 탭이 하나뿐이면 자기 자신과 분할할 수 없다.
          if (sourceLeaf?.id === targetLeafId) {
            if (zone === 'center') {
              const pane = mapLeaves(currentPane, (leaf) => (leaf.id === targetLeafId ? { ...leaf, active: tab } : leaf))
              return { groups: { ...state.groups, [project]: { ...group, active: tab, pane } } }
            }
            if (targetLeaf.tabs.length <= 1) return {}
          }

          // 먼저 원래 잎에서 탭을 뺀다(아직 prune하지 않아 targetLeaf가 유지된다).
          const withoutTab = mapLeaves(currentPane, (leaf) => {
            if (!leaf.tabs.includes(tab)) return leaf
            const tabs = leaf.tabs.filter((id) => id !== tab)
            const active = leaf.active === tab ? (tabs[tabs.length - 1] ?? null) : leaf.active
            return { ...leaf, tabs, active }
          })

          let updated: PaneNode
          if (zone === 'center') {
            updated = mapLeaves(withoutTab, (leaf) => {
              if (leaf.id !== targetLeafId) return leaf
              const tabs = leaf.tabs.includes(tab) ? leaf.tabs : [...leaf.tabs, tab]
              return { ...leaf, tabs, active: tab }
            })
          } else {
            const direction: SplitDirection = zone === 'top' || zone === 'bottom' ? 'vertical' : 'horizontal'
            const before = zone === 'top' || zone === 'left'
            const newLeaf: PaneLeaf = { type: 'leaf', id: nextNodeId(currentPane, 'pane'), tabs: [tab], active: tab }
            const newSplitId = nextNodeId(currentPane, 'split')
            updated = splitTargetLeaf(withoutTab, targetLeafId, newLeaf, direction, before, newSplitId)
          }

          const pane = prunePane(updated)
          const detached = wasDetached ? group.detached.filter((id) => id !== tab) : group.detached
          const projectCol = { project }
          let columns = state.columns
          if (wasDetached) {
            const detachedKey = `${project}/${tab}`
            columns = unstack(
              columns.filter((item) => !(item.project === project && item.tab === tab)),
              detachedKey,
            )
          }
          columns = withColumn(columns, projectCol)

          return {
            groups: {
              ...state.groups,
              [project]: { ...group, detached, active: tab, pane },
            },
            columns,
            seen: touch(state.seen, projectCol),
          }
        }),
      resizeSplit: (project, splitId, sizes) =>
        set((state) => {
          const group = groupOf(state.groups, project)
          const currentPane = resolvePane(group)
          if (!currentPane) return {}
          const pane = updateSplitSizes(currentPane, splitId, sizes)
          return { groups: { ...state.groups, [project]: { ...group, pane } } }
        }),
      closeColumn: (column) =>
        set((state) => {
          const columns = state.columns.filter((item) => !sameColumn(item, column))
          const group = groupOf(state.groups, column.project)
          if (column.tab) {
            const tabs = group.tabs.filter((item) => item.id !== column.tab)
            const detached = group.detached.filter((id) => id !== column.tab)
            return {
              columns: unstack(columns, columnKey(column)),
              groups: { ...state.groups, [column.project]: { ...group, tabs, detached } },
            }
          }
          // 프로젝트 칸을 닫으면 붙어 있던 탭도 닫는다. 꺼낸 칸은 남는다.
          const tabs = group.tabs.filter((item) => group.detached.includes(item.id))
          return {
            columns: unstack(unstack(columns, column.project), paneHost(column.project)),
            groups: { ...state.groups, [column.project]: { ...group, tabs, active: null, pane: null } },
          }
        }),
      place: (column, target, side) =>
        set((state) => {
          // 위아래로 붙은 칸 옆에 놓으면 그 칸의 맨 위 칸 옆에 놓는다.
          target = rootOf(target, state.columns, state.groups)
          if (sameColumn(column, target)) return {}
          column = { project: column.project, ...(column.tab ? { tab: column.tab } : {}) }
          const columns = state.columns.filter((item) => !sameColumn(item, column))
          const at = columns.findIndex((item) => sameColumn(item, target))
          if (at === -1) return {}
          columns.splice(side === 'before' ? at : at + 1, 0, column)
          return { columns, seen: touch(state.seen, column) }
        }),
      stack: (column, host) =>
        set((state) => {
          if (!column.tab || columnKey(column) === host) return {}
          const key = columnKey(column)
          // 자기 아래에 붙은 칸 밑으로는 붙이지 않는다(돌고 도는 연결이 생긴다).
          let walk = state.columns.find((item) => columnKey(item) === host)
          for (let depth = 0; walk?.under && depth < 8; depth++) {
            if (walk.under === key) return {}
            walk = state.columns.find((item) => columnKey(item) === walk?.under)
          }
          const moved = { project: column.project, tab: column.tab, under: host }
          const exists = state.columns.some((item) => columnKey(item) === key)
          const columns = exists ? state.columns.map((item) => (columnKey(item) === key ? moved : item)) : [...state.columns, moved]
          return { columns, seen: touch(state.seen, moved) }
        }),
      focus: (column) => set((state) => ({ seen: touch(state.seen, column) })),
    }),
    {
      name: 'peter.layout',
      version: 1,
      partialize: (state) => ({ columns: state.columns, groups: state.groups, seen: state.seen }),
    },
  ),
)

/** 지금 가장 최근에 본 칸의 프로젝트(기기 탭을 열 곳). */
export function focusedProject(state: Pick<LayoutState, 'columns' | 'seen'>): string | null {
  let best: Column | null = null
  for (const column of state.columns) {
    if (!best || (state.seen[columnKey(column)] ?? 0) > (state.seen[columnKey(best)] ?? 0)) best = column
  }
  return best?.project ?? null
}

/** 앞 칸의 번호(묶음은 `1·2`)를 프로젝트별로. 사이드바에서 어느 칸에 떠 있는지 보인다. */
export function columnNumbers(front: Column[], groups: Record<string, Group>): Map<string, string> {
  const numbers = new Map<string, string>()
  let next = 1
  for (const column of front) {
    const width = columnWidth(column, groups)
    const label = width > 1 ? `${next}·${next + 1}` : `${next}`
    next += width
    const previous = numbers.get(column.project)
    numbers.set(column.project, previous ? `${previous},${label}` : label)
  }
  return numbers
}

/** 탭 종류를 짧게. */
export function tabKindLabel(tab: PaneTab): string {
  switch (tab.kind.type) {
    case 'thread':
      return '스레드'
    case 'emulator':
      return '폰'
    case 'diff':
      return '변경'
    case 'artifact':
      return '문서'
    case 'browser':
      return '웹'
    case 'context':
      return '맥락'
  }
}
