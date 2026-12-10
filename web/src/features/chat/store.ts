import { createContext, createElement, useContext, useState, type ReactNode } from 'react'
import { createStore, useStore, type StoreApi } from 'zustand'
import type { SocketStatus } from '../../shared/api/socket'
import type { SessionEvent } from '../../shared/types/SessionEvent'
import { initialChatState, reduceChat, type ChatState } from './model'

export interface ChatStore extends ChatState {
  socket: SocketStatus
  /** 지난 기록을 다 받았는지. 그 전에는 대화를 가린다. */
  loaded: boolean
  /** 여러 이벤트를 한 번에 반영해 화면을 한 번만 다시 그린다. */
  applyAll: (events: SessionEvent[]) => void
  apply: (event: SessionEvent) => void
  setSocket: (status: SocketStatus) => void
}

export type ChatStoreApi = StoreApi<ChatStore>

/** 대화 하나의 상태. 화면에 대화가 여러 개 떠 있으므로 대화마다 따로 만든다. */
export function createChatStore(): ChatStoreApi {
  return createStore<ChatStore>((set) => ({
    ...initialChatState,
    socket: 'closed',
    loaded: false,
    applyAll: (events) => set((state) => ({ ...events.reduce<ChatStore>((next, event) => ({ ...next, ...reduceChat(next, event) }), state), loaded: true })),
    apply: (event) => set((state) => reduceChat(state, event)),
    setSocket: (socket) => set({ socket }),
  }))
}

/** 대화 밖(패널 탭 등)에서 읽으면 빈 대화로 보인다. */
const idle = createChatStore()
const ChatStoreContext = createContext<ChatStoreApi>(idle)

/** 아래 화면이 읽을 대화 상태를 만든다. `sessionId`가 바뀌면 새로 만든다. */
export function ChatStoreProvider({ sessionId, children }: { sessionId: string; children: ReactNode }) {
  const [entry, setEntry] = useState(() => ({ sessionId, store: createChatStore() }))
  const store = entry.sessionId === sessionId ? entry.store : null
  if (store === null) {
    const next = { sessionId, store: createChatStore() }
    setEntry(next)
    return createElement(ChatStoreContext.Provider, { value: next.store }, children)
  }
  return createElement(ChatStoreContext.Provider, { value: store }, children)
}

export function useChatStore<T>(selector: (state: ChatStore) => T): T {
  return useStore(useContext(ChatStoreContext), selector)
}

export function useChatStoreApi(): ChatStoreApi {
  return useContext(ChatStoreContext)
}
