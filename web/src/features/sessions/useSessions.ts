import { confirmDialog } from '../../shared/ui/confirmStore'
import { useCallback, useEffect, useState } from 'react'
import { deleteRequest, getJson, HttpError, postJson } from '../../shared/api/http'
import { onPushOpen } from '../../shared/platform/push'
import type { CreateSessionRequest } from '../../shared/types/CreateSessionRequest'
import type { SessionInfo } from '../../shared/types/SessionInfo'
import { afterDelete, pickSession } from './model'

const STORAGE_KEY = 'agent.session'
/** 마지막으로 쓴 작업 폴더. 다음에 물을 때 기본값으로 채운다. */
const WORK_DIR_KEY = 'agent.workDir'

function stored(): string | null {
  try {
    return sessionStorage.getItem(STORAGE_KEY)
  } catch {
    return null
  }
}

/** 알림이 연 주소(`/?session=<id>`)의 세션. */
export function sessionFromUrl(url: string): string | null {
  try {
    return new URL(url, 'https://peter.invalid').searchParams.get('session')
  } catch {
    return null
  }
}

/** 주소의 `session` 값을 지운다(새로 고침 때 다시 그 세션으로 가지 않게). */
function clearSessionParam(): void {
  const url = new URL(window.location.href)
  if (!url.searchParams.has('session')) return
  url.searchParams.delete('session')
  window.history.replaceState(window.history.state, '', url.pathname + url.search + url.hash)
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

  /** `workDir`을 주면 에이전트가 그 PC 폴더에서 파일을 고치고 명령을 실행한다. 만들었으면 `true`. */
  const create = useCallback(
    async (workDir?: string): Promise<boolean> => {
      try {
        const body: CreateSessionRequest | undefined = workDir ? { work_dir: workDir } : undefined
        const session = await postJson<SessionInfo>('/api/sessions', token, body)
        if (!session) throw new Error('empty response')
        setList((previous) => [session, ...previous])
        select(session.id)
        setError(null)
        return true
      } catch (cause) {
        setError(`세션을 만들 수 없습니다: ${String(cause)}`)
        return false
      }
    },
    [token, select],
  )

  /** 작업 폴더를 물어 그 폴더에서 일하는 세션을 만든다. 취소하면 아무것도 하지 않고 `false`. */
  const createInFolder = useCallback(async (): Promise<boolean> => {
    let last = ''
    try {
      last = localStorage.getItem(WORK_DIR_KEY) ?? ''
    } catch {
      // 저장소를 못 쓰면 빈칸으로 묻는다.
    }
    const dir = window.prompt('작업 폴더 (PC의 절대 경로, 예: C:\\projects\\app)\ngit 저장소면 이 대화 전용 워크트리와 브랜치를 만들어 그곳에서 일합니다.', last)?.trim()
    if (!dir) return false
    try {
      localStorage.setItem(WORK_DIR_KEY, dir)
    } catch {
      // 기억하지 못해도 세션은 만든다.
    }
    return create(dir)
  }, [create])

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
    const fromUrl = sessionFromUrl(window.location.href)
    clearSessionParam()
    void refresh().then((next) => {
      if (cancelled || !next) return
      const id = pickSession(next, fromUrl ?? stored())
      if (id) select(id)
      else void create()
    })
    return () => {
      cancelled = true
    }
  }, [refresh, select, create])

  // 턴 끝 푸시 알림을 눌러 이미 열린 앱으로 돌아오면 그 대화를 연다.
  useEffect(
    () =>
      onPushOpen((url) => {
        const id = sessionFromUrl(url)
        if (!id) return
        void refresh().then(() => {
          select(id)
          if (window.location.hash) window.location.hash = ''
        })
      }),
    [refresh, select],
  )

  const remove = useCallback(
    async (id: string) => {
      try {
        await deleteRequest(`/api/sessions/${id}`, token)
      } catch (cause) {
        if (cause instanceof HttpError && cause.status === 409) {
          // 세션 워크트리에 커밋하지 않은 변경이 있다.
          if (!(await confirmDialog('이 대화의 작업 폴더에 커밋하지 않은 변경이 있습니다. 변경을 버리고 삭제할까요?', '버리고 삭제'))) return
          try {
            await deleteRequest(`/api/sessions/${id}?force=true`, token)
          } catch (again) {
            setError(`세션을 삭제할 수 없습니다: ${String(again)}`)
            return
          }
        } else if (!(cause instanceof HttpError && cause.status === 404)) {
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

  return { list, current, error, loaded, open: select, create, createInFolder, remove, refresh, recover }
}
