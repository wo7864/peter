import { useEffect, useState } from 'react'
import { AuthGate } from '../features/auth/AuthGate'
import { ChatView } from '../features/chat/ChatView'
import { DevicePanel } from '../features/devices/DevicePanel'
import { useSessionId } from '../features/sessions/useSessionId'
import { loadToken } from '../shared/api/token'
import './App.css'

export function App() {
  const [token, setToken] = useState(loadToken)

  // 이미 열린 탭에 `#token=...` 주소를 붙여 넣으면 새로고침 없이 해시만 바뀐다.
  useEffect(() => {
    const onHashChange = () => setToken(loadToken())
    window.addEventListener('hashchange', onHashChange)
    return () => window.removeEventListener('hashchange', onHashChange)
  }, [])

  if (!token) {
    return (
      <main className="app">
        <h1>Agent</h1>
        <p className="hint">
          토큰이 없습니다. 서버 콘솔에 출력된 <code>web UI: …/#token=…</code> 주소로 접속하세요.
        </p>
      </main>
    )
  }

  return (
    // 토큰이 바뀌면 이전 연결 상태를 버리고 새로 시작한다.
    <AuthGate key={token} token={token}>
      <Workspace token={token} />
    </AuthGate>
  )
}

function Workspace({ token }: { token: string }) {
  const { sessionId, error, reset } = useSessionId(token)

  return (
    <main className="app wide">
      <header className="app-header">
        <h1>Agent</h1>
        <button type="button" onClick={() => void reset()}>
          새 대화
        </button>
      </header>
      {error && <p className="hint error">{error}</p>}
      <div className="workspace">
        {sessionId ? (
          <ChatView key={sessionId} token={token} sessionId={sessionId} onSessionLost={reset} />
        ) : (
          <div />
        )}
        <DevicePanel token={token} />
      </div>
    </main>
  )
}
