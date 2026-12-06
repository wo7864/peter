import { useEffect } from 'react'
import { useToastStore } from './toastStore'
import './ui.css'

const TOAST_MS = 3_000

/** 토스트를 그리는 곳. 앱에 하나만 둔다. */
export function ToastHost() {
  const message = useToastStore((state) => state.message)
  const clear = useToastStore((state) => state.clear)

  useEffect(() => {
    if (!message) return
    const timer = window.setTimeout(clear, TOAST_MS)
    return () => window.clearTimeout(timer)
  }, [message, clear])

  return (
    <div className="m-toast-host" role="status" aria-live="polite">
      {message && (
        <button type="button" key={message.id} className="m-toast" data-tone={message.tone} onClick={clear}>
          {message.text}
        </button>
      )}
    </div>
  )
}
