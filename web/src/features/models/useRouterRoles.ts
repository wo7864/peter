import { useCallback, useEffect, useState } from 'react'
import { getJson, HttpError, putJson } from '../../shared/api/http'
import { type RoleName, type RouterRoles, withRole } from './model'

export interface RouterRolesState {
  /** 라우터 백엔드가 아니거나 아직 못 읽었으면 `null`. */
  roles: RouterRoles | null
  error: string | null
  select: (role: RoleName, model: string) => void
}

/** 역할별 모델 선택. 바꾸면 서버가 저장하고 다음 메시지부터 적용한다(재시작 필요 없음). */
export function useRouterRoles(): RouterRolesState {
  const [roles, setRoles] = useState<RouterRoles | null>(null)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    let alive = true
    getJson<RouterRoles>('/api/router')
      .then((next) => alive && setRoles(next))
      .catch((cause: unknown) => {
        // 404는 라우터 백엔드가 아니라는 뜻이다. 선택기를 숨긴다.
        if (alive && !(cause instanceof HttpError && cause.status === 404)) {
          setError(cause instanceof Error ? cause.message : String(cause))
        }
      })
    return () => {
      alive = false
    }
  }, [])

  const select = useCallback((role: RoleName, model: string) => {
    setError(null)
    setRoles((current) => (current ? withRole(current, role, model) : current))
    putJson<RouterRoles>('/api/router', { role, model })
      .then(setRoles)
      .catch((cause: unknown) => {
        setError(cause instanceof Error ? cause.message : String(cause))
        // 실패하면 서버의 실제 값으로 되돌린다.
        getJson<RouterRoles>('/api/router').then(setRoles, () => {})
      })
  }, [])

  return { roles, error, select }
}
