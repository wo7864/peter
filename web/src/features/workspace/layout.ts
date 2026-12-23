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

/** 프로젝트 하나의 탭들. 프로젝트 대화 옆에 붙어 보인다. */
export interface Group {
  tabs: PaneTab[]
  /** 보이는 탭(단일 팬·모바일용). */
  active: string | null
  /** 프로젝트 대화 옆 탭 칸의 분할 트리. 없으면 탭 전체를 단일 영역으로 본다. */
  pane?: PaneNode | null
}

interface LayoutState {
  /** 화면에 보이는 프로젝트. 한 번에 하나만 보인다. */
  project: string | null
  groups: Record<string, Group>
  /** 화면을 이 프로젝트로 바꾼다. */
  openProject: (project: string) => void
  /** 탭을 연다. 화면을 바꾸지는 않는다(다른 프로젝트의 에이전트가 연 탭이 지금 보는 화면을 가리지 않게). */
  openTab: (project: string, tab: PaneTab, leafId?: string) => void
  selectTab: (project: string, tab: string, leafId?: string) => void
  /** `tab`이 `null`이면 스레드를 뺀 패널 탭을 모두 닫는다(에이전트가 모두 닫을 때). */
  closeTabs: (project: string, tab: string | null) => void
  /** 탭을 대상 분할 영역의 상/하/좌/우로 분할하거나 중앙에 합친다. */
  splitPane: (project: string, tab: string, targetLeafId: string, zone: DropZone) => void
  /** 분할 컨테이너의 자식 비율을 조정한다. */
  resizeSplit: (project: string, splitId: string, sizes: number[]) => void
  /** 지워진 프로젝트의 화면 상태를 버린다. 보던 프로젝트면 화면을 비운다. */
  forgetProject: (project: string) => void
}

const EMPTY_GROUP: Group = { tabs: [], active: null }
const DEFAULT_LEAF_ID = 'pane-main'
const MIN_SPLIT_SIZE = 0.1

export function groupOf(groups: Record<string, Group>, project: string): Group {
  return groups[project] ?? EMPTY_GROUP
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
 * 그룹의 탭과 `pane`을 일관된 트리로 정규화한다.
 * 저장된 값에 트리가 없거나 탭이 빠져 있어도 단일 잎이나 활성 잎으로 채운다.
 */
export function resolvePane(group: Group): PaneNode | null {
  if (group.tabs.length === 0) return null
  const attachedIds = group.tabs.map((tab) => tab.id)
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

  // 트리에 빠진 탭은 활성 잎(또는 첫 번째 잎)에 추가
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

export const useLayout = create<LayoutState>()(
  persist(
    (set) => ({
      project: null,
      groups: {},
      openProject: (project) => set({ project }),
      openTab: (project, tab, leafId) =>
        set((state) => {
          const group = groupOf(state.groups, project)
          const exists = group.tabs.some((item) => item.id === tab.id)
          const tabs = exists ? group.tabs.map((item) => (item.id === tab.id ? tab : item)) : [...group.tabs, tab]
          const pane = insertTabIntoPane(resolvePane(group), tab.id, leafId, group.active)
          return { groups: { ...state.groups, [project]: { ...group, tabs, active: tab.id, pane } } }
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
          const tabs = group.tabs.filter((item) => (tab === null ? item.kind.type === 'thread' : item.id !== tab))
          const active = group.active && tabs.some((item) => item.id === group.active) ? group.active : (tabs.at(-1)?.id ?? null)
          const pane = resolvePane({ tabs, active, pane: group.pane })
          return { groups: { ...state.groups, [project]: { tabs, active, pane } } }
        }),
      splitPane: (project, tab, targetLeafId, zone) =>
        set((state) => {
          const group = groupOf(state.groups, project)
          if (!group.tabs.some((item) => item.id === tab)) return {}
          const currentPane = resolvePane(group)
          if (!currentPane) return {}
          const targetLeaf = findLeafById(currentPane, targetLeafId)
          if (!targetLeaf) return {}
          const sourceLeaf = findLeafWithTab(currentPane, tab)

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

          return { groups: { ...state.groups, [project]: { ...group, active: tab, pane: prunePane(updated) } } }
        }),
      resizeSplit: (project, splitId, sizes) =>
        set((state) => {
          const group = groupOf(state.groups, project)
          const currentPane = resolvePane(group)
          if (!currentPane) return {}
          const pane = updateSplitSizes(currentPane, splitId, sizes)
          return { groups: { ...state.groups, [project]: { ...group, pane } } }
        }),
      forgetProject: (project) =>
        set((state) => {
          const groups = { ...state.groups }
          delete groups[project]
          return { groups, project: state.project === project ? null : state.project }
        }),
    }),
    {
      name: 'peter.layout',
      version: 2,
      partialize: (state) => ({ project: state.project, groups: state.groups }),
      migrate: migrateLayout,
    },
  ),
)

/** 여러 칸을 나란히 두던 저장값(v1)을 한 프로젝트 화면으로 바꾼다: 가장 최근에 본 프로젝트를 보이고, 따로 꺼낸 탭은 붙은 탭이 된다. */
export function migrateLayout(stored: unknown): Pick<LayoutState, 'project' | 'groups'> {
  const old = (stored ?? {}) as {
    columns?: { project: string; tab?: string }[]
    seen?: Record<string, number>
    groups?: Record<string, Group & { detached?: string[] }>
  }
  const rank = (project: string) => old.seen?.[project] ?? 0
  const columns = old.columns ?? []
  const project = columns.reduce<string | null>((best, column) => (best === null || rank(column.project) > rank(best) ? column.project : best), null)
  const groups: Record<string, Group> = {}
  for (const [id, group] of Object.entries(old.groups ?? {})) {
    groups[id] = { tabs: group.tabs ?? [], active: group.active ?? null, pane: group.pane ?? null }
  }
  return { project, groups }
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
