import { create } from 'zustand'

interface Pending {
  message: string
  confirmLabel: string
  resolve: (ok: boolean) => void
}

export const usePendingConfirm = create<{ pending: Pending | null }>(() => ({ pending: null }))

/** `window.confirm` 대신 쓰는 확인창. 확인하면 `true`, 취소·Esc·바깥 누르기면 `false`. 이미 떠 있으면 앞의 것은 취소로 닫는다. */
export function confirmDialog(message: string, confirmLabel = '확인'): Promise<boolean> {
  return new Promise((resolve) => {
    usePendingConfirm.getState().pending?.resolve(false)
    usePendingConfirm.setState({ pending: { message, confirmLabel, resolve } })
  })
}

/** 떠 있는 확인창에 답한다. */
export function answerConfirm(ok: boolean): void {
  const { pending } = usePendingConfirm.getState()
  usePendingConfirm.setState({ pending: null })
  pending?.resolve(ok)
}
