import { useEffect } from 'react'
import { useNarrowScreen } from '../../shared/platform/viewport'

/** 휴대폰에서는 오른쪽 칸이 화면을 다 덮으므로 뒤로 가기로 닫히게 한다. `close`는 늘 같은 함수여야 한다. */
export function usePaneHistory(open: boolean, close: () => void): void {
  const narrow = useNarrowScreen()
  const pushed = open && narrow
  useEffect(() => {
    if (!pushed) return
    let popped = false
    window.history.pushState({ pagePane: true }, '')
    const onPop = () => {
      popped = true
      close()
    }
    window.addEventListener('popstate', onPop)
    return () => {
      window.removeEventListener('popstate', onPop)
      if (!popped && (window.history.state as { pagePane?: boolean } | null)?.pagePane) window.history.back()
    }
  }, [pushed, close])
}
