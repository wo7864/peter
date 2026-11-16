import { useEffect, useState } from 'react'
import { ConnectionStatus } from '../features/connection/ConnectionStatus'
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

  return (
    <main className="app">
      <h1>Agent</h1>
      {token ? (
        // 토큰이 바뀌면 이전 연결 상태를 버리고 새로 시작한다.
        <ConnectionStatus key={token} token={token} />
      ) : (
        <p className="hint">
          토큰이 없습니다. 서버 콘솔에 출력된 <code>web UI: …/#token=…</code> 주소로 접속하세요.
        </p>
      )}
    </main>
  )
}
