import { useEffect, useState } from 'react'
import { getJson } from '../../shared/api/http'
import type { GameInfo } from '../../shared/types/GameInfo'
import type { Playbook } from '../../shared/types/Playbook'
import type { PlaybookSummary } from '../../shared/types/PlaybookSummary'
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
