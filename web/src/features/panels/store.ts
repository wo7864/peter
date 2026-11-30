import { create } from 'zustand'
import type { WorkspaceTab } from '../../shared/types/WorkspaceTab'
import { removeWorkspaceTab, upsertWorkspaceTab } from '../chat/model'

interface PanelStore {
  tabs: WorkspaceTab[]
  activeTabId: string | null
  openTab: (tab: WorkspaceTab) => void
  selectTab: (id: string) => void
  closeTab: (id: string) => void
  closeAllTabs: () => void
}

/**
 * 작업 공간 우측 패널 탭 상태.
 * `useChatStore`와 분리해 세션 전환·페이지 전환 시에도 사용자가 연 탭이 사라지지 않게 유지한다.
 */
export const usePanelStore = create<PanelStore>((set) => ({
  tabs: [],
  activeTabId: null,
  openTab: (tab) =>
    set((state) => ({
      tabs: upsertWorkspaceTab(state.tabs, tab),
      activeTabId: tab.id,
    })),
  selectTab: (id) => set({ activeTabId: id }),
  closeTab: (id) =>
    set((state) => removeWorkspaceTab(state.tabs, state.activeTabId, id)),
  closeAllTabs: () => set({ tabs: [], activeTabId: null }),
}))
