import { useCallback, useEffect, useState } from 'react'
import { postJson } from '../../shared/api/http'
import type { SessionInfo } from '../../shared/types/SessionInfo'

const STORAGE_KEY = 'agent.session'

function stored(): string | null {
  try {
    return sessionStorage.getItem(STORAGE_KEY)
  } catch {
    return null
  }
}

function store(id: string): void {
  try {
    sessionStorage.setItem(STORAGE_KEY, id)
  } catch {
    // 저장소를 쓸 수 없으면 새로고침 때 새 세션이 만들어진다.
  }
}

/**
 * 현재 대화 세션 ID. 탭에 저장된 세션이 있으면 쓰고, 없으면 새로 만든다.
 * 서버가 재시작되어 세션이 사라졌다면 `reset`으로 새로 만든다.
 */
export function useSessionId(token: string) {
  const [sessionId, setSessionId] = useState<string | null>(stored)
  const [error, setError] = useState<string | null>(null)

  const reset = useCallback(
    () =>
      createSession(token).then(
        (id) => {
          store(id)
          setSessionId(id)
          setError(null)
        },
        (cause: unknown) => setError(`세션을 만들 수 없습니다: ${String(cause)}`),
      ),
    [token],
  )

  useEffect(() => {
    if (sessionId === null) void reset()
  }, [sessionId, reset])

  return { sessionId, error, reset }
}

async function createSession(token: string): Promise<string> {
  const session = await postJson<SessionInfo>('/api/sessions', token)
  if (!session) throw new Error('empty response')
  return session.id
}
