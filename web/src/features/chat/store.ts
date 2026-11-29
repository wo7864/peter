import { create } from 'zustand'
import type { SocketStatus } from '../../shared/api/events'
import type { SessionEvent } from '../../shared/types/SessionEvent'
import type { WorkspaceTab } from '../../shared/types/WorkspaceTab'
import {
  initialChatState,
  reduceChat,
  removeWorkspaceTab,
  upsertWorkspaceTab,
  type ChatState,
} from './model'

interface ChatStore extends ChatState {
  socket: SocketStatus
  apply: (event: SessionEvent) => void
  setSocket: (status: SocketStatus) => void
  reset: () => void
  openTab: (tab: WorkspaceTab) => void
  selectTab: (id: string) => void
  closeTab: (id: string) => void
  closeAllTabs: () => void
  updateBrowserUrl: (id: string, url: string) => void
}

export const useChatStore = create<ChatStore>((set) => ({
  ...initialChatState,
  socket: 'closed',
  apply: (event) => set((state) => reduceChat(state, event)),
  setSocket: (socket) => set({ socket }),
  reset: () => set({ ...initialChatState, socket: 'closed' }),
  openTab: (tab) =>
    set((state) => ({
      tabs: upsertWorkspaceTab(state.tabs, tab),
      activeTabId: tab.id,
    })),
  selectTab: (id) => set({ activeTabId: id }),
  closeTab: (id) =>
    set((state) => removeWorkspaceTab(state.tabs, state.activeTabId, id)),
  closeAllTabs: () => set({ tabs: [], activeTabId: null }),
  updateBrowserUrl: (id, url) =>
    set((state) => ({
      tabs: state.tabs.map((tab) =>
        tab.id === id && tab.kind.type === 'browser'
          ? { ...tab, title: browserLabel(url), kind: { type: 'browser', url } }
          : tab,
      ),
    })),
}))

export function browserLabel(url: string): string {
  try {
    return new URL(url).host || '브라우저'
  } catch {
    return '브라우저'
  }
}
