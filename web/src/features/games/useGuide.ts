import { useCallback, useEffect, useState } from 'react'
import { getJson } from '../../shared/api/http'
import type { GameInfo } from '../../shared/types/GameInfo'
import type { GameJournal } from '../../shared/types/GameJournal'
import type { GameStatus } from '../../shared/types/GameStatus'
import type { Playbook } from '../../shared/types/Playbook'
import type { PlaybookSummary } from '../../shared/types/PlaybookSummary'
import type { PlaySession } from '../../shared/types/PlaySession'
import type { ToolsetInfo } from '../../shared/types/ToolsetInfo'

export type Guide = {
  games: GameInfo[]
  toolsets: ToolsetInfo[]
  playbooks: PlaybookSummary[]
  loading: boolean
  error: string | null
}

/** 게임 목록, 켜진 툴셋, 플레이북 목록을 한 번 읽는다. 서버가 켤 때 정해지는 값이다. */
export function useGuide(token: string): Guide {
  const [guide, setGuide] = useState<Guide>({
    games: [],
    toolsets: [],
    playbooks: [],
    loading: true,
    error: null,
  })

  useEffect(() => {
    let cancelled = false
    Promise.all([
      getJson<GameInfo[]>('/api/games', token),
      getJson<ToolsetInfo[]>('/api/toolsets', token),
      getJson<PlaybookSummary[]>('/api/playbooks', token),
    ]).then(
      ([games, toolsets, playbooks]) => {
        if (!cancelled) setGuide({ games, toolsets, playbooks, loading: false, error: null })
      },
      (cause: unknown) => {
        if (!cancelled) {
          setGuide((previous) => ({
            ...previous,
            loading: false,
            error: `게임 정보를 불러올 수 없습니다: ${String(cause)}`,
          }))
        }
      },
    )
    return () => {
      cancelled = true
    }
  }, [token])

  return guide
}

export type PlaybookState =
  | { status: 'loading' }
  | { status: 'ready'; playbook: Playbook }
  | { status: 'error'; message: string }

/** 플레이북 본문. 파일을 고치면 다시 열 때 새 내용이 보인다. */
export function usePlaybook(token: string, name: string | null): PlaybookState | null {
  const [state, setState] = useState<{ name: string; value: PlaybookState } | null>(null)

  useEffect(() => {
    if (!name) return
    let cancelled = false
    getJson<Playbook>(`/api/playbooks/${encodeURIComponent(name)}`, token).then(
      (playbook) => {
        if (!cancelled) setState({ name, value: { status: 'ready', playbook } })
      },
      (cause: unknown) => {
        if (!cancelled) {
          setState({ name, value: { status: 'error', message: `플레이북을 열 수 없습니다: ${String(cause)}` } })
        }
      },
    )
    return () => {
      cancelled = true
    }
  }, [token, name])

  if (!name) return null
  // 다른 플레이북을 고른 직후에는 이전 본문 대신 불러오는 중으로 보인다.
  return state?.name === name ? state.value : { status: 'loading' }
}

/** 개요를 보는 동안 게임 화면을 이 간격으로 다시 읽는다(한 번에 약 1초). */
const STATUS_POLL_MS = 15_000

export type GameStatusState = {
  status: GameStatus | null
  error: string | null
  loading: boolean
  refresh: () => void
}

type StatusRead = { game: string; status: GameStatus | null; error: string | null; loading: boolean }

/** 에이전트 없이 게임 화면을 읽은 지금 상태. 실패해도 마지막으로 읽은 값은 남긴다. */
export function useGameStatus(token: string, game: string): GameStatusState {
  const [state, setState] = useState<StatusRead | null>(null)

  /** 응답이 오면 상태를 바꾼다. 그사이 다른 게임으로 바뀌었으면 버린다. */
  const load = useCallback(() => {
    const settle = (change: Partial<StatusRead>) =>
      setState((previous) => ({
        game,
        status: previous?.game === game ? previous.status : null,
        error: null,
        ...change,
        loading: false,
      }))
    getJson<GameStatus>(`/api/games/${encodeURIComponent(game)}/status`, token).then(
      (status) => settle({ status }),
      (cause: unknown) =>
        settle({ error: `화면을 읽을 수 없습니다: ${cause instanceof Error ? cause.message : String(cause)}` }),
    )
  }, [token, game])

  useEffect(() => {
    load()
    const timer = window.setInterval(load, STATUS_POLL_MS)
    return () => window.clearInterval(timer)
  }, [load])

  const refresh = () => {
    setState((previous) => (previous?.game === game ? { ...previous, loading: true } : previous))
    load()
  }

  // 아직 이 게임을 한 번도 읽지 못했으면 읽는 중이다.
  if (state?.game !== game) return { status: null, error: null, loading: true, refresh }
  return { status: state.status, error: state.error, loading: state.loading, refresh }
}

export type Polled<T> = { data: T | null; error: string | null }

/** `path`를 읽고 `ms`마다 다시 읽는다. 실패해도 마지막 값은 남긴다. */
function usePolled<T>(token: string, path: string, ms: number): Polled<T> {
  const [state, setState] = useState<{ path: string; data: T | null; error: string | null } | null>(null)

  useEffect(() => {
    let cancelled = false
    const load = () =>
      getJson<T>(path, token).then(
        (data) => {
          if (!cancelled) setState({ path, data, error: null })
        },
        (cause: unknown) => {
          if (!cancelled) {
            setState((previous) => ({
              path,
              data: previous?.path === path ? previous.data : null,
              error: cause instanceof Error ? cause.message : String(cause),
            }))
          }
        },
      )
    void load()
    const timer = window.setInterval(() => void load(), ms)
    return () => {
      cancelled = true
      window.clearInterval(timer)
    }
  }, [token, path, ms])

  return state?.path === path ? { data: state.data, error: state.error } : { data: null, error: null }
}

/** 판과 세션을 넘는 진행 기록. 에이전트가 판마다 덧붙인다. */
export function useGameJournal(token: string, game: string): Polled<GameJournal> {
  return usePolled<GameJournal>(token, `/api/games/${encodeURIComponent(game)}/journal`, 30_000)
}

/** 이 게임 도구를 부른 최근 세션. */
export function useGameSessions(token: string, game: string): Polled<PlaySession[]> {
  return usePolled<PlaySession[]>(token, `/api/games/${encodeURIComponent(game)}/sessions`, 30_000)
}
