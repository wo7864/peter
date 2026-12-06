import { useEffect, useState } from 'react'
import './mobile.css'

/** 이 시간이 지나도 연결되지 않으면 PC 상태 안내를 보여 준다. */
const SLOW_MS = 5_000

/** 휴대폰에서 서버 토큰을 받기 전 화면. PC가 꺼져 있거나 오프라인이면 그 이유와 다시 시도 버튼을 보여 준다. */
export function ConnectScreen() {
  const [slow, setSlow] = useState(false)
  const [online, setOnline] = useState(() => navigator.onLine)

  useEffect(() => {
    const timer = window.setTimeout(() => setSlow(true), SLOW_MS)
    const update = () => setOnline(navigator.onLine)
    window.addEventListener('online', update)
    window.addEventListener('offline', update)
    return () => {
      window.clearTimeout(timer)
      window.removeEventListener('online', update)
      window.removeEventListener('offline', update)
    }
  }, [])

  return (
    <main className="m-connect">
      <span className="m-connect-mark" aria-hidden="true">
        <svg width="56" height="56" viewBox="0 0 32 32">
          <circle cx="16" cy="16" r="8" fill="none" stroke="var(--accent)" strokeWidth="2" />
          <circle cx="16" cy="16" r="3.5" fill="#ffffff" />
        </svg>
      </span>
      <h1>Peter</h1>
      {!online ? (
        <p role="status">인터넷에 연결되어 있지 않습니다. 연결되면 자동으로 다시 시도합니다.</p>
      ) : (
        <p role="status">
          <span className="m-spinner" data-spinning="true" aria-hidden="true" /> PC에 연결하는 중…
        </p>
      )}
      {online && slow && (
        <>
          <p className="m-connect-hint">
            PC가 꺼져 있거나 절전 상태이거나, 휴대폰의 Tailscale 연결이 꺼져 있을 수 있습니다.
          </p>
          <button type="button" onClick={() => window.location.reload()}>
            다시 시도
          </button>
        </>
      )}
    </main>
  )
}
