import { useCallback, useEffect, useState } from 'react'
import { deleteRequest, getJson, HttpError, postJson } from '../../shared/api/http'
import type { SessionInfo } from '../../shared/types/SessionInfo'
import { afterDelete, pickSession } from './model'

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
    // 저장소를 쓸 수 없으면 새로고침 때 가장 최근 세션이 열린다.
  }
}

/**
 * 세션 목록과 현재 세션. 처음에는 탭에 저장된 세션(없으면 가장 최근 세션)을 열고,
 * 세션이 하나도 없으면 새로 만든다.
 */
export function useSessions(token: string) {
  const [list, setList] = useState<SessionInfo[]>([])
  const [current, setCurrent] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  /** 목록을 한 번이라도 읽었는지(휴대폰 목록의 자리 표시용). */
  const [loaded, setLoaded] = useState(false)

  const select = useCallback((id: string | null) => {
    if (id) store(id)
    setCurrent(id)
  }, [])

  const refresh = useCallback(
    (): Promise<SessionInfo[] | null> =>
      getJson<SessionInfo[]>('/api/sessions', token).then(
        (next) => {
          setList(next)
          setLoaded(true)
          return next
        },
        (cause: unknown) => {
          setError(`세션 목록을 불러올 수 없습니다: ${String(cause)}`)
          return null
        },
      ),
    [token],
  )

  const create = useCallback(async () => {
    try {
      const session = await postJson<SessionInfo>('/api/sessions', token)
      if (!session) throw new Error('empty response')
      setList((previous) => [session, ...previous])
      select(session.id)
      setError(null)
    } catch (cause) {
      setError(`세션을 만들 수 없습니다: ${String(cause)}`)
    }
  }, [token, select])

  /** 목록을 다시 읽고 열 세션을 고른다. 열 세션이 없으면 새로 만든다. */
  const reload = useCallback(
    async (preferred: string | null) => {
      const next = await refresh()
      if (!next) return
      const id = pickSession(next, preferred)
      if (id) select(id)
      else await create()
    },
    [refresh, select, create],
  )

  useEffect(() => {
    let cancelled = false
    void refresh().then((next) => {
      if (cancelled || !next) return
      const id = pickSession(next, stored())
      if (id) select(id)
      else void create()
    })
    return () => {
      cancelled = true
    }
  }, [refresh, select, create])

  const remove = useCallback(
    async (id: string) => {
      try {
        await deleteRequest(`/api/sessions/${id}`, token)
      } catch (cause) {
        if (!(cause instanceof HttpError && cause.status === 404)) {
          setError(`세션을 삭제할 수 없습니다: ${String(cause)}`)
          return
        }
      }
      const next = afterDelete(list, id, current)
      setList(next.list)
      select(next.current)
    },
    [token, list, current, select],
  )

  /** 열려 있던 세션이 서버에 없을 때(다른 탭에서 삭제 등). */
  const recover = useCallback(() => reload(null), [reload])

  return { list, current, error, loaded, open: select, create, remove, refresh, recover }
}
