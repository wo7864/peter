import { create } from 'zustand'
import type { SocketStatus } from '../../shared/api/events'
import type { SessionEvent } from '../../shared/types/SessionEvent'
import { initialChatState, reduceChat, type ChatState } from './model'

interface ChatStore extends ChatState {
  socket: SocketStatus
  apply: (event: SessionEvent) => void
  setSocket: (status: SocketStatus) => void
  reset: () => void
}

export const useChatStore = create<ChatStore>((set) => ({
  ...initialChatState,
  socket: 'closed',
  apply: (event) => set((state) => reduceChat(state, event)),
  setSocket: (socket) => set({ socket }),
  reset: () => set({ ...initialChatState, socket: 'closed' }),
}))
