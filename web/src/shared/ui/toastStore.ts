import { create } from 'zustand'

export interface ToastMessage {
  id: number
  text: string
  tone: 'info' | 'error'
  action?: ToastAction
}

/** 알림 안의 단추. 알림은 `ms` 동안 남는다. */
export interface ToastAction {
  label: string
  run: () => void
  ms: number
}

interface ToastStore {
  message: ToastMessage | null
  show: (text: string, tone?: ToastMessage['tone'], action?: ToastAction) => void
  clear: () => void
}

/** 지금 보이는 토스트 하나. */
export const useToastStore = create<ToastStore>((set) => ({
  message: null,
  show: (text, tone = 'info', action) => set({ message: { id: Date.now(), text, tone, action } }),
  clear: () => set({ message: null }),
}))

/** 화면 위쪽에 짧게 띄우는 알림. */
export function showToast(text: string, tone: ToastMessage['tone'] = 'info'): void {
  useToastStore.getState().show(text, tone)
}
