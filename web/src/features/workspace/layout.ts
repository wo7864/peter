import { create } from 'zustand'
import { persist } from 'zustand/middleware'
import type { WorkspaceTab } from '../../shared/types/WorkspaceTab'

/** 칸에 띄울 수 있는 것: 에이전트·사용자가 연 패널 탭과 스레드 대화. */
export type PaneTab = WorkspaceTab | { id: string; title: string; kind: { type: 'thread'; session: string } }

/** 프로젝트 하나의 탭들. `detached`인 탭은 따로 꺼낸 칸으로, 나머지는 프로젝트 대화 옆에 붙어 보인다. */
export interface Group {
  tabs: PaneTab[]
  /** 붙어 있는 탭 중 보이는 것. */
  active: string | null
  detached: string[]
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
  openTab: (project: string, tab: PaneTab) => void
  selectTab: (project: string, tab: string) => void
  /** `tab`이 `null`이면 스레드를 뺀 패널 탭을 모두 닫는다(에이전트가 모두 닫을 때). */
  closeTabs: (project: string, tab: string | null) => void
  detach: (project: string, tab: string) => void
  attach: (project: string, tab: string) => void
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
      openTab: (project, tab) =>
        set((state) => {
          const group = groupOf(state.groups, project)
          const exists = group.tabs.some((item) => item.id === tab.id)
          const tabs = exists ? group.tabs.map((item) => (item.id === tab.id ? tab : item)) : [...group.tabs, tab]
          const detached = group.detached.includes(tab.id)
          const column = detached ? { project, tab: tab.id } : { project }
          return {
            groups: { ...state.groups, [project]: { ...group, tabs, active: detached ? group.active : tab.id } },
            columns: withColumn(state.columns, column),
            seen: touch(state.seen, column),
          }
        }),
      selectTab: (project, tab) =>
        set((state) => {
          const group = groupOf(state.groups, project)
          return { groups: { ...state.groups, [project]: { ...group, active: tab } } }
        }),
      closeTabs: (project, tab) =>
        set((state) => {
          const group = groupOf(state.groups, project)
          const closing = (item: PaneTab) => (tab === null ? item.kind.type !== 'thread' : item.id === tab)
          const tabs = group.tabs.filter((item) => !closing(item))
          const ids = new Set(tabs.map((item) => item.id))
          const detached = group.detached.filter((id) => ids.has(id))
          const attached = tabs.filter((item) => !detached.includes(item.id))
          const active = group.active && ids.has(group.active) && !detached.includes(group.active) ? group.active : (attached.at(-1)?.id ?? null)
          return {
            groups: { ...state.groups, [project]: { tabs, active, detached } },
            columns: state.columns.filter((column) => column.project !== project || !column.tab || ids.has(column.tab)),
          }
        }),
      detach: (project, tab) =>
        set((state) => {
          const group = groupOf(state.groups, project)
          if (group.detached.includes(tab)) return {}
          const detached = [...group.detached, tab]
          const attached = group.tabs.filter((item) => !detached.includes(item.id))
          const column = { project, tab }
          // 꺼낸 칸은 프로젝트 칸 바로 오른쪽에 둔다.
          const at = state.columns.findIndex((item) => item.project === project && !item.tab)
          const columns = [...state.columns]
          columns.splice(at === -1 ? columns.length : at + 1, 0, column)
          return {
            groups: {
              ...state.groups,
              [project]: { ...group, detached, active: group.active === tab ? (attached.at(-1)?.id ?? null) : group.active },
            },
            columns,
            seen: touch(state.seen, column),
          }
        }),
      attach: (project, tab) =>
        set((state) => {
          const group = groupOf(state.groups, project)
          const column = { project }
          const columns = state.columns.filter((item) => !(item.project === project && item.tab === tab))
          return {
            groups: { ...state.groups, [project]: { ...group, detached: group.detached.filter((id) => id !== tab), active: tab } },
            columns: withColumn(columns, column),
            seen: touch(state.seen, column),
          }
        }),
      closeColumn: (column) =>
        set((state) => {
          const columns = state.columns.filter((item) => !sameColumn(item, column))
          const group = groupOf(state.groups, column.project)
          if (column.tab) {
            const tabs = group.tabs.filter((item) => item.id !== column.tab)
            const detached = group.detached.filter((id) => id !== column.tab)
            return { columns: unstack(columns, columnKey(column)), groups: { ...state.groups, [column.project]: { ...group, tabs, detached } } }
          }
          // 프로젝트 칸을 닫으면 붙어 있던 탭도 닫는다. 꺼낸 칸은 남는다.
          const tabs = group.tabs.filter((item) => group.detached.includes(item.id))
          return {
            columns: unstack(unstack(columns, column.project), paneHost(column.project)),
            groups: { ...state.groups, [column.project]: { ...group, tabs, active: null } },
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
  }
}
